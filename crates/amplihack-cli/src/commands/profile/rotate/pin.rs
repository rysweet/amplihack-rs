//! `<root>/.auto-switch.d/rotate/pin`: the rotation pin (issue #1691).
//! `profile switch NAME` writes it after moving NAME's login into `~/.claude`;
//! `profile switch --none` removes it. While it names a profile, no cycle
//! swaps the login away, except while the pinned login, or a different live
//! login the pin would hold, cannot serve (issue #3981): it has a limit
//! event this cycle (issue #3997), or its stored reading in `usage.json`
//! shows a window at 100% that has not reset. Then the cycle runs as if no
//! pin were set, and the pin holds again once neither holds. This is the only module
//! that reads or writes it.
//!
//! The pin is a separate file, not a ledger field, so a `rotate watch`
//! started before the upgrade still loads the ledger; it ignores the pin
//! until restarted.

use super::decide::target_msg::utc_minute;
use super::ledger::RotateState;
use super::log::msg;
use super::spend_blocks::kind_label;
use super::step_block::full_reading;
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{
    euid, read_bounded_nofollow, write_private_atomic,
};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::pointer::parse_name;
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::MetadataExt;

/// The longest pin read; a name is far shorter.
const MAX_PIN: u64 = 256;

/// What the pin file says. Never holds the raw bytes of a bad file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinState {
    None,
    Pinned(ProfileName),
    /// The pin names a profile whose directory is gone.
    Missing(ProfileName),
    /// A symlink, a non-file, too large, not this user's, writable by
    /// others, or not a name.
    Unreadable,
}

/// What a cycle does about the pin: go on, go on after logging the line, or
/// stop with the line and record the cycle as held.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gate {
    Open,
    Ignored(String),
    Held(String),
}

/// Reads the pin. Never fails: anything it cannot trust is `Unreadable`, so
/// a cycle fails closed rather than swapping unexpectedly.
pub fn read(rs: &RotateState) -> PinState {
    let raw = match read_bounded_nofollow(&rs.pin, MAX_PIN) {
        Ok(None) => return PinState::None,
        // Stricter than the ledger: amplihack writes the pin 0600, so any
        // group or other write bit means someone else may have chosen it.
        Ok(Some((raw, m))) if m.uid() == euid() && m.mode() & 0o022 == 0 => raw,
        Ok(Some(_)) | Err(_) => return PinState::Unreadable,
    };
    let Some(name) = parse_name(&raw) else {
        return PinState::Unreadable;
    };
    match fs::symlink_metadata(rs.root.join(name.as_str())) {
        Ok(m) if m.file_type().is_dir() => PinState::Pinned(name),
        _ => PinState::Missing(name),
    }
}

/// Pins rotation to `name`: private, atomic, and replacing a symlink or an
/// empty directory at the path (never what a symlink points to).
pub fn write(rs: &RotateState, name: &ProfileName) -> Result<(), ProfileError> {
    rs.ensure()?;
    if fs::symlink_metadata(&rs.pin).is_ok_and(|m| !m.is_file()) {
        clear(rs)?;
    }
    write_private_atomic(&rs.dir, "pin", format!("{name}\n").as_bytes()).map_err(ProfileError::Io)
}

/// Removes the pin: a file, a symlink (not its target) or an empty
/// directory. Anything else is refused and left alone. `true` when
/// something was removed.
pub fn clear(rs: &RotateState) -> Result<bool, ProfileError> {
    let m = match fs::symlink_metadata(&rs.pin) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    let ft = m.file_type();
    let removed = if ft.is_file() || ft.is_symlink() {
        fs::remove_file(&rs.pin)
    } else if ft.is_dir() {
        fs::remove_dir(&rs.pin)
    } else {
        return Err(not_a_file(rs));
    };
    match removed {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) if ft.is_dir() => Err(not_a_file(rs)),
        Err(e) => Err(e.into()),
    }
}

fn not_a_file(rs: &RotateState) -> ProfileError {
    ProfileError::RotateRefused(format!(
        "pin path {} is not a file; remove it by hand",
        rs.pin.display()
    ))
}

