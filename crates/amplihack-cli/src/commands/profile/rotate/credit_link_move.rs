//! Issue #3988: the credit link's move in and move away, and the route a
//! swap takes, split from `credit_link.rs`.

use super::credit_link::{
    At, IN_TMP, LINK_CHANGED, OUT_TMP, Record, inconsistent, ino_at, load, make_link, put, refused,
    save, sync,
};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{
    MoveError, abort_point, movable_login, move_login,
};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::ledger::{LinkKind, Phase, RotateJournal, RotateState};
use crate::commands::profile::rotate::swap::{LOGIN_NOT_MOVABLE, describe, show, step};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// How a swap moves its logins. Issue #3988, widened: every move in leaves
/// a link in the incoming profile's folder, so the exchange is used only by
/// the lib tests that ask for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::commands::profile::rotate) enum Route {
    /// The atomic exchange, as before the link.
    Exchange,
    /// The incoming login moves to the host path and its folder keeps a
    /// link; the outgoing login goes to its folder.
    In,
    /// Off a linked login onto another: the outgoing login gets its name
    /// back in its folder over its link, then as [`Route::In`].
    Through(Record),
    /// Issue #4137: into a home folder that never had a login; the incoming
    /// login's folder gets the link, and no login goes out.
    Fill,
}

/// The route for a swap from `from` to `to`: through, when the recorded
/// link stands for `from`, and otherwise in. A swap from any other source
/// while a link stands is refused: the host login is then not the linked
/// profile's, and a move would leave that link following the next login
/// (`credit_link_guard` stops such a cycle first).
pub(in crate::commands::profile::rotate) fn route(
    rs: &RotateState,
    from: &crate::commands::profile::rotate::swap::Source,
    _to: &ProfileName,
    _basis: Option<&crate::commands::profile::rotate::observe::Snap>,
) -> Result<Route, ProfileError> {
    if let Some(r) = load(rs)?.filter(|r| r.at() == At::Standing) {
        let name = match from {
            crate::commands::profile::rotate::swap::Source::Profile(n) => n.as_str(),
            crate::commands::profile::rotate::swap::Source::Adopt
            | crate::commands::profile::rotate::swap::Source::Empty => "",
        };
        if r.stands_for(name) {
            return Ok(Route::Through(r));
        }
        return Err(refused(format!(
            "{LINK_CHANGED}: the credit link for {} stands while the host login is not {}'s",
            r.profile, r.profile
        )));
    }
    if *from == crate::commands::profile::rotate::swap::Source::Empty {
        return Ok(Route::Fill);
    }
    if exchange_for_tests() {
        return Ok(Route::Exchange);
    }
    Ok(Route::In)
}

#[cfg(test)]
thread_local! {
    /// Set by a lib test that checks the exchange itself: its swaps leave
    /// no link.
    pub(in crate::commands::profile::rotate) static EXCHANGE: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
}

#[cfg(test)]
fn exchange_for_tests() -> bool {
    EXCHANGE.with(std::cell::Cell::get)
}

#[cfg(not(test))]
fn exchange_for_tests() -> bool {
    false
}

