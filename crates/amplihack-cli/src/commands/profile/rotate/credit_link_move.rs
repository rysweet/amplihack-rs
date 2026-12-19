//! Issue #3988: the credit link's move in and move away, and the route a
//! swap takes, split from `credit_link.rs`.

use super::credit_link::{
    At, IN_TMP, LINK_CHANGED, OUT_TMP, Record, clear, inconsistent, ino_at, load, make_link, put,
    refused, save, sync,
};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{abort_point, movable_login};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::ledger::{LinkKind, Phase, RotateJournal, RotateState};
use crate::commands::profile::rotate::swap::step;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// How a swap moves its logins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::commands::profile::rotate) enum Route {
    /// The atomic exchange, as before.
    Exchange,
    /// Onto the fallback a session runs on: its folder keeps a link.
    In,
    /// Off the linked fallback: its login goes back to its folder.
    Out(Record),
}

/// The route for a swap from `from` to `to`: away from the linked fallback
/// while its recorded link stands, onto the fallback the snapshot found a
/// session on (`Snap::linked_session`), and otherwise the exchange. A swap
/// from any other source while the link stands is refused: the host login
/// is then not the fallback's, and an exchange would leave the link
/// following the next login (`credit_link_guard` stops such a cycle first).
pub(in crate::commands::profile::rotate) fn route(
    rs: &RotateState,
    from: &crate::commands::profile::rotate::swap::Source,
    to: &ProfileName,
    basis: Option<&crate::commands::profile::rotate::observe::Snap>,
) -> Result<Route, ProfileError> {
    if let Some(r) = load(rs)?.filter(|r| r.at() == At::Standing) {
        let name = match from {
            crate::commands::profile::rotate::swap::Source::Profile(n) => n.as_str(),
            crate::commands::profile::rotate::swap::Source::Adopt => "",
        };
        if r.stands_for(name) {
            return Ok(Route::Out(r));
        }
        return Err(refused(format!(
            "{LINK_CHANGED}: the credit link for {} stands while the host login is not {}'s",
            r.profile, r.profile
        )));
    }
    if basis.is_some_and(|s| s.linked_session.as_ref() == Some(to)) || link_in_for_tests(to) {
        return Ok(Route::In);
    }
    Ok(Route::Exchange)
}

