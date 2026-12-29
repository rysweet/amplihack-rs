//! Measuring: the live login and every candidate, in parallel, with the
//! `profile usage` probe and its settings (`probe_limits`): the method, the
//! deadline and the bound. The live login is probed with `CLAUDE_CONFIG_DIR`
//! removed, so `claude` uses `~/.claude`. Claude's output is parsed and
//! dropped; only percentages, reset times and states leave this module.

use super::cycle::Ctx;
use super::decide::{Probed, Reading};
use super::inflight::{InFlight, Job};
pub(super) use super::inflight::{Key, join_pending};
use super::observe::Snap;
use crate::binary_finder::BinaryInfo;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::probe_limits::{self, ProbeMode};
use crate::commands::profile::store::ProfileStore;
use crate::commands::profile::usage_cmd::{self, Probe, RowReader};
use crate::commands::profile::usage_source::{ClaudeGate, LazyBinary, SourceEnv};
use std::collections::HashMap;
use std::fmt;
use std::hash::Hash;
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

// `probe_reading` belongs to `measure`; it has its own file to keep
// `measure.rs` under the line budget.
#[path = "probe_reading.rs"]
pub(super) mod probe_reading;
#[cfg(test)]
#[path = "tests_issue_2271_measure.rs"]
mod tests_issue_2271_measure;

pub(super) use probe_reading::reading;
pub use probe_reading::{ProbeLabel, label_for, label_of};

/// Whose login is in `~/.claude`.
#[derive(Clone, Copy)]
pub enum Live<'a> {
    Profile(&'a ProfileName),
    /// No profile owns it yet.
    Unowned,
    /// An API-key profile (issue #1700): never probed, since a probe costs
    /// tokens or times out; its reading is [`Probed::platform`].
    Platform,
    /// An excluded profile (issue #2218): never probed; [`Probed::excluded`].
    Excluded,
    /// Issue #3728: read earlier in the same cycle; only the candidates are
    /// read, and the live reading returned is a placeholder to be dropped.
    Done,
}

impl Live<'_> {
    /// Whether the live login is probed: API-key and excluded ones are not.
    pub fn probed(&self) -> bool {
        !matches!(self, Self::Platform | Self::Excluded | Self::Done)
    }

    /// The reading of a live login that is not probed.
    fn unprobed(&self) -> Probed {
        match self {
            Self::Excluded => Probed::excluded(),
            _ => Probed::platform(),
        }
    }
}

/// The probe method, as `profile usage` resolves it. A bad variable falls
/// back to the default order and warns on stderr. Only [`measure_ordered`]
/// calls this, once per cycle, so the warning is printed once per cycle;
/// anything else in the cycle uses [`mode_quiet`].
pub(super) fn mode() -> ProbeMode {
    let (mode, warning) = probe_limits::probe_mode_from_env();
    if let Some(w) = warning {
        eprintln!("{w}");
    }
    mode
}

/// [`mode`] with no warning: for a read later in a cycle whose
/// [`measure_ordered`] has already warned about the same variable (the
/// freshness gate's re-read, issue #1870 review round 4).
pub(super) fn mode_quiet() -> ProbeMode {
    probe_limits::probe_mode_from_env().0
}

/// The probe deadline, as `profile usage` resolves it without a flag. A bad
/// variable falls back to the default and warns on stderr, as a bad
/// parallelism variable does. Only [`measure_ordered`] calls this, once per
/// cycle, so the warning is printed once per cycle; anything else in the
/// cycle uses [`timeout_quiet`].
pub(super) fn timeout() -> Duration {
    let (secs, warning) = probe_limits::timeout_from_env(None);
    if let Some(w) = warning {
        eprintln!("{w}");
    }
    Duration::from_secs(secs)
}

/// [`timeout`] with no warning: for the freshness gate's time limit, set
/// after [`measure_ordered`] has already warned this cycle.
pub(super) fn timeout_quiet() -> Duration {
    Duration::from_secs(probe_limits::timeout_from_env(None).0)
}

