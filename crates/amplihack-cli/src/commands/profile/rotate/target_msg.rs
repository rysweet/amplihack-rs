//! The lines of target choice (issue #2910, D9 to D11): the ALERT a cycle
//! with no move writes (the no-target line, in one of two wordings, or a stay
//! note), the `reject:` lines (issue #3105: also one for each plan login
//! that met a limit this cycle), and the reason a login carries on the `cycle`
//! line. See "Rotate no target" and "Rotate confirmation" in
//! docs/reference/profile-command.md.
//!
//! Every text is fixed or built from a profile name, a whole number, a time
//! to the minute or a label this binary owns. None carries what a server, a
//! credentials file or a stored reason chose.

use super::super::alert::NO_CAPACITY;
use super::super::damp::hold_end;
use super::super::identify::LiveId;
use super::super::log::msg::pct;
use super::super::log::{Shown, msg};
use super::super::measure::ProbeLabel;
use super::super::observe::{Snap, live_name};
use super::super::overflow::{Hold, Tag};
use super::super::settings::Settings;
use super::super::spend_blocks::kind_label;
use super::Reading;
use super::target::{NoMove, Unfit};
use super::target_confirm::Unconfirmed;
use super::target_seen::{Basis, Seen};
use crate::commands::profile::name::ProfileName;

#[path = "target_msg_credit.rs"]
mod credit;
#[path = "target_msg_tally.rs"]
mod tally;
pub(in crate::commands::profile::rotate) use tally::tally;
#[path = "target_msg_ceiling.rs"]
pub(in crate::commands::profile::rotate) mod ceiling;
#[path = "target_msg_reject.rs"]
mod reject;
pub use reject::{limited, reject};

/// The ALERT key kind of the no-target line when no login has capacity.
pub const KEY_NO_CAPACITY: &str = NO_CAPACITY;
/// The key kind of the no-target line in its `no capacity known` wording.
pub const KEY_KNOWN: &str = "no-capacity/known";
/// The key kinds of the stay notes.
pub const KEY_STAY: &str = "no-capacity/stay";
pub const KEY_HELD: &str = "no-capacity/held";
pub const KEY_UNCONFIRMED: &str = "no-capacity/unconfirmed";
/// Issue #1906: the stay when no target has session room by the margin.
pub const KEY_SESSION_ROOM: &str = "no-capacity/session-room";
/// #3734: that stay with a target's room unknown, a kind of its own so its line is written afresh.
pub const KEY_SESSION_ROOM_UNKNOWN: &str = "no-capacity/session-room-unknown";
/// The key kind of the line for a marked overflow held by plan logins.
pub const KEY_OVERFLOW_HELD: &str = "no-capacity/overflow-held";
/// The key kind of the no-target line with a session on a credit login (#3601).
pub const KEY_CREDIT_SESSION: &str = "no-capacity/credit-session";

/// A time no calendar can show.
const NO_TIME: &str = "an unknown time";

/// One ALERT-branch line: the ALERT kind (which decides whether it may be
/// advisory), the kind its key is made from, the text, and whether it is a
/// stay note (printed as `would stay (...)` by `--dry-run`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub kind: &'static str,
    pub key_kind: &'static str,
    pub text: String,
    pub stay: bool,
}

/// `t` as UTC to the minute, `%Y-%m-%dT%H:%MZ`, with the seconds dropped; one
/// fixed text for a time outside the calendar's range.
pub fn utc_minute(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0).map_or_else(
        || NO_TIME.to_string(),
        |d| d.format("%Y-%m-%dT%H:%MZ").to_string(),
    )
}

fn minutes(age: u64) -> u64 {
    age / 60
}

