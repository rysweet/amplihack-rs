//! Issue #3778, item 2: why a credit login's usage probe failed, in the
//! rotate log.
//!
//! A credit login whose probe failed stays an overflow target (#3627,
//! #3778), and the cycle line shows it only as `<name>:failed`. The reason
//! is known to the probe (for example `direct read: usage credits on`, the
//! usage endpoint's answer with no plan window) and goes to `rotate.err` in
//! every cycle with the rest of the probe warnings. So that an operator
//! reading the rotate log can see it, each read of the cycle notes its
//! outcome here ([`ProbeWhys::note`]), and after the cycle line the cycle
//! writes one line for each credit login whose reading failed
//! ([`ProbeWhys::emit`]). The freshness gate's re-reads, and its read of a
//! credit login before a move onto it, note their outcome too, and the
//! lines for what they found follow the gate's own lines
//! ([`ProbeWhys::emit_new`]):
//!
//! `probe: credit login <name> failed: <reason>`
//!
//! The line is written when the login first reads failed and again when the
//! reason changes, not in every cycle. A reading that succeeds ends the run,
//! so the next failure is written again. The reason is the fixed text of
//! `probe_reading::failure_why`, never the server's answer. Display only:
//! no decision reads it.

use super::super::super::decide::Reading;
use super::super::super::log::Sink;
use super::super::super::observe::{Measurement, Snap, live_name};
use super::failure_why;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::PLATFORM_TIER;
use crate::commands::profile::usage_cmd::Probe;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

/// The reason each login's last probe failed, shared with the reads of the
/// cycle, and the reason last written for each credit login.
#[derive(Debug, Clone, Default)]
pub struct ProbeWhys(Arc<Mutex<State>>);

#[derive(Debug, Default)]
struct State {
    last: BTreeMap<ProfileName, String>,
    logged: BTreeMap<ProfileName, String>,
}

/// The rotate-log line for a credit login whose probe failed for `why`.
pub fn line(name: &ProfileName, why: &str) -> String {
    format!("probe: credit login {name} failed: {why}")
}

impl ProbeWhys {
    /// Notes the outcome of a probe of `name`: why it read nothing, or that
    /// it read.
    pub fn note(&self, name: &ProfileName, p: &Probe) {
        self.set(name, failure_why(p));
    }

    /// Notes `why` as the reason the last probe of `name` failed; `None`
    /// when it read.
    pub fn set(&self, name: &ProfileName, why: Option<String>) {
        let mut s = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match why {
            Some(why) => s.last.insert(name.clone(), why),
            None => s.last.remove(name),
        };
    }

    /// The lines for the credit logins of `snap` whose reading in `m`
    /// failed with a reason not yet written. A credit login that read ends
    /// its run.
    pub fn lines(&self, snap: &Snap, m: &Measurement) -> Vec<String> {
        let Some((live, probes)) = &m.probed else {
            return Vec::new();
        };
        let credit = |n: &ProfileName| {
            (snap.overflow.iter()).any(|e| &e.name == n && e.tier != PLATFORM_TIER)
        };
        let live = live_name(&snap.live).map(|n| (n, live));
        let all = live.into_iter().chain(probes.iter().map(|(n, p)| (n, p)));
        let mut s = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let mut out = Vec::new();
        for (name, probe) in all.filter(|(n, _)| credit(n)) {
            if probe.reading != Reading::Failed {
                s.logged.remove(name);
                continue;
            }
            let Some(why) = s.last.get(name).cloned() else {
                continue;
            };
            if s.logged.get(name) != Some(&why) {
                out.push(line(name, &why));
                s.logged.insert(name.clone(), why);
            }
        }
        out
    }

    /// Emits [`Self::lines`] at `at`: after the freshness gate, the reasons
    /// its re-reads found that are not yet written.
    pub fn emit_new(&self, out: &mut Sink, at: i64, (snap, m): (&Snap, &Measurement)) {
        for l in self.lines(snap, m) {
            out.emit(at, &l);
        }
    }

    /// Emits the cycle line `cycle` at `at`, then [`Self::lines`].
    pub fn emit(&self, out: &mut Sink, at: i64, (snap, m): (&Snap, &Measurement), cycle: &str) {
        out.emit(at, cycle);
        self.emit_new(out, at, (snap, m));
    }
}
