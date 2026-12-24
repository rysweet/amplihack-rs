//! The state of a rotate cycle and of a watch process's retained readings.

use super::super::cred_identity::{DEFAULT_READ, ReadFn};
use super::super::fresh::{RereadFn, live};
use super::super::identify::Skip;
use super::super::key_check::{self, KeyCheckFn};
use super::super::ledger::RotateState;
use super::super::log::Sink;
use super::super::measure::probe_reading::credit_why::ProbeWhys;
use super::super::revalidate;
use super::super::settings::Settings;
use super::MeasureFn;
use crate::commands::profile::auto_switch::kit::{
    Liveness, LoginExchange, host_exchange, scan_system,
};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::probe_limits::ProbeMode;
use crate::commands::profile::store::ProfileStore;
use crate::commands::profile::usage_cmd::{ModelWeeks, no_refresh_dirs};
use crate::commands::profile::usage_source::SourceEnv;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Cycle state and the watch process's retained readings.
pub struct Ctx {
    pub store: ProfileStore,
    pub rs: RotateState,
    pub home: PathBuf,
    pub settings: Settings,
    pub stop: Option<Arc<AtomicBool>>,
    pub(in crate::commands::profile::rotate) last_skips: Option<Vec<(ProfileName, Skip)>>,
    pub(in crate::commands::profile::rotate) last_proto: Option<&'static str>,
    pub(super) last_gate: Option<String>,
    pub(in crate::commands::profile::rotate) failed_live: u32,
    /// The view of running sessions (a `SessionView`): the host's process
    /// table by default. A test sets a function that returns a table it
    /// wrote in memory.
    pub(in crate::commands::profile::rotate) scan: fn(&Path) -> Liveness,
    /// The atomic exchange of two logins: the host's by default, which
    /// only Linux has. A test sets a fake it holds (issue #2935).
    pub(in crate::commands::profile::rotate) exchange: Arc<dyn LoginExchange>,
    /// Tests inject measurement while the lock is released.
    pub(in crate::commands::profile::rotate) measure: Option<MeasureFn>,
    /// Freshness re-read by the configured method; None reads nothing.
    pub(in crate::commands::profile::rotate) reread: Option<RereadFn>,
    /// Issue #2211: re-read of the live login in `~/.claude`, never its
    /// profile directory; None reads nothing.
    pub(in crate::commands::profile::rotate) reread_live: Option<RereadFn>,
    /// Issue #4026: the read of a swap target for the host's models; None
    /// reads nothing.
    pub(in crate::commands::profile::rotate) model_read: Option<super::super::fresh::ModelReadFn>,
    /// Replaces a held cycle's spend-limit probe when set; only tests do.
    pub(in crate::commands::profile::rotate) probe_held: Option<super::super::held::HeldProbeFn>,
    /// Waits before step 6 reads the state again; tests act in it instead.
    pub(in crate::commands::profile::rotate) pause: fn(&Ctx),
    /// Login check before a move onto the API-key profile.
    pub(in crate::commands::profile::rotate) key_check: KeyCheckFn,
    /// The `$HOME` key setting `note_home_key` last logged.
    pub(in crate::commands::profile::rotate) home_key: Option<&'static str>,
    /// Usage reads carried across watch cycles.
    pub(in crate::commands::profile::rotate) in_flight:
        Option<std::sync::Mutex<super::super::measure::Reads>>,
    /// Issue #2378: the one refresh of an expired login before its identity
    /// is read (`live_refresh::refresh_direct`); tests set a stand-in.
    pub(in crate::commands::profile::rotate) refresh:
        super::super::prelude::live_refresh::RefreshFn,
    /// Issue #3988, point 4: the renewal ahead of a linked host login
    /// (`credit_link_renew::renew_direct`); tests set a stand-in.
    pub(in crate::commands::profile::rotate) renew_ahead:
        super::super::swap_check::credit_link_renew::RenewAheadFn,
    /// Bounded login identity reader, injected by tests.
    pub(in crate::commands::profile::rotate) identity: ReadFn,
    pub(in crate::commands::profile::rotate) identity_budget: super::super::login_identity::Budget,
    /// Missing-token transitions retained across watch cycles.
    pub(in crate::commands::profile::rotate) token_reports: super::super::token_reports::Reports,
    /// Structured reports observed by behaviour tests of real cycles.
    #[cfg(test)]
    pub(in crate::commands::profile::rotate) budget_declines:
        Vec<super::super::alert::BudgetDecline>,
    /// Issue #1906: each decided cycle's final no-move reason, for behaviour
    /// tests.
    #[cfg(test)]
    pub(in crate::commands::profile::rotate) whys:
        Vec<Option<super::super::decide::target::NoMove>>,
    /// Issue #3965: what the credit fallback's own rules gave on each
    /// decided cycle's last decision (`Seen::credit_fallback`, before the
    /// cycle settles it), for behaviour tests. `decided` is `None` when no
    /// fallback is named.
    #[cfg(test)]
    pub(in crate::commands::profile::rotate) fallbacks:
        Vec<super::super::settings::credit_fallback_hook::Outcome>,
    /// Issue #3663: each swap's recorded hold end, for behaviour tests.
    #[cfg(test)]
    pub(in crate::commands::profile::rotate) hold_ends: Vec<super::super::damp::hold_end::HoldEnd>,
    /// Issue #1962: `--dry-run`. Every read is direct, with no refresh, so a
    /// token is never refreshed and `claude` never starts.
    pub(in crate::commands::profile::rotate) read_only: bool,
    /// The seed note this process last logged; a repeat is not logged.
    pub(in crate::commands::profile::rotate) last_seed_note: Option<String>,
    /// Issue #2885: the unreadable-Keychain lines the last cycle's capacity
    /// write gave ([`Ctx::note_keychain`]).
    pub(in crate::commands::profile::rotate) keychain_notes: Vec<String>,
    /// Issue #2820: the `unreadable process` lines the last cycle's first
    /// snapshot gave ([`Ctx::note_unreadable`]). Lines as logged, already
    /// masked; never the raw arguments.
    pub(in crate::commands::profile::rotate) unreadable_notes: Vec<String>,
    /// Issue #3495: the lines naming the process that holds each profile
    /// skipped as `link not possible` ([`Ctx::note_counted`]).
    pub(in crate::commands::profile::rotate) counted_notes: Vec<String>,
    /// Issue #2211: the live login's recent readings, kept across cycles.
    pub(in crate::commands::profile::rotate) live_series: live::Series,
    /// Issue #2211: this cycle's projected or substituted live figures.
    pub(in crate::commands::profile::rotate) live_outlook: Option<live::Outlook>,
    /// Issue #3774: the ledger's `switch_reread` marker this cycle's live
    /// step read the live login again for; the cycle's record clears it.
    pub(in crate::commands::profile::rotate) switch_read: Option<i64>,
    /// Issue #2909: the next cycle follows a limit record or a recorded
    /// reset, so it reads the live login and takes the other logins' figures
    /// from `stored` where it can (`event_read`). Only the watch loop sets it.
    pub(in crate::commands::profile::rotate) event: bool,
    /// Issue #3728: a watch cycle, which reads the live login and the
    /// candidates in order only until one is confirmed (`walk_read`). Set
    /// by `run_cycle` for each run; the one-shot `rotate` reads every login.
    pub(in crate::commands::profile::rotate) watch: bool,
    /// Issue #3914: a watch cycle a test steps waits for every read, with
    /// no cycle deadline ([`Self::cycle_deadline`]). Only the watch loop
    /// sets it, once, for a rotator a test armed to step.
    pub(in crate::commands::profile::rotate) wait_all: bool,
    /// Issue #2909: the last reading this process took of each login.
    pub(in crate::commands::profile::rotate) stored: super::event_read::Stored,
    /// The clock of the decision; tests set a synthetic one.
    pub(in crate::commands::profile::rotate) now: fn() -> i64,
    /// Issue #3627: the accepted-call check before a move to a credit login;
    /// None makes no call.
    pub(in crate::commands::profile::rotate) call_check:
        Option<super::super::spend_blocks::call_check::CallCheckFn>,
    /// Issue #3768: the model check on a credit login with a standing
    /// credit record of a limit on one model; None makes no call.
    pub(in crate::commands::profile::rotate) model_check:
        Option<super::super::spend_blocks::model_check::ModelCheckFn>,
    /// Issue #3818: the call naming the host's model before a move onto a
    /// login whose reading has no week for it; None makes no call.
    pub(in crate::commands::profile::rotate) entry_check:
        Option<super::super::spend_blocks::model_entry::EntryCheckFn>,
    /// Issue #3750: the `claude` that reads sign-in end times; only the
    /// cache by default, the host's with [`Ctx::with_rereads`].
    pub(in crate::commands::profile::rotate) sign_in_claude:
        crate::commands::profile::sign_in_end::Claude,
    /// Issue #3778: why each login's last probe failed, noted by the reads
    /// and written to the rotate log for a credit login.
    pub(in crate::commands::profile::rotate) probe_whys: ProbeWhys,
    /// Issue #4045: the login whose read is one request while the walk makes
    /// its first reads (`walk_recheck::once`).
    pub(in crate::commands::profile::rotate) read_once: std::sync::Mutex<Option<ProfileName>>,
    /// Issue #3916: why each config folder last got no approved account
    /// move, so a lasting cause is one line and not one every cycle.
    pub(in crate::commands::profile::rotate) approval_skips:
        super::super::swap::account_moves::SkipLog,
    /// Issue #3997: this cycle's limit events, read from the hand-offs by the
    /// prelude (`step_handoff::apply_pending`) and counted for this cycle
    /// only (`Extra::limited`). Empty on a cycle that read none.
    pub(in crate::commands::profile::rotate) limited: super::super::step_block::handoff::Events,
    /// Issue #3157: the shared live record a ledger write left to write
    /// once the rotate lock is released (`shared_live::stage`).
    pub(in crate::commands::profile::rotate) shared_pending:
        super::super::prelude::shared_live::Pending,
}

