//! Writer side of the no-capacity notice: computes
//! `<root>/.auto-switch.d/capacity.json` from readings the callers already
//! have (status line, `profile usage`, the rotator), and the one-line
//! warnings `amplihack claude` and `amplihack recipe run` print.
//!
//! Nothing here makes a request or changes a caller's output or exit code:
//! write problems go to the debug log only. The one thing a writer hands
//! back is [`keychain_notes`]: a line for each overflow profile left out of
//! the count because its macOS Keychain could not be read (issue #2885),
//! which the caller prints or logs, so that the profile is not taken for one
//! with no login. The file holds profile names,
//! never account keys, e-mail addresses, tokens or paths. The reader is
//! `amplihack_utils::claude_capacity`. See "When no account has capacity" in
//! docs/reference/profile-command.md.

use super::candidate::{
    OverflowPool, adjusted, has_room, is_exhausted, overflow_usable, regains, regains_at,
};
use super::config::{self, Config};
use super::fsx;
use super::overflow_inputs::OverflowInputs;
use super::own_login::unreadable_note;
use super::state::{Ledger, State, UsageFile};
use super::usage::{Reading, ReadingSource, Window};
use crate::commands::profile::keychain::Cause;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::Gate;
use crate::commands::profile::rotate::plan_room::room;
use crate::commands::profile::store::ProfileStore;
use crate::commands::profile::{rotate, usage_cmd};
use amplihack_utils::claude_capacity::{self as cap, CapacityFile, State as Cap};
use chrono::DateTime;
use std::collections::BTreeMap;
use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

/// A file whose reset is unknown is rewritten this often while the state
/// holds, so the reader's 5-hour bound does not expire a still-true state.
const HEARTBEAT_SECS: i64 = 3600;
const HARD_LIMIT: u8 = 100;

/// The rotator's own reading of one profile.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Rotated {
    Measured {
        session: f64,
        week: f64,
    },
    /// The session or weekly limit is reached.
    Exhausted,
    /// The probe failed: counts as no reading.
    Failed,
}

/// What a writer knows about one profile.
#[derive(Debug, Clone, PartialEq)]
pub enum Evidence {
    /// The `usage.json` reading of the account live in the profile.
    Usage(Reading),
    /// The rotator's reading. `stored` is the profile's `usage.json` entry,
    /// used only for reset times.
    Rotation {
        reading: Rotated,
        stored: Option<Reading>,
    },
}

/// One account that is over the threshold.
struct Over {
    hard: bool,
    /// When it has capacity again; `None` when unknown.
    reset: Option<i64>,
}

/// The time a set of over windows clears: the latest of their resets, or
/// `None` when any of them is unknown or there are none.
fn latest(resets: &[Option<i64>]) -> Option<i64> {
    if resets.is_empty() {
        return None;
    }
    resets
        .iter()
        .copied()
        .collect::<Option<Vec<_>>>()?
        .into_iter()
        .max()
}

/// `w`, when its reset is still ahead.
pub(crate) fn future(w: Option<&Window>, now: i64) -> Option<&Window> {
    w.filter(|w| w.resets_at > now)
}

/// The resets of the windows of `r` at or above `threshold`.
fn over_resets(r: &Reading, threshold: u8, now: i64) -> Vec<Option<i64>> {
    [r.five_hour.as_ref(), r.seven_day.as_ref()]
        .into_iter()
        .filter(|w| adjusted(*w, now) >= f64::from(threshold))
        .map(|w| w.map(|w| w.resets_at))
        .collect()
}