/// The stay note for a cycle that did not move although the live login has
/// room (D10); `None` for [`NoMove::NoTarget`], which is the no-target line.
pub fn stay_note(m: &NoMove, s: &Settings) -> Option<String> {
    match m {
        NoMove::NoTarget => None,
        NoMove::LessRoom { most, room, needs } => {
            // A figure the cycle did not measure is said in words, not as 0.
            let room = room.map_or_else(|| "unknown".to_string(), |r| r.to_string());
            let best = most.map_or_else(
                || "only a login in another organisation has room".to_string(),
                |m| format!("best other login has room {m}"),
            );
            Some(format!(
                "stay: live room {room}, {best}, a move needs {needs}"
            ))
        }
        NoMove::Held { to, session, since } => Some(format!(
            "stay: held after last swap ({since}s of {}s): {to} is at s={}%, at or above --session-at",
            s.hold,
            pct(*session)
        )),
        NoMove::Unconfirmed => Some("stay: no candidate confirmed by a fresh reading".to_string()),
        NoMove::LiveAboveRoom { room } => Some(ceiling::live_stay(*room)),
        NoMove::NoSessionRoom {
            next_reset,
            unknown,
        } => {
            let next = next_reset.map_or_else(
                || "next session reset unknown".to_string(),
                |t| format!("next session reset {}", utc_minute(t)),
            );
            // Issue #3734: an unknown login may have room, so the note claims only the known ones.
            let (who, unknown) = match unknown {
                0 => ("no target", String::new()),
                n => ("no known target", format!(", {n} unknown")),
            };
            Some(format!(
                "stay: {who} has session room below --session-at {}% by --margin {}{unknown}, {next}",
                s.session_at, s.margin
            ))
        }
    }
}

/// The counts of the no-target line (D9) and whether every login counted is
/// known to have no room (a window at 100%, a spend limit or a limit event
/// this cycle).
fn counts(seen: &Seen) -> (String, bool) {
    let t = tally(seen);
    let mut parts: Vec<String> = t
        .unknown
        .iter()
        .map(|(label, n)| format!("{n} unknown ({})", label.as_str()))
        .collect();
    for (reason, n) in &t.not_read {
        parts.push(format!("{n} not read ({reason})"));
    }
    let mut push = |n: usize, text: String| {
        if n > 0 {
            parts.push(format!("{n} {text}"));
        }
    };
    push(t.sign_in, "needs sign-in".to_string());
    push(t.failed, "failed".to_string());
    push(t.limited, "hit a limit this cycle".to_string());
    push(t.exhausted, "exhausted".to_string());
    push(t.above, format!("above week ceiling {}%", seen.week_max));
    let known = t.unknown.is_empty() && t.not_read.is_empty() && t.failed + t.above + t.other == 0;
    let text = if parts.is_empty() {
        "none".to_string()
    } else {
        parts.join(", ")
    };
    (text, known)
}

/// The no-target line (D9): `no profile has capacity` only when every other
/// plan login is known to have no room, `no capacity known` otherwise.
pub fn summary(live: &str, reading: &Reading, seen: &Seen) -> (&'static str, String) {
    let (counts, known) = counts(seen);
    let (key_kind, wording) = if known {
        (KEY_NO_CAPACITY, "no profile has capacity")
    } else {
        (KEY_KNOWN, "no capacity known")
    };
    let figures = msg::usage(&Shown::from_reading(*reading), " ");
    let text = format!("ALERT: {wording} live={live} {figures} (candidates: {counts})");
    (key_kind, text)
}

/// The line of a cycle that ends on [`super::Decision::Alert`]: the
/// excluded live login, the plan logins that kept work off the API key and
/// the API key with no room as before; then a stay note when the live login has
/// room and a reason not to move; else the no-target line. Issue #3601: a
/// session on a credit login adds [`credit::suffix`] to the hold and
/// API-key lines, and [`credit::session_alert`] replaces the
/// no-target line. Issue #3736: every one ends with the plan logins the
/// session line held back (`Seen::session_line`), so none goes unlogged.
pub fn alert_line(
    snap: &Snap,
    tag: Option<Tag>,
    live: &Reading,
    held: (&[ProfileName], &[(ProfileName, Hold)]),
    seen: &Seen,
    s: &Settings,
    reason: impl FnOnce() -> String,
) -> Line {
    let mut line = alert_body(snap, tag, live, held, seen, s, reason);
    line.text += &msg::session_line_held(&seen.session_line); // Issue #3736.
    line
}