impl Ctx {
    /// Issue #1906: keeps a decided cycle's final no-move reason, and
    /// (issue #3965) what the credit fallback's rules gave, for behaviour
    /// tests; does nothing outside them.
    pub(in crate::commands::profile::rotate) fn note_decided(
        &mut self,
        _why: Option<&super::super::decide::target::NoMove>,
        _fallback: &super::super::settings::credit_fallback_hook::Outcome,
    ) {
        #[cfg(test)]
        {
            self.whys.push(_why.cloned());
            self.fallbacks.push(_fallback.clone());
        }
    }

    pub fn new(store: ProfileStore, home: PathBuf, settings: Settings) -> Self {
        let rs = RotateState::new(store.root());
        Self {
            store,
            rs,
            home,
            settings,
            stop: None,
            last_skips: None,
            last_proto: None,
            last_gate: None,
            failed_live: 0,
            scan: scan_system,
            exchange: host_exchange(),
            measure: None,
            reread: None,
            reread_live: None,
            model_read: None,
            probe_held: None,
            pause: |_| std::thread::sleep(revalidate::REREAD_PAUSE),
            key_check: key_check::reachable,
            home_key: None,
            in_flight: None,
            refresh: super::super::prelude::live_refresh::DEFAULT_REFRESH,
            renew_ahead: super::super::swap_check::credit_link_renew::DEFAULT_RENEW_AHEAD,
            identity: DEFAULT_READ,
            identity_budget: super::super::login_identity::Budget::new(),
            token_reports: super::super::token_reports::Reports::default(),
            #[cfg(test)]
            budget_declines: Vec::new(),
            #[cfg(test)]
            whys: Vec::new(),
            #[cfg(test)]
            fallbacks: Vec::new(),
            #[cfg(test)]
            hold_ends: Vec::new(),
            read_only: false,
            last_seed_note: None,
            keychain_notes: Vec::new(),
            unreadable_notes: Vec::new(),
            counted_notes: Vec::new(),
            live_series: live::Series::default(),
            live_outlook: None,
            switch_read: None,
            event: false,
            watch: false,
            wait_all: false,
            stored: super::event_read::Stored::default(),
            now: crate::commands::profile::auto_switch::kit::now,
            call_check: None,
            model_check: None,
            entry_check: None,
            sign_in_claude: crate::commands::profile::sign_in_end::Claude::CacheOnly,
            probe_whys: ProbeWhys::default(),
            read_once: Default::default(),
            approval_skips: Default::default(),
            shared_pending: Default::default(),
            limited: Default::default(),
        }
    }