/// Why a login a pin would hold cannot serve (issue #3981): its limit kind
/// token, and the stated reset of the full window its stored reading shows;
/// no reset for a limit event of this cycle (issue #3997).
pub type Unserving = (&'static str, Option<i64>);

/// The single decision point for the pin: `run_cycle`, `--dry-run` and any
/// other selection path (the credit overflow of #1606) ask it before
/// measuring. A pin wins even over a drifted live login; a pin naming a
/// removed profile is ignored, so a deleted profile cannot freeze rotation.
///
/// Issue #3981: a pin is ignored while a login it would hold cannot serve,
/// that is while [`cannot_serve`] finds it in `out` (as [`unserving`] builds
/// it) on the pinned login or on `live`, the login in `~/.claude`, when that
/// is another profile. The second case is the login a cycle moved to while
/// the pinned login could not serve: the pin would hold the host there
/// unmeasured, so a login there that cannot serve must release the pin too,
/// or the host stalls on a login nobody chose. Pure: reads no clock and does
/// no I/O.
pub fn gate(
    state: &PinState,
    live: Option<&ProfileName>,
    out: &BTreeMap<ProfileName, Unserving>,
) -> Gate {
    match state {
        PinState::None => Gate::Open,
        PinState::Pinned(n) => match cannot_serve(n, live, out) {
            Some((who, why)) => Gate::Ignored(not_followed_line(n, who, why)),
            None => Gate::Held(msg::held(n)),
        },
        PinState::Unreadable => Gate::Held(msg::PIN_UNREADABLE.to_string()),
        PinState::Missing(n) => Gate::Ignored(msg::pin_missing(n)),
    }
}

/// The login a pin on `pinned` would hold that cannot serve, with why:
/// `pinned` itself first, then `live` when it names another profile. `None`
/// when both can. Every limit kind counts, as it does for the decision.
pub fn cannot_serve<'a>(
    pinned: &'a ProfileName,
    live: Option<&'a ProfileName>,
    out: &BTreeMap<ProfileName, Unserving>,
) -> Option<(&'a ProfileName, Unserving)> {
    let other = live.filter(|l| *l != pinned);
    [Some(pinned), other]
        .into_iter()
        .flatten()
        .find_map(|who| out.get(who).map(|why| (who, *why)))
}

/// Why a login cannot serve, as the pin lines give it: the limit's fixed
/// label and the reset of its full window, or that it met it this cycle.
fn cause((kind, until): Unserving) -> String {
    match until {
        Some(at) => format!("{} until {}", kind_label(kind), utc_minute(at)),
        None => format!("{} this cycle", kind_label(kind)),
    }
}

/// Issue #3981: the line of a cycle that does not follow the pin on `name`
/// because `who`, the pinned login or another live login the pin would keep
/// unmeasured, cannot serve, for `why`.
pub fn not_followed_line(name: &ProfileName, who: &ProfileName, why: Unserving) -> String {
    format!(
        "skip: pin on {name} not followed: {who} has no room ({})",
        cause(why)
    )
}

/// What [`gate`] and [`status_line`] read as logins that cannot serve at
/// `now`: for the login `state` pins and for `live`, a limit event of this
/// cycle (`limited`, issue #3997), else a full window its stored reading in
/// `usage.json` shows (`step_block::full_reading`), so a login used outside
/// any amplihack step still releases the pin when its window fills; the pin
/// holds again at the reset, or as soon as a newer reading shows room.
/// Nothing is stored.
///
/// A `usage.json` that is absent or cannot be read adds nothing, so the pin
/// then holds as before. Read-only.
pub fn unserving(
    rs: &RotateState,
    state: &PinState,
    live: Option<&ProfileName>,
    limited: &BTreeMap<ProfileName, &'static str>,
    now: i64,
) -> BTreeMap<ProfileName, Unserving> {
    let pinned = match state {
        PinState::Pinned(n) => Some(n),
        _ => None,
    };
    let mut out = BTreeMap::new();
    for who in [pinned, live].into_iter().flatten() {
        let event = limited.get(who).map(|kind| (*kind, None));
        let full = || full_reading(&rs.root, who, now).map(|(kind, at)| (kind, Some(at)));
        if let Some(why) = event.or_else(full) {
            out.insert(who.clone(), why);
        }
    }
    out
}

/// The `rotate status` `hold:` line, or `None` with no pin. A pin [`gate`]
/// ignores for a login that cannot serve says so, with that login and why;
/// a pin that holds a live login other than the pinned one names that
/// login, so status never reads as if the host were on the pinned login
/// when it is not.
pub fn status_line(
    state: &PinState,
    live: Option<&ProfileName>,
    out: &BTreeMap<ProfileName, Unserving>,
) -> Option<String> {
    Some(match state {
        PinState::None => return None,
        PinState::Pinned(n) => match cannot_serve(n, live, out) {
            Some((who, why)) if who == n => {
                format!(
                    "hold: {n} (not followed while it has no room: {})",
                    cause(why)
                )
            }
            Some((who, why)) => format!(
                "hold: {n} (live login {who}; not followed while {who} has no room: {})",
                cause(why)
            ),
            None => match live.filter(|l| *l != n) {
                Some(l) => format!("hold: {n} (holding live login {l}, not {n})"),
                None => format!("hold: {n}"),
            },
        },
        PinState::Missing(n) => format!("hold: {n} (profile missing; ignored)"),
        PinState::Unreadable => "hold: unreadable".to_string(),
    })
}

/// The live login `rotate status` hands to [`unserving`] and [`status_line`]:
/// the one identified in `~/.claude`, as the cycle gate uses, else the
/// ledger's record when nothing could be identified (issue #3981).
pub(super) fn status_live(
    identified: Option<&super::identify::LiveId>,
    ledger_live: Option<&str>,
) -> Option<ProfileName> {
    identified
        .and_then(super::observe::live_name)
        .cloned()
        .or_else(|| ProfileName::parse(ledger_live?).ok())
}