#[cfg(test)]
thread_local! {
    /// Set by a lib test that stands in for a writer which ignores the
    /// locks: it runs once, after the host step and before the link.
    pub(in crate::commands::profile::rotate) static AFTER_HOST_STEP: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

fn after_host_step() {
    #[cfg(test)]
    if let Some(f) = AFTER_HOST_STEP.with(|h| h.borrow_mut().take()) {
        f();
    }
}

impl Route {
    /// The link step and the profile that gets the link.
    pub fn linked(&self, to: &ProfileName) -> Option<(LinkKind, String)> {
        self.kind().map(|k| (k, to.to_string()))
    }

    pub fn kind(&self) -> Option<LinkKind> {
        match self {
            Self::Exchange => None,
            Self::In => Some(LinkKind::In),
            Self::Through(_) => Some(LinkKind::Through),
            Self::Fill => Some(LinkKind::Fill),
        }
    }
}

/// Why a link step stopped: before any login moved (the swap is abandoned)
/// or after (the journal stays for recovery).
pub(in crate::commands::profile::rotate) enum Stopped {
    Nothing(ProfileError),
    Moved(ProfileError),
}

/// The move in. `l` holds the outgoing login, `p` the incoming login and
/// `s` is the empty path in the outgoing profile's folder.
pub(in crate::commands::profile::rotate) fn move_in(
    rs: &RotateState,
    j: &mut RotateJournal,
    profile: &str,
    (l, p, s): (&Path, &Path, &Path),
) -> Result<(), Stopped> {
    // (i) The outgoing login gets its second name in its own folder.
    fs::hard_link(l, s).map_err(|e| Stopped::Nothing(io_in(e)))?;
    sync(s).map_err(|e| Stopped::Nothing(io_in(e)))?;
    abort_point("rotate-link-in-source");
    let undo = || {
        let _ = fs::remove_file(s).and_then(|()| sync(s));
    };
    host_then_link(rs, j, profile, (l, p), undo)
}

/// Off the linked login `rec` (at `s`, to `l`) onto the login at `p`.
pub(in crate::commands::profile::rotate) fn move_through(
    rs: &RotateState,
    j: &mut RotateJournal,
    (profile, rec): (&str, &Record),
    (l, p, s): (&Path, &Path, &Path),
) -> Result<(), Stopped> {
    if rec.at() != At::Standing || rec.path() != s || ino_at(l) != Some(j.live_ino) {
        return Err(Stopped::Nothing(refused(LINK_CHANGED)));
    }
    // (i) The outgoing login gets its second name back in its folder, over
    // its link.
    put(l, &s.with_file_name(OUT_TMP), s).map_err(|e| Stopped::Nothing(io_in(e)))?;
    abort_point("rotate-link-through-source");
    let undo = || {
        let made = make_link(l, s)
            .and_then(|()| Record::of(&rec.profile, s, l))
            .map_err(ProfileError::from)
            .and_then(|r| save(rs, &r));
        if let Err(e) = made {
            eprintln!(
                "warning: the link for {} was not made again: {e}",
                rec.profile
            );
        }
    };
    host_then_link(rs, j, profile, (l, p), undo)
}

fn io_in(e: std::io::Error) -> ProfileError {
    refused(format!("the credit link could not be made: {}", e.kind()))
}

/// Steps (ii) and (iii) of a move in: the host reads the incoming login,
/// then its folder gets the link. `undo` takes back step (i) when nothing
/// else moved.
fn host_then_link(
    rs: &RotateState,
    j: &mut RotateJournal,
    profile: &str,
    (l, p): (&Path, &Path),
    undo: impl Fn(),
) -> Result<(), Stopped> {
    // (ii) The host reads the incoming login; the outgoing one lives in its
    // folder.
    let tmp = l.with_file_name(IN_TMP);
    if ino_at(p) != Some(j.target_ino) || ino_at(l) != Some(j.live_ino) || !movable_login(p) {
        undo();
        return Err(Stopped::Nothing(refused(LINK_CHANGED)));
    }
    if let Err(e) = put(p, &tmp, l) {
        undo();
        return Err(Stopped::Nothing(io_in(e)));
    }
    let moved = |e: ProfileError| Stopped::Moved(e);
    step(rs, j, Phase::S1).map_err(moved)?;
    after_host_step();
    // (iii) A write that ignored the locks replaced `p`: its newer file goes
    // to the host first, under the same file checks as the incoming login.
    // A file that fails them stays where it is and the move stops as moved.
    // Then the link, under a temporary name.
    if ino_at(p) != Some(j.target_ino) {
        if !movable_login(p) {
            return Err(moved(inconsistent(LOGIN_NOT_MOVABLE)));
        }
        put(p, &tmp, l).map_err(|e| moved(inconsistent(io_in(e).to_string())))?;
        j.target_ino = ino_at(l).ok_or_else(|| moved(inconsistent(LINK_CHANGED)))?;
        rs.save_journal(j).map_err(moved)?;
    }
    make_link(l, p).map_err(|e| moved(inconsistent(io_in(e).to_string())))?;
    abort_point("rotate-link-in-link");
    let r = Record::of(profile, p, l).map_err(|e| moved(e.into()))?;
    save(rs, &r).map_err(moved)
}

/// Issue #4137: a login came to `~/.claude` after the switch found none.
pub const HOME_LOGIN_APPEARED: &str =
    "a login appeared in ~/.claude; it stays and nothing was moved";

/// Issue #4137: the move into an empty home folder. `l` is the host path and
/// `p` the incoming login. The rename replaces nothing, so a login that
/// appeared at `l` stays; until the link is made only `l` has the login.
pub(in crate::commands::profile::rotate) fn move_fill(
    rs: &RotateState,
    j: &mut RotateJournal,
    (l, p): (&Path, &Path),
) -> Result<(), Stopped> {
    if ino_at(p) != Some(j.target_ino) {
        return Err(Stopped::Nothing(refused(LINK_CHANGED)));
    }
    if let Err(e) = move_login(p, l, &show) {
        // Only a failed sync after the rename leaves the login at `l`.
        if ino_at(l) != Some(j.target_ino) {
            return Err(Stopped::Nothing(refused(match e {
                MoveError::Exists => HOME_LOGIN_APPEARED.to_string(),
                e => describe(e),
            })));
        }
        eprintln!("warning: {}; the move goes on", describe(e));
    }
    let moved = |e: ProfileError| Stopped::Moved(e);
    step(rs, j, Phase::S1).map_err(moved)?;
    link_where_none(l, p).map_err(|e| moved(inconsistent(io_in(e).to_string())))?;
    abort_point("rotate-link-in-link");
    let r = Record::of(&j.to, p, l).map_err(|e| moved(e.into()))?;
    save(rs, &r).map_err(moved)
}

/// Makes the link at `p` to `l` only where nothing is at `p`.
pub(in crate::commands::profile::rotate) fn link_where_none(
    l: &Path,
    p: &Path,
) -> std::io::Result<()> {
    std::os::unix::fs::symlink(l, p)?;
    sync(p)
}

/// Why a move cannot leave a link on this host.
pub const DIFFERENT_FILE_SYSTEMS: &str = "different file systems";
pub const NO_EXCHANGE: &str = "atomic exchange not supported";

/// Why a move on this host cannot leave a link in a profile's folder, if it
/// cannot: the host folder and the profile root are on different file
/// systems, or the host has no atomic exchange. The swap refuses every move
/// on such a host, so a running session then skips its profile
/// ([`super::super::candidates::Skip::NoLink`]) and the pointer routes stay.
pub(in crate::commands::profile::rotate) fn link_unavailable(
    ctx: &crate::commands::profile::rotate::cycle::Ctx,
) -> Option<&'static str> {
    let dev = |p: &Path| fs::metadata(p).ok().map(|m| m.dev());
    let home = ctx.home.join(".claude");
    if dev(&home).is_none() || dev(&home) != dev(ctx.store.root()) {
        return Some(DIFFERENT_FILE_SYSTEMS);
    }
    if !ctx.exchange.supported() {
        return Some(NO_EXCHANGE);
    }
    None
}