/// [`alert_line`] without the session-line suffix.
fn alert_body(
    snap: &Snap,
    tag: Option<Tag>,
    live: &Reading,
    (key_held, overflow_held): (&[ProfileName], &[(ProfileName, Hold)]),
    seen: &Seen,
    s: &Settings,
    reason: impl FnOnce() -> String,
) -> Line {
    let other = |kind: &'static str, text: String| Line {
        kind,
        key_kind: kind,
        text,
        stay: false,
    };
    // Issue #2218: an excluded live login with no profile to move to. It
    // was not measured, so the reason is the exclusion, not its room.
    if snap.live_excluded
        && let LiveId::Known(n) = &snap.live
    {
        return other("excluded-live", msg::alert_excluded_live(n));
    }
    let name = live_name(&snap.live).map_or("-", ProfileName::as_str);
    // Issue #3538: the hold lines name the logins a stored reading counted full.
    let full = msg::counted_full(seen.extra.full.keys()) + &credit::suffix(snap);
    if !key_held.is_empty() {
        return other("key-held", msg::alert_key_held(name, key_held) + &full);
    }
    // Logins that are only unread keep the no-capacity line, which counts them.
    if overflow_held
        .iter()
        .any(|(_, why)| *why != Hold::NotMeasured)
    {
        return Line {
            kind: NO_CAPACITY,
            key_kind: KEY_OVERFLOW_HELD,
            text: msg::alert_overflow_held(name, overflow_held) + &full,
            stay: false,
        };
    }
    if let LiveId::Known(n) = &snap.live
        && tag == Some(Tag::On)
        && snap.platform_live()
    {
        return other(
            "platform-no-room",
            msg::alert_platform_stuck(&reason(), n) + &full,
        );
    }
    if let Some(why) = &seen.why
        && let Some(text) = stay_note(why, s)
    {
        let key_kind = match why {
            NoMove::Held { .. } => KEY_HELD,
            NoMove::Unconfirmed => KEY_UNCONFIRMED,
            NoMove::NoSessionRoom { unknown: 0, .. } => KEY_SESSION_ROOM,
            NoMove::NoSessionRoom { .. } => KEY_SESSION_ROOM_UNKNOWN,
            NoMove::LessRoom { .. } | NoMove::NoTarget | NoMove::LiveAboveRoom { .. } => KEY_STAY,
        };
        return Line {
            kind: NO_CAPACITY,
            key_kind,
            text,
            stay: true,
        };
    }
    if let Some(line) = credit::session_alert(snap, name, seen) {
        return line;
    }
    let (key_kind, text) = summary(name, live, seen);
    Line {
        kind: NO_CAPACITY,
        key_kind,
        text,
        stay: false,
    }
}

/// The reason `name` carries on the `cycle` line (D11): an unknown reading
/// with its label and any last good reading, or, after the figures, a limit
/// event this cycle with its fixed kind label, or a week above the ceiling.
pub fn annotate(seen: &Seen, name: &ProfileName, shown: &mut Shown) {
    let Some(st) = seen.logins.get(name) else {
        return;
    };
    match &st.basis {
        Basis::LastGood {
            label,
            reading,
            age,
            ..
        } => {
            shown.label = Some(label.as_str());
            shown.note = Some(format!(
                "last {} {}m ago",
                msg::usage(&Shown::from_reading(*reading), ","),
                minutes(*age)
            ));
        }
        Basis::Unknown(label) => shown.label = Some(label.as_str()),
        // A login the cycle did not read is not on the `cycle` line at all:
        // its `skip:` line says why, and the no-target counts carry it.
        Basis::Failed | Basis::NotRead(_) | Basis::IdentityUnavailable | Basis::NeedsSignIn => {}
        Basis::Probe => {
            if let Some(kind) = seen.extra.limited.get(name) {
                shown.note = Some(format!("hit its {} this cycle", kind_label(kind)));
            } else if st.fit == Err(Unfit::AboveCeiling) {
                shown.note = Some(format!("above ceiling {}%", seen.week_max));
            }
        }
    }
}

