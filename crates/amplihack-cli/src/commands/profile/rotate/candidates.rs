//! Which profiles may receive the login in `~/.claude` (D16), and why each
//! other profile is skipped. Split from `identify`, which re-exports it;
//! the kind and account checks it makes go through `kind` and
//! [`Account::of_dir`], so no file is looked inside here.

use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{
    CREDS, Ledger, Liveness, movable_login, parked_login,
};
use crate::commands::profile::kind::{self, Resolved};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::store::ProfileStore;
use std::path::Path;

/// Why a profile is not a candidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    Live,
    /// The profile directory fails the ownership and mode check, so its
    /// login cannot be checked (issue #1698). A plan profile skipped for
    /// this holds a move onto overflow until the directory is fixed.
    Refused,
    NoLogin,
    Excluded,
    /// Issue #3988: a session runs in its folder on a host where a move
    /// cannot leave a link there (different file systems, or no atomic
    /// exchange). No move is made on such a host anyway; the named credit
    /// fallback and credit logins keep their pointer routes (#3769, #3989).
    NoLink,
    Leased,
    Hosting,
    Parked,
    NoAccount,
    /// Issue #2378: the login cannot be renewed: the token server rejected
    /// its refresh, or it holds no refresh token for an expired access
    /// token, or no access token. Only a fresh sign-in helps.
    NeedsSignIn,
    /// A subscription profile whose login file has no OAuth login or is
    /// unreadable: moved into `~/.claude` it would bill the API key.
    NotOAuth,
    /// Issue #3750: its sign-in end time is within `--sign-in-end-margin`.
    SignInEnd,
}

impl Skip {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Refused => "directory refused",
            Self::NoLogin => "no login",
            Self::Excluded => "excluded",
            Self::NoLink => "link not possible",
            Self::Leased => "leased",
            Self::Hosting => "hosting",
            Self::Parked => "parked",
            Self::NoAccount => "no account",
            Self::NeedsSignIn => "needs sign-in",
            Self::NotOAuth => "not oauth",
            Self::SignInEnd => "sign-in ends within margin",
        }
    }
}

pub struct CandidateInput<'a> {
    pub live: Option<&'a ProfileName>,
    /// The auto-switch `exclude` list.
    pub exclude: Vec<ProfileName>,
    pub liveness: Liveness,
    /// The auto-switch ledger: leases and hosted directories.
    pub auto_switch: Ledger,
    /// Issue #3988: why a move cannot leave a link in a profile's folder on
    /// this host, if it cannot. Only then does a running session skip a
    /// profile; otherwise every move in leaves a link, and a session in the
    /// folder keeps reading the moved login.
    pub link_unavailable: Option<&'static str>,
}

/// The candidates, then every skipped profile with its reason.
pub type Candidates = (Vec<ProfileName>, Vec<(ProfileName, Skip)>);

/// Why the login in profile directory `dir` can never be used, if so: the
/// tests that come before anything about the profile's current state.
fn login_skip<'a>(dir: Option<&Path>, resolved: impl FnOnce() -> &'a Resolved) -> Option<Skip> {
    if !dir.is_some_and(|d| movable_login(&d.join(CREDS))) {
        Some(Skip::NoLogin)
    } else if !resolved().may_be_live() {
        Some(Skip::NotOAuth)
    } else {
        None
    }
}

/// Whether `name` would be skipped as [`Skip::NoLogin`] or [`Skip::NotOAuth`]:
/// it holds no login that could be measured or moved, so it is no plan login
/// (issue #1804). Auto-switch uses this so that it and the rotator leave out
/// the same profiles when asking which plan logins may have room.
/// `resolved` is the profile's kind as [`kind::Ctx::resolve_kind`] gives
/// it; the caller has already read it, so no login or settings file is read
/// again here, only the directory and the login file's metadata.
///
/// A directory that fails the check is not unusable: the rotator skips it as
/// [`Skip::Refused`], its login cannot be checked, and it holds a per-token
/// move (issue #1698), so auto-switch keeps counting it as unread too.
pub fn login_unusable(store: &ProfileStore, name: &ProfileName, resolved: &Resolved) -> bool {
    store
        .verify_profile_dir(name)
        .is_ok_and(|dir| login_skip(Some(&dir), || resolved).is_some())
}

/// The profiles that may receive the login in `~/.claude`, sorted by name,
/// and every other profile with the first reason it is skipped. A profile
/// root that cannot be listed is an error, not an empty list.
pub fn candidates(
    store: &ProfileStore,
    input: &CandidateInput<'_>,
) -> Result<Candidates, ProfileError> {
    let (mut ok, mut skips) = (Vec::new(), Vec::new());
    let names = store.list()?;
    // Past `NoLogin` the login file is there: the home login plays no part.
    let kinds = kind::Ctx::load(store, None);
    for name in names.iter().filter_map(|n| ProfileName::parse(n).ok()) {
        let dir = store.verify_profile_dir(&name).ok();
        let resolved = std::cell::OnceCell::new();
        let resolved = || resolved.get_or_init(|| kinds.resolve_kind(store, &name));
        let skip = if input.live == Some(&name) {
            Some(Skip::Live)
        } else if dir.is_none() {
            // An excluded profile is out of rotation whatever its directory,
            // so it holds nothing back.
            Some(if input.exclude.contains(&name) {
                Skip::Excluded
            } else {
                Skip::Refused
            })
        } else if let Some(s) = login_skip(dir.as_deref(), resolved) {
            Some(s)
        } else if input.exclude.contains(&name) {
            Some(Skip::Excluded)
        } else if input.link_unavailable.is_some() && input.liveness.is_live(&name) {
            Some(Skip::NoLink)
        } else {
            auto_switch_skip(store.root(), &input.auto_switch, &name)
        };
        match skip {
            Some(s) => skips.push((name, s)),
            None => ok.push(name),
        }
    }
    Ok((ok, skips))
}

/// Why auto-switch holds `name`'s login, if it does: lent to another
/// profile's session, hosting another account's login, or parked. The last
/// three skip reasons of [`candidates`], in its order. `candidates` records
/// only the first reason, so `profile switch` asks this directly for a
/// profile that [`Skip::NoLink`] already skips (issue #3769).
pub fn auto_switch_skip(root: &Path, ledger: &Ledger, name: &ProfileName) -> Option<Skip> {
    let n = name.as_str();
    if ledger.leased_to(n).is_some() {
        Some(Skip::Leased)
    } else if ledger.hosts.contains_key(n) {
        Some(Skip::Hosting)
    } else if parked_login(root, n) {
        Some(Skip::Parked)
    } else {
        None
    }
}

/// The profiles skipped as [`Skip::Refused`], for the overflow rule.
pub fn refused_dirs(skips: &[(ProfileName, Skip)]) -> Vec<ProfileName> {
    skips
        .iter()
        .filter(|(_, s)| *s == Skip::Refused)
        .map(|(n, _)| n.clone())
        .collect()
}