fn classify(e: Option<&Evidence>, threshold: u8, now: i64) -> Option<Over> {
    match e? {
        Evidence::Usage(r) => {
            let limit_failure = r.source == ReadingSource::UsageLimitFailure
                && (future(r.five_hour.as_ref(), now).is_some()
                    || future(r.seven_day.as_ref(), now).is_some());
            let hard = is_exhausted(Some(r), HARD_LIMIT, now) || limit_failure;
            if !hard && !is_exhausted(Some(r), threshold, now) {
                return None;
            }
            let mut resets = over_resets(r, threshold, now);
            if resets.is_empty() {
                // A usage-limit failure below the threshold: its live windows.
                resets = [r.five_hour.as_ref(), r.seven_day.as_ref()]
                    .into_iter()
                    .filter_map(|w| future(w, now).map(|w| Some(w.resets_at)))
                    .collect();
            }
            Some(Over {
                hard,
                reset: latest(&resets),
            })
        }
        Evidence::Rotation { reading, stored } => {
            let stored_reset = |w: Option<&Window>| future(w, now).map(|w| w.resets_at);
            match *reading {
                Rotated::Failed => None,
                Rotated::Exhausted => Some(Over {
                    hard: true,
                    reset: stored
                        .as_ref()
                        .and_then(|r| latest(&over_resets(r, threshold, now))),
                }),
                Rotated::Measured { session, week } => {
                    let t = f64::from(threshold);
                    if session.max(week) < t {
                        return None;
                    }
                    let s = stored.as_ref();
                    let mut resets = Vec::new();
                    if session >= t {
                        resets.push(s.and_then(|r| stored_reset(r.five_hour.as_ref())));
                    }
                    if week >= t {
                        resets.push(s.and_then(|r| stored_reset(r.seven_day.as_ref())));
                    }
                    Some(Over {
                        hard: session.max(week) >= f64::from(HARD_LIMIT),
                        reset: latest(&resets),
                    })
                }
            }
        }
    }
}

/// A plan profile's evidence as the overflow gate sees it: when it regains
/// capacity, and whether it has room (issue #1804). The same helpers as
/// [`super::candidate::select_with_overflow`] ([`regains`], [`has_room`]),
/// so the file says overflow is usable when the selection would move onto it.
/// The login check is not here: each writer applies it first, through
/// [`OverflowInputs::refuse_key`]. `None` for no reading (none, or a failed probe), which is
/// neither a known reset nor room.
fn gate_view(e: Option<&Evidence>, g: &Gate, now: i64) -> Option<(Option<i64>, bool)> {
    match e? {
        Evidence::Usage(r) => Some((regains(r, g, now), has_room(r, now))),
        Evidence::Rotation { reading, stored } => match *reading {
            Rotated::Failed => None,
            Rotated::Exhausted => Some((stored.as_ref().and_then(|r| regains(r, g, now)), false)),
            Rotated::Measured { session, week } => {
                let reset = |w: Option<&Window>| w.map(|w| w.resets_at);
                let resets = stored.as_ref().map_or((None, None), |r| {
                    (reset(r.five_hour.as_ref()), reset(r.seven_day.as_ref()))
                });
                Some((regains_at(g, (session, week), resets), room(session, week)))
            }
        },
    }
}

/// The capacity file for `profiles`, keyed by profile name in `evidence`.
/// Excluded profiles never count. The state is decided by the plan profiles
/// (not overflow, and never an API-key profile, issue #1804): `ok` while one
/// is under the threshold. When every plan
/// profile is over it, an overflow profile still makes the state `ok` when
/// auto-switch could move onto it (issue #1606): no plan profile has room
/// and the earliest plan reset is far enough away ([`gate_view`], the
/// selection's helpers, not the auto-switch threshold),
/// and the profile has no spend block ([`overflow_usable`]; its own plan
/// reading does not count, as in the selection and the rotator). The API
/// key also needs a view of every plan profile: one with none may have room,
/// and the selection holds the key back for it. The
/// rotator also forces `ok` while the live login is on an overflow profile
/// (`refresh_from_rotation`). Pure.
pub fn compute(
    profiles: &[ProfileName],
    evidence: &BTreeMap<String, Evidence>,
    cfg: &Config,
    overflow: &OverflowPool<'_>,
    now: i64,
    writer: &str,
) -> CapacityFile {
    let eligible: Vec<&ProfileName> = profiles
        .iter()
        .filter(|p| !cfg.exclude.contains(p) && overflow.is_plan(p))
        .collect();
    let mut over: Vec<(String, Over)> = eligible
        .iter()
        .filter_map(|p| {
            classify(evidence.get(p.as_str()), cfg.threshold, now).map(|o| (p.to_string(), o))
        })
        .collect();
    over.sort_by(|a, b| a.0.cmp(&b.0));
    let gate_allows = |g: Gate| {
        let views: Vec<(Option<i64>, bool)> = eligible
            .iter()
            .filter_map(|p| gate_view(evidence.get(p.as_str()), &g, now))
            .collect();
        let earliest_plan_reset = views.iter().filter_map(|v| v.0).min();
        !views.iter().any(|v| v.1) && g.far(earliest_plan_reset, now)
    };
    let every_plan_known = overflow.gate.is_some_and(|g| {
        eligible
            .iter()
            .all(|p| gate_view(evidence.get(p.as_str()), &g, now).is_some())
    });
    let overflow_usable = || {
        overflow.gate.is_some_and(gate_allows)
            && overflow.order.iter().any(|o| {
                (every_plan_known || Some(o) != overflow.platform)
                    && profiles.contains(o)
                    && !cfg.exclude.contains(o)
                    && overflow_usable(o.as_str(), overflow.blocked)
            })
    };
    let all_over = !eligible.is_empty() && over.len() == eligible.len();
    let state = if !all_over || overflow_usable() {
        Cap::Ok
    } else if over.iter().all(|(_, o)| o.hard) {
        Cap::Exhausted
    } else {
        Cap::Low
    };
    let earliest_reset = match state {
        Cap::Ok => None,
        _ => over
            .iter()
            .filter_map(|(_, o)| o.reset)
            .min()
            .and_then(|r| DateTime::from_timestamp(r, 0)),
    };
    CapacityFile {
        version: cap::VERSION,
        state,
        threshold: cfg.threshold,
        over: over.into_iter().map(|(name, _)| name).collect(),
        earliest_reset,
        written_at: DateTime::from_timestamp(now, 0).unwrap_or_default(),
        writer: writer.to_string(),
    }
}