/// The whole `swap` line (F8): the target figures of [`swap_target`] and
/// the shared `swap` text. A cycle emits it as it stands and `--dry-run`
/// prefixes it with `would `, so the two cannot drift apart. A swap is made
/// on a fresh reading (issue #3105). A failed-probe swap during the hold, and
/// a swap after a failed live re-read (issue #3489), also log the high-use
/// evidence. Issue #2820, kept for a live login that cannot run (#3848
/// ruling): a target taken on the reading the decision used, with no
/// candidate confirmed, ends with ` unconfirmed (<why>, reading <n>s old)`.
/// Off a login with a limit event this cycle, the reason is the event and
/// the line says which limit (issue #4151). Issue #3601: a fallback onto a plan login at or above `--session-at` adds
/// [`credit::fallback`]. Issue #3689: a target taken ahead of overflow adds
/// `msg::model_way`.
pub fn swap_line(
    seen: &Seen,
    from: &ProfileName,
    to: &ProfileName,
    live: &Shown,
    target: Shown,
    reason: super::Reason,
    (snap, settings): (&Snap, &Settings),
) -> String {
    let credit = credit::fallback((seen, snap, settings), to, target.session, reason);
    let mut line = msg::swap(from, to, live, &swap_target(seen, to, target), reason);
    let limited = seen.extra.limited.get(from).copied().map(kind_label);
    if limited.is_some() {
        reason.name_limit_event(&mut line);
    }
    line.push_str(&credit);
    line.push_str(&msg::model_way(seen.model_way.as_ref(), to));
    line.push_str(&msg::serve_way(seen.serve_way.as_ref(), to)); // #3758.
    line.push_str(&ceiling::suffix(seen.above_ceiling.as_ref(), to)); // #3860.
    if let Some(ev) = seen.live_no_room {
        line.push_str(&ev.clause()); // Issue #3994: why a failed read moved it.
    }
    if let Some(evidence) = &seen.failed_probe_use {
        line.push_str(&format!("; {evidence}"));
    }
    line.push_str(&hold_end::suffix(seen.hold_ended.as_ref(), from));
    if let Some((_, why)) = seen.unconfirmed.as_ref().filter(|(n, _)| n == to) {
        line.push_str(&format!(" unconfirmed ({})", why.text()));
    }
    if let Some(kind) = limited {
        line.push_str(&format!("; live {from} has no room: {kind} this cycle"));
    }
    line
}

/// Issue #3702, fault 4: the target reading a `swap` line shows for `to`,
/// whose probe is `p`. The swap record of a target taken without a fresh
/// reading is written from it ([`Seen::used`]), so a line that shows finite
/// figures is never followed by "no finite measured reading".
pub fn line_reading(seen: &Seen, to: &ProfileName, p: &super::Probed) -> Reading {
    swap_target(seen, to, Shown::of(p)).reading
}

/// The target figures of a `swap` line: a target chosen on its last good
/// reading shows that reading, its age and, issue #3734, when it was taken
/// (UTC); one taken unread at a limit (#2820) shows its figures and how old
/// they are; any other shows its figures as read, with no `cycle`-line
/// reason. Only [`swap_line`] builds the line.
fn swap_target(seen: &Seen, to: &ProfileName, shown: Shown) -> Shown {
    match seen.logins.get(to).map(|st| &st.basis) {
        Some(Basis::LastGood {
            reading, age, at, ..
        }) => Shown {
            note: format!("last {}m ago at {}", minutes(*age), utc_minute(*at)).into(),
            ..Shown::from_reading(*reading)
        },
        _ => {
            // A target left unread at a limit (#2820) says how old its figures are.
            let note = match &seen.unconfirmed {
                Some((n, Unconfirmed::TimeLimit { age })) if n == to => {
                    Some(format!("read {}m ago", minutes(*age)))
                }
                _ => None,
            };
            Shown {
                label: None,
                note,
                ..shown
            }
        }
    }
}

#[cfg(test)]
#[path = "tests_issue_2910_lines.rs"]
mod tests_issue_2910_lines;

#[cfg(test)]
#[path = "tests_issue_3702_record.rs"]
mod tests_issue_3702_record;