    /// Installs the configured re-read hooks for the profile copies (issue
    /// #1870) and for the live login (issue #2211), the accepted-call check
    /// (issue #3627), and the model entry call (issue #3818).
    pub(in crate::commands::profile::rotate) fn with_rereads(mut self) -> Self {
        self.reread = Some(super::super::fresh::reread_as_configured);
        self.reread_live = Some(super::super::fresh::reread_live_as_configured);
        self.model_read = Some(super::super::fresh::model_weeks_as_configured);
        self.call_check = Some(super::super::spend_blocks::call_check::check);
        self.model_check = Some(super::super::spend_blocks::model_check::check);
        self.entry_check = Some(super::super::spend_blocks::model_entry::check);
        self.sign_in_claude = crate::commands::profile::sign_in_end::Claude::Host;
        self
    }

    /// When a watch cycle that began at `start` stops waiting for its reads
    /// (`measure::cycle_deadline`); `None` for a stepped cycle, which waits
    /// for every read (issue #3914).
    pub(in crate::commands::profile::rotate) fn cycle_deadline(
        &self,
        start: std::time::Instant,
    ) -> Option<std::time::Instant> {
        let interval = std::time::Duration::from_secs(self.settings.interval);
        (!self.wait_all).then(|| super::super::measure::cycle_deadline(start, interval))
    }