/// The profiles under `root`, or `None` (logged) when they cannot be listed.
fn profiles(root: &Path) -> Option<Vec<ProfileName>> {
    match ProfileStore::new(root.to_path_buf()).list() {
        Ok(names) => Some(
            names
                .iter()
                .filter_map(|n| ProfileName::parse(n).ok())
                .collect(),
        ),
        Err(e) => {
            tracing::debug!(op = "capacity list profiles", error = %e);
            None
        }
    }
}

/// Whether a status-line reading can change the capacity file: it is at or
/// over `threshold`, or the file reports low or no capacity and may now be
/// wrong. A reading under the threshold with no such file cannot make every
/// plan profile over it, and an `ok` result never creates the file, so
/// [`refresh`] would write nothing. Checking first keeps that ordinary tick
/// from resolving profile kinds, which opens every login file.
pub fn refresh_due(root: &Path, reading: &Reading, threshold: u8, now: i64) -> bool {
    is_exhausted(Some(reading), threshold, now)
        || cap::read_at(root, DateTime::from_timestamp(now, 0).unwrap_or_default())
            .is_some_and(|f| f.state != Cap::Ok)
}

/// The lines for the overflow profiles [`OverflowInputs::refuse_no_login`]
/// took out because their Keychain could not be read (issue #2885), one
/// each, in the words selection uses ([`unreadable_note`]). An excluded
/// profile gets none: it never counts, whatever the Keychain says.
///
/// Without these, a profile left out only because the Keychain was locked
/// is indistinguishable from one with no login, while the launch guard and
/// `auto-switch status` name the Keychain.
fn keychain_notes(unreadable: &[(ProfileName, Cause)], cfg: &Config) -> Vec<String> {
    unreadable
        .iter()
        .filter(|(name, _)| !cfg.exclude.contains(name))
        .map(|(name, cause)| unreadable_note(name, *cause))
        .collect()
}

/// Issue #3645: `cfg` with every login whose last probe failed on
/// authentication (`probe-failed.json`) excluded, since the selection leaves
/// it out and so it is no capacity. A damaged record leaves none out; the
/// selection reports it, and this never prints.
fn without_failed(cfg: &Config, state: &State) -> Config {
    let mut cfg = cfg.clone();
    let failed = state
        .try_load_probe_failed()
        .map(|f| f.accounts)
        .unwrap_or_default();
    for p in failed.keys().filter_map(|k| ProfileName::parse(k).ok()) {
        if !cfg.exclude.contains(&p) {
            cfg.exclude.push(p);
        }
    }
    cfg
}