#[cfg(test)]
thread_local! {
    /// The profile a lib test's swap takes the move in for, as a snapshot
    /// with `linked_session` would give it.
    pub(in crate::commands::profile::rotate) static LINK_IN: std::cell::RefCell<Option<ProfileName>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn link_in_for_tests(to: &ProfileName) -> bool {
    LINK_IN.with(|c| c.borrow().as_ref() == Some(to))
}

#[cfg(not(test))]
fn link_in_for_tests(_: &ProfileName) -> bool {
    false
}

impl Route {
    /// The link step and its profile, for a link route.
    pub fn linked(&self, to: &ProfileName) -> Option<(LinkKind, String)> {
        match self {
            Self::Exchange => None,
            Self::In => Some((LinkKind::In, to.to_string())),
            Self::Out(r) => Some((LinkKind::Out, r.profile.clone())),
        }
    }

    pub fn kind(&self) -> Option<LinkKind> {
        match self {
            Self::Exchange => None,
            Self::In => Some(LinkKind::In),
            Self::Out(_) => Some(LinkKind::Out),
        }
    }
}

/// Why a link step stopped: before any login moved (the swap is abandoned)
/// or after (the journal stays for recovery).
pub(in crate::commands::profile::rotate) enum Stopped {
    Nothing(ProfileError),
    Moved(ProfileError),
}

/// The move in. `l` holds the outgoing plan login, `p` the fallback's login
/// and `s` is the empty path in the outgoing profile's folder.
pub(in crate::commands::profile::rotate) fn move_in(
    rs: &RotateState,
    j: &mut RotateJournal,
    profile: &str,
    (l, p, s): (&Path, &Path, &Path),
) -> Result<(), Stopped> {
    let io =
        |e: std::io::Error| refused(format!("the credit link could not be made: {}", e.kind()));
    // (i) The outgoing plan login gets its second name in its own folder.
    fs::hard_link(l, s).map_err(|e| Stopped::Nothing(io(e)))?;
    sync(s).map_err(|e| Stopped::Nothing(io(e)))?;
    abort_point("rotate-link-in-source");
    // (ii) The host reads the credit login; the plan login lives at `s`.
    let tmp = l.with_file_name(IN_TMP);
    if ino_at(p) != Some(j.target_ino) || ino_at(l) != Some(j.live_ino) {
        let _ = fs::remove_file(s).and_then(|()| sync(s));
        return Err(Stopped::Nothing(refused(LINK_CHANGED)));
    }
    if let Err(e) = put(p, &tmp, l) {
        let _ = fs::remove_file(s).and_then(|()| sync(s));
        return Err(Stopped::Nothing(io(e)));
    }
    let moved = |e: ProfileError| Stopped::Moved(e);
    step(rs, j, Phase::S1).map_err(moved)?;
    // (iii) A write that ignored the locks replaced `p`: its newer file goes
    // to the host first. Then the link, under a temporary name.
    if ino_at(p) != Some(j.target_ino) {
        put(p, &tmp, l).map_err(|e| moved(inconsistent(io(e).to_string())))?;
        j.target_ino = ino_at(l).ok_or_else(|| moved(inconsistent(LINK_CHANGED)))?;
        rs.save_journal(j).map_err(moved)?;
    }
    make_link(l, p).map_err(|e| moved(inconsistent(io(e).to_string())))?;
    abort_point("rotate-link-in-link");
    let r = Record::of(profile, p, l).map_err(|e| moved(e.into()))?;
    save(rs, &r).map_err(moved)
}

/// The move away. `rec` is the standing link at `p` to `l`, which holds the
/// credit login; `t` holds the incoming plan login.
pub(in crate::commands::profile::rotate) fn move_out(
    rs: &RotateState,
    j: &mut RotateJournal,
    rec: &Record,
    (l, t, p): (&Path, &Path, &Path),
) -> Result<(), Stopped> {
    let io = |e: std::io::Error| refused(format!("the credit link could not end: {}", e.kind()));
    if rec.at() != At::Standing || rec.path() != p || ino_at(l) != Some(j.live_ino) {
        return Err(Stopped::Nothing(refused(LINK_CHANGED)));
    }
    // (i) The credit login gets its second name back at `p`.
    put(l, &p.with_file_name(OUT_TMP), p).map_err(|e| Stopped::Nothing(io(e)))?;
    abort_point("rotate-link-out-profile");
    // (ii) The host reads the plan login; the credit login lives at `p`.
    let relink = |why: ProfileError| match make_link(l, p)
        .and_then(|()| Record::of(&rec.profile, p, l))
        .map_err(ProfileError::from)
        .and_then(|r| save(rs, &r))
    {
        Ok(()) => Stopped::Nothing(why),
        Err(e) => Stopped::Moved(inconsistent(format!(
            "{why}; the link was not made again: {e}"
        ))),
    };
    if !movable_login(t) || ino_at(t) != Some(j.target_ino) || ino_at(l) != Some(j.live_ino) {
        return Err(relink(refused(LINK_CHANGED)));
    }
    if let Err(e) = fs::rename(t, l)
        .and_then(|()| sync(l))
        .and_then(|()| sync(t))
    {
        if ino_at(l) == Some(j.live_ino) {
            return Err(relink(io(e)));
        }
        return Err(Stopped::Moved(inconsistent(io(e).to_string())));
    }
    step(rs, j, Phase::S1).map_err(Stopped::Moved)?;
    clear(rs).map_err(Stopped::Moved)
}

/// Why the link route is not used for the fallback a session runs on.
pub const DIFFERENT_FILE_SYSTEMS: &str = "different file systems";
pub const NO_EXCHANGE: &str = "atomic exchange not supported";

/// The named credit fallback, when it is not live and a session runs on its
/// folder, and a swap onto it may leave a link there: the host folder and
/// the profile's folder are on one file system and the host has the
/// atomic exchange. `Err` gives the profile and the reason the link route
/// is not used, so the snapshot keeps its `session running` skip.
pub(in crate::commands::profile::rotate) fn link_route(
    ctx: &crate::commands::profile::rotate::cycle::Ctx,
    liveness: &crate::commands::profile::auto_switch::kit::Liveness,
    live: Option<&ProfileName>,
) -> Option<Result<ProfileName, (ProfileName, &'static str)>> {
    let name = ProfileName::parse(ctx.settings.credit_fallback.name()?).ok()?;
    if live == Some(&name) || !liveness.is_live(&name) {
        return None;
    }
    let dev = |p: &Path| fs::metadata(p).ok().map(|m| m.dev());
    let (home, dir) = (
        ctx.home.join(".claude"),
        ctx.store.root().join(name.as_str()),
    );
    if dev(&home).is_none() || dev(&home) != dev(&dir) {
        return Some(Err((name, DIFFERENT_FILE_SYSTEMS)));
    }
    if !ctx.exchange.supported() {
        return Some(Err((name, NO_EXCHANGE)));
    }
    Some(Ok(name))
}