    /// What the live reading needs to complete its model weeks from the
    /// `/usage` text. Issue #4026: the text may take half of a cycle's wait,
    /// so a run that hangs does not leave the cycle without its live reading.
    /// Issue #4035: `week_at` says when a stored week is read again.
    pub(in crate::commands::profile::rotate) fn model_weeks(&self) -> ModelWeeks {
        let half = (self.settings.interval.saturating_sub(2) / 2).max(1);
        ModelWeeks {
            models: self.settings.models,
            limit: std::time::Duration::from_secs(half),
            week_at: f64::from(self.settings.week_at),
        }
    }

    /// The probe mode a read-only run forces, whatever the environment says.
    pub(in crate::commands::profile::rotate) fn read_only_mode(&self) -> Option<ProbeMode> {
        self.read_only.then_some(ProbeMode::Direct)
    }

    /// `env`, direct only in a read-only run, so `claude` never starts.
    pub(in crate::commands::profile::rotate) fn read_env(&self, mut env: SourceEnv) -> SourceEnv {
        if let Some(mode) = self.read_only_mode() {
            env.mode = mode;
        }
        env
    }

    /// The directories a read may not refresh. `None` refreshes none, as a
    /// read-only run must.
    pub(in crate::commands::profile::rotate) fn no_refresh_dirs(&self) -> Option<Vec<String>> {
        if self.read_only {
            return None;
        }
        no_refresh_dirs(&self.store)
    }

    /// Issue #2885: logs the lines a cycle's capacity write handed back
    /// (`overflow_record::refresh_capacity`), one for each overflow profile
    /// it left out because its macOS Keychain could not be read, so the log
    /// does not leave such a profile looking like one with no login. A line
    /// the previous cycle gave is not logged again: a Keychain that stays
    /// locked is logged once, and one locked again after a cycle in which it
    /// answered is logged again.
    pub(in crate::commands::profile::rotate) fn note_keychain(
        &mut self,
        out: &mut Sink,
        t: i64,
        notes: Vec<String>,
    ) {
        emit_new(out, t, &mut self.keychain_notes, notes);
    }

    /// Issue #2820: logs the `unreadable process` lines of a cycle's first
    /// snapshot (`msg::unreadable_lines`). A line the previous cycle gave is
    /// not logged again, so a long-lived process is named once; one that
    /// went away and came back is named again, as is every one after a
    /// restart of the rotator.
    pub(in crate::commands::profile::rotate) fn note_unreadable(
        &mut self,
        out: &mut Sink,
        t: i64,
        lines: Vec<String>,
    ) {
        emit_new(out, t, &mut self.unreadable_notes, lines);
    }

    /// Issue #3495: logs the lines naming the process that holds each
    /// profile skipped as `link not possible`. A line the previous cycle gave
    /// is not logged again, so a line appears when a profile is first held
    /// or is held by another process.
    pub(in crate::commands::profile::rotate) fn note_counted(
        &mut self,
        out: &mut Sink,
        t: i64,
        lines: Vec<String>,
    ) {
        emit_new(out, t, &mut self.counted_notes, lines);
    }

    /// Logs a swap's line at `t`. Issue #3663: under test, also keeps the
    /// swap's recorded hold end (`HoldEnd`) for the behaviour tests to read.
    pub(in crate::commands::profile::rotate) fn note_swap(
        &mut self,
        out: &mut Sink,
        t: i64,
        line: &str,
        _hold_ended: Option<super::super::damp::hold_end::HoldEnd>,
    ) {
        out.emit(t, line);
        #[cfg(test)]
        self.hold_ends.extend(_hold_ended);
    }

    pub(in crate::commands::profile::rotate) fn stopping(&self) -> bool {
        self.stop
            .as_ref()
            .is_some_and(|s| s.load(Ordering::Relaxed))
    }
}

/// Emits each of `lines` that is not in `prev`, then makes `lines` the new
/// `prev`: the log-once rule of the notes a cycle repeats.
fn emit_new(out: &mut Sink, t: i64, prev: &mut Vec<String>, lines: Vec<String>) {
    for line in lines.iter().filter(|l| !prev.contains(l)) {
        out.emit(t, line);
    }
    *prev = lines;
}