/// Recomputes and writes the capacity file from `usage` (status line and
/// `profile usage`). Never fails, never prints. Returns [`keychain_notes`]
/// for the caller to print; empty when nothing was computed. Both callers
/// print them, and a new caller must too.
pub fn refresh(state: &State, usage: &UsageFile, ledger: &Ledger, writer: &str) -> Vec<String> {
    // catch_unwind works only because the workspace builds with
    // `panic = "unwind"` (Cargo.toml): a bug here must not end the caller.
    catch_unwind(AssertUnwindSafe(|| {
        let eff = config::effective(&state.root);
        if !eff.on {
            return Vec::new();
        }
        let Some(profiles) = profiles(&state.root) else {
            return Vec::new();
        };
        let evidence = profiles
            .iter()
            .filter_map(|p| {
                let account = ledger.account_in(p.as_str());
                usage
                    .accounts
                    .get(account)
                    .map(|r| (p.to_string(), Evidence::Usage(r.clone())))
            })
            .collect();
        let now = fsx::now();
        // One home for the kinds, the Keychain lookups and the key check.
        let home = usage_cmd::home_dir();
        let mut overflow = OverflowInputs::load_at(&state.root, &eff.config, now, home.as_deref());
        // Kinds unknown: write nothing, and leave any existing file as it is.
        if overflow.kinds_unknown {
            return Vec::new();
        }
        let rotator = || {
            matches!(
                rotate::overflow_gate(&state.root).1,
                rotate::GateSource::Rotator(_)
            )
        };
        let unreadable = overflow.refuse_no_login(&state.root, home.as_deref());
        let notes = keychain_notes(&unreadable, &eff.config);
        if overflow.platform.is_some()
            && !overflow.key_counts(&state.root, home.as_deref(), rotator())
        {
            overflow.refuse_key();
        }
        write_if_changed(
            state,
            &compute(
                &profiles,
                &evidence,
                &without_failed(&eff.config, state),
                &overflow.pool(),
                now,
                writer,
            ),
            now,
        );
        notes
    }))
    .unwrap_or_default()
}

/// Recomputes and writes the capacity file from the rotator's readings.
/// Reset times come from `usage.json`. Never fails, never prints.
///
/// `on_credits`: the live login runs on a credit-backed overflow profile
/// (issue #1606), so work can go on whatever the plan readings say. The
/// result is then `ok`, which replaces an existing file but never creates
/// one (an `ok` result never does).
///
/// `key_usable`: the rotator's login check for the API-key profile passes,
/// so it could move onto it, and the file agrees with the move (issue #1804).
///
/// `home`: the rotator's home directory, for the kinds and for the Keychain
/// lookups of [`OverflowInputs::refuse_no_login`], so that this reads the
/// same `~/.claude` and asks the same Keychain as the cycle that called it,
/// and not `$HOME`.
///
/// Returns [`keychain_notes`] for the rotator to log
/// (`rotate::overflow_record::note_keychain`); empty when nothing was
/// computed.
pub fn refresh_from_rotation(
    root: &Path,
    readings: &[(ProfileName, Rotated)],
    now: i64,
    on_overflow: bool,
    key_usable: bool,
    home: Option<&Path>,
) -> Vec<String> {
    // See `refresh` on catch_unwind.
    catch_unwind(AssertUnwindSafe(|| {
        let eff = config::effective(root);
        if !eff.on {
            return Vec::new();
        }
        let state = match State::new(root) {
            Ok(s) => s,
            Err(e) => {
                tracing::debug!(op = "capacity open state", error = %e);
                return Vec::new();
            }
        };
        let Some(profiles) = profiles(&state.root) else {
            return Vec::new();
        };
        let usage = state.load_usage();
        let ledger = state.load_ledger();
        let ledger = ledger.inspect_err(|e| tracing::debug!(op = "capacity ledger", error = %e));
        let ledger = ledger.unwrap_or_default();
        let evidence = readings
            .iter()
            .map(|(p, reading)| {
                let stored = usage.accounts.get(ledger.account_in(p.as_str())).cloned();
                (
                    p.to_string(),
                    Evidence::Rotation {
                        reading: *reading,
                        stored,
                    },
                )
            })
            .collect();
        let mut overflow = OverflowInputs::load_at(&state.root, &eff.config, now, home);
        if overflow.kinds_unknown {
            return Vec::new();
        }
        let notes = keychain_notes(&overflow.refuse_no_login(&state.root, home), &eff.config);
        if !key_usable {
            overflow.refuse_key();
        }
        let mut file = compute(
            &profiles,
            &evidence,
            &without_failed(&eff.config, &state),
            &overflow.pool(),
            now,
            "rotate",
        );
        if on_overflow {
            file.state = Cap::Ok;
            file.over.clear();
            file.earliest_reset = None;
        }
        write_if_changed(&state, &file, now);
        notes
    }))
    .unwrap_or_default()
}