/// The live probe and each candidate's by `claude` only, in the order of
/// `candidates`, with reset times kept for exhausted readings too: the held
/// cycle's spend-limit probe, which only `/usage` answers. The method,
/// deadline and bound are those `profile usage` uses; the live probe counts
/// against the bound.
pub fn measure(
    store: &ProfileStore,
    binary: &BinaryInfo,
    live: Live<'_>,
    candidates: &[ProfileName],
    now: i64,
) -> (Probed, Vec<(ProfileName, Probed)>) {
    let mode = mode();
    let timeout = timeout();
    let probes = candidates.len() + usize::from(live.probed());
    let (bound, warning) = probe_limits::parallel_from_host(probes);
    if let Some(w) = warning {
        eprintln!("{w}");
    }
    // As `profile usage` warns: with one of these set, every probe may
    // report that credential, so the readings say nothing about the logins.
    if let Some(var) = usage_cmd::env_credential_var(|k| std::env::var_os(k)) {
        eprintln!("{}", usage_cmd::env_credential_warning(var));
    }
    measure_with(store, binary, live, candidates, now, mode, timeout, bound)
}

/// [`measure`] with the method, deadline and bound given. The live probe and
/// the candidates share one pool of `bound` slots, the live probe first, so
/// at most `bound` run at once and a slot freed by any probe, the live one
/// included, goes to the next candidate. Claude's output is never kept.
#[allow(clippy::too_many_arguments)]
pub(super) fn measure_with(
    store: &ProfileStore,
    binary: &BinaryInfo,
    live: Live<'_>,
    candidates: &[ProfileName],
    now: i64,
    mode: ProbeMode,
    timeout: Duration,
    bound: usize,
) -> (Probed, Vec<(ProfileName, Probed)>) {
    let probe_live = || {
        let p = match live {
            Live::Platform | Live::Excluded | Live::Done => return live.unprobed(),
            Live::Profile(name) => {
                usage_cmd::probe_profile(store, binary, name, true, mode, timeout, now, false)
            }
            Live::Unowned => usage_cmd::probe_home(binary, mode, timeout, now, false),
        };
        reading("~/.claude", &p)
    };
    // Job 0 is the live probe, unless the live login is not probed.
    let skip = usize::from(live.probed());
    let jobs = skip + candidates.len();
    let mut probed = usage_cmd::pooled(jobs, bound, |i| match i.checked_sub(skip) {
        // A panic in the live probe is a bug; it reads as a failed probe.
        None => std::panic::catch_unwind(std::panic::AssertUnwindSafe(&probe_live))
            .unwrap_or_else(|_| Probed::failed()),
        Some(c) => {
            let name = &candidates[c];
            let p = usage_cmd::probe_profile(store, binary, name, false, mode, timeout, now, false);
            reading(name.as_str(), &p)
        }
    });
    let live = if skip == 1 {
        probed.remove(0)
    } else {
        live.unprobed()
    };
    (live, candidates.iter().cloned().zip(probed).collect())
}

// ---------------------------------------------------------------------------
// Issue #1844: reading in order, with reads that may outlast the cycle
// ---------------------------------------------------------------------------

/// The reads a watching rotator keeps across cycles (issue #1844).
pub type Reads = super::inflight::InFlight<Key, crate::commands::profile::usage_cmd::Probe>;

/// How long a cycle waits for its reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
    /// Until this instant; reads still running are used by a later cycle.
    Until(Instant),
    /// Until every read is done: the one-shot command and `--dry-run`.
    Full,
}

/// Two seconds before the next cycle is due, and at least one second after
/// `start`.
pub fn cycle_deadline(start: Instant, interval: Duration) -> Instant {
    let wait = interval
        .saturating_sub(Duration::from_secs(2))
        .max(Duration::from_secs(1));
    start + wait
}