/// Writes `new` unless the file already says the same thing. An `Ok` state
/// never creates the file; an unknown reset is rewritten once an hour.
fn write_if_changed(state: &State, new: &CapacityFile, now: i64) {
    let at = DateTime::from_timestamp(now, 0).unwrap_or_default();
    match cap::read_at(&state.root, at) {
        None if new.state == Cap::Ok => return,
        Some(old)
            if old.state == new.state
                && old.over == new.over
                && old.threshold == new.threshold
                && old.earliest_reset == new.earliest_reset =>
        {
            let heartbeat = new.state != Cap::Ok
                && new.earliest_reset.is_none()
                && now.saturating_sub(old.written_at.timestamp()) >= HEARTBEAT_SECS;
            if !heartbeat {
                return;
            }
        }
        _ => {}
    }
    if let Err(e) = state.ensure() {
        tracing::debug!(op = "capacity ensure state dir", error = %e);
        return;
    }
    let bytes = match serde_json::to_vec_pretty(new) {
        Ok(b) => b,
        Err(e) => {
            tracing::debug!(op = "capacity serialize", error = %e);
            return;
        }
    };
    if let Err(e) = fsx::write_private_atomic(&state.dir, cap::FILE, &bytes) {
        tracing::debug!(op = "capacity write", kind = ?e.kind());
    }
}

/// The warning line for the current state, or `None` when there is nothing
/// to say (off, ok, missing, corrupt, past the reset, no root).
fn current_line() -> Option<String> {
    statusline_line(&cap::resolve_root()?)
}

/// `amplihack claude` / launch: one line to `out` when capacity is low or
/// exhausted. Silent for `-p` / `--print` and in nested recipe sessions.
pub fn launch_warning(args: &[String], out: &mut dyn Write) {
    if args.iter().any(|a| a == "-p" || a == "--print") || cap::nested_session() {
        return;
    }
    // See `refresh` on catch_unwind.
    if let Ok(Some(line)) = catch_unwind(current_line) {
        let _ = writeln!(out, "{line} — run '{}'", cap::INSPECT);
    }
}

/// `amplihack recipe run`: one line to `out` when capacity is low or
/// exhausted. Never refuses. Silent in nested recipe sessions.
pub fn recipe_warning(out: &mut dyn Write) {
    if cap::nested_session() {
        return;
    }
    // See `refresh` on catch_unwind.
    if let Ok(Some(line)) = catch_unwind(current_line) {
        let _ = writeln!(
            out,
            "amplihack recipe run: {line} — run '{}' (continuing anyway)",
            cap::INSPECT
        );
    }
}

/// The status-line warning for `root` (the wrapper's own root), or `None`.
pub fn statusline_line(root: &Path) -> Option<String> {
    let (state, file) = cap::current_now(root)?;
    cap::format_line(state, file.threshold, file.earliest_reset)
}

/// A writer that passes bytes through unchanged and remembers the last one,
/// so the status-line warning can start on a line of its own.
pub struct Tail<W: Write> {
    inner: W,
    last: Option<u8>,
}

impl<W: Write> Tail<W> {
    pub fn new(inner: W) -> Self {
        Self { inner, last: None }
    }

    /// Writes `line` on its own line: a newline first only when the output
    /// so far is non-empty and does not end with one.
    pub fn finish_with(mut self, line: &str) {
        let sep = if self.last.is_some_and(|b| b != b'\n') {
            "\n"
        } else {
            ""
        };
        // fail-quiet: status-line output contract.
        let _ = writeln!(self.inner, "{sep}{line}").and_then(|()| self.inner.flush());
    }
}

impl<W: Write> Write for Tail<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(buf)?;
        if n > 0 {
            self.last = Some(buf[n - 1]);
        }
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}