/// One reading per key, in the order of `keys`: collect what earlier reads
/// returned, start a read for each key with no result and none in flight,
/// wait as `wait` says, then read each key. A key still in flight reads
/// failed and unknown, with `still_running` set; a later call uses its
/// result. Labels include a provisional 429 on a measured fallback
/// (`probe_reading::gathered_label`), resolved only for the live login.
pub fn gather<K>(
    fl: &mut InFlight<K, Probe>,
    keys: &[K],
    mut make: impl FnMut(&K) -> Job<Probe>,
    wait: Wait,
) -> Vec<(K, Probed, Option<ProbeLabel>)>
where
    K: Clone + Eq + Hash + Send + fmt::Display + 'static,
{
    for k in fl.drop_stale(Instant::now()) {
        eprintln!("warning: rotate: read of {k} still running after its limit; dropped");
    }
    let mut got: HashMap<K, Probe> = fl.collect().into_iter().collect();
    let jobs: Vec<(K, Job<Probe>)> = keys
        .iter()
        .filter(|k| !got.contains_key(*k) && !fl.busy(k))
        .map(|k| (k.clone(), make(k)))
        .collect();
    // Issue #1870: a result for a key not started now was started by an
    // earlier cycle, so it is `carried` and has no reading time.
    let started: Vec<K> = jobs.iter().map(|(k, _)| k.clone()).collect();
    let bound = fl.bound();
    fl.start_all(jobs, bound);
    let more = match wait {
        Wait::Until(t) => fl.wait(t),
        Wait::Full => fl.wait_all(),
    };
    got.extend(more);
    for k in fl.take_panicked() {
        eprintln!("warning: rotate: read of {k} panicked; no result");
    }
    keys.iter()
        .map(|k| {
            let (probed, label) = match got.remove(k) {
                Some(p) => {
                    let mut probed = reading(&k.to_string(), &p);
                    probed.carried = !started.contains(k);
                    let label = probe_reading::gathered_label(&p, &probed);
                    (probed, label)
                }
                None if fl.busy(k) => {
                    let mut p = Probed::failed();
                    p.still_running = true;
                    (p, Some(ProbeLabel::StillRunning))
                }
                // A read that panicked, or that a stop cancelled, said nothing
                // about its login (S2): no label, so no last good reading.
                None => (Probed::failed(), None),
            };
            (k.clone(), probed, label)
        })
        .collect()
}

/// The live login and each candidate read in order (passive, direct,
/// `claude`), as `profile usage` reads them. A watching rotator keeps reads
/// that outlast the cycle in `ctx.in_flight` and waits only until two
/// seconds before the next cycle is due from `start`; any other cycle waits
/// for every read. Issue #3728: a watch cycle's walk passes the instant it
/// started for each of its reads, so they share one deadline.
/// Issue #2910: also the label of each candidate whose probe said nothing.
pub fn measure_ordered(
    ctx: &Ctx,
    snap: &Snap,
    live: Live<'_>,
    (candidates, unbound): (&[ProfileName], &[ProfileName]),
    now: i64,
    start: Instant,
) -> Gathered {
    let mode = ctx.read_only_mode().unwrap_or_else(mode);
    let timeout = timeout();
    let n = candidates.len() + unbound.len() + usize::from(live.probed());
    let (claude_bound, warning) = probe_limits::parallel_from_host(n);
    if let Some(w) = warning {
        eprintln!("{w}");
    }
    let (direct_bound, warning) = probe_limits::direct_parallel_from_env(n);
    if let Some(w) = warning {
        eprintln!("{w}");
    }
    if let Some(var) = usage_cmd::env_credential_var(|k| std::env::var_os(k)) {
        eprintln!("{}", usage_cmd::env_credential_warning(var));
    }
    let bound = match mode {
        ProbeMode::Auto | ProbeMode::Text | ProbeMode::ControlOnly => claude_bound,
        ProbeMode::Ordered | ProbeMode::Direct => direct_bound,
    };
    let reader = Arc::new(reader(
        ctx,
        SourceEnv::from_env(mode, timeout),
        claude_bound,
        now,
    ));
    let mut keys = Vec::with_capacity(n);
    let login = |name| snap.measured_account(name).map(|a| a.usage_key());
    match live {
        Live::Profile(name) => keys.push(Key::Live(name.clone(), login(name))),
        Live::Unowned => keys.push(Key::Unowned),
        Live::Platform | Live::Excluded | Live::Done => {}
    }
    keys.extend(
        candidates
            .iter()
            .map(|name| Key::Candidate(name.clone(), login(name))),
    );
    keys.extend(unbound.iter().cloned().map(Key::UnboundCandidate));
    let make = |k: &Key| -> Job<Probe> {
        let (reader, whys, k) = (Arc::clone(&reader), ctx.probe_whys.clone(), k.clone());
        Box::new(move || {
            let mut probe = match &k {
                Key::Live(name, _) => reader.profile(name, true),
                Key::Unowned => reader.home(),
                Key::Candidate(name, _) | Key::UnboundCandidate(name) => {
                    reader.profile(name, false)
                }
            };
            for window in &mut probe.report.week_models {
                window.observed_at.get_or_insert(now);
            }
            if let Key::Live(n, _) | Key::Candidate(n, _) | Key::UnboundCandidate(n) = &k {
                whys.note(n, &probe); // Issue #3778: why it failed, for the rotate log.
            }
            probe
        })
    };
    let mut read = match &ctx.in_flight {
        Some(fl) => {
            let mut fl = fl.lock().unwrap_or_else(PoisonError::into_inner);
            // Join outstanding refresh reads without trusting their results.
            join_pending(&fl, &mut keys);
            fl.set_bound(bound);
            let wait = ctx.cycle_deadline(start).map_or(Wait::Full, Wait::Until);
            gather(&mut fl, &keys, make, wait)
        }
        None => {
            let mut fl = InFlight::new(super::inflight::max_age(timeout));
            fl.set_bound(bound);
            gather(&mut fl, &keys, make, Wait::Full)
        }
    };
    let (live, live_label) = if live.probed() {
        let (_, probe, label) = read.remove(0);
        (probe, label)
    } else {
        (live.unprobed(), None)
    };
    let mut labels = Vec::new();
    let others = candidates
        .iter()
        .cloned()
        .zip(read)
        .map(|(name, (key, p, label))| {
            if !matches!(key, Key::Candidate(_, _)) {
                return (name, Probed::failed());
            }
            if let Some(l) = label.filter(|_| p.reading == Reading::Failed) {
                labels.push((name.clone(), l));
            }
            (name, p)
        })
        .collect();
    (live, live_label, others, labels)
}

/// The live probe and label, all candidate probes, and the unread candidate labels.
pub type Gathered = (
    Probed,
    Option<ProbeLabel>,
    Vec<(ProfileName, Probed)>,
    Vec<(ProfileName, ProbeLabel)>,
);

/// The row reader of one cycle, with `env` and at most `claude_bound` `claude`
/// reads at once, for [`measure_ordered`] and `fresh`; [`Ctx`] makes it read-only.
pub(super) fn reader(ctx: &Ctx, env: SourceEnv, claude_bound: usize, now: i64) -> RowReader {
    RowReader {
        store: ctx.store.clone(),
        env: ctx.read_env(env),
        binary: LazyBinary::claude(),
        gate: ClaudeGate::new(claude_bound),
        home: Some(ctx.home.clone()),
        no_refresh: ctx.no_refresh_dirs(),
        overflow: crate::commands::profile::overflow::overflow_names(ctx.store.root()),
        excluded: usage_cmd::exclude_list(ctx.store.root(), |_| {}).ok(), // `None`: every one.
        once: (ctx.read_once.lock().unwrap_or_else(PoisonError::into_inner)).clone(),
        now,
        clock: ctx.now,
        keep_raw: false,
        record_usage: !ctx.read_only,
        live_unstored: true,
        model_weeks: Some(ctx.model_weeks()),
    }
}
