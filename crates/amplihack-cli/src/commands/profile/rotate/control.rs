//! `rotate status` and `rotate stop`: read the pid file and the ledger, and
//! signal only a verified rotator. Also the ledger side of `profile
//! overflow list` and `clear` (issue #1606).

use super::daemon::{DaemonState, current_state, daemon_err, exe_name, proc_root, running_on_host};
use super::identify::{self, LiveId};
use super::ledger::{Phase, RotateLedger, RotateState, active_blocks};
use super::log::msg;
use super::{exhausted, history, hook_heal};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{State, now};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::overflow_names;
use crate::commands::profile::pointer;
use crate::commands::profile::root_cmd::{pinned_line, root_line};
use crate::commands::profile::root_config::{ROTATE_ROOT_FILE, RootSource, config_dir, read_saved};
use crate::commands::profile::store::ProfileStore;
use crate::commands::profile::usage_cmd::sanitize_display;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The ledger-derived `status` fields, split out for the line budget.
#[path = "status_fields.rs"]
mod status_fields;
#[cfg(test)]
pub(super) use status_fields::{Fallback, credit_fallback_line, credit_fallback_with};
use status_fields::{api_key_line, last_cycle_line, overflow_line};
pub(crate) use status_fields::{blocked_logins_line, credit_fallback, model_limit_lines};

const STOP_WAIT: Duration = Duration::from_secs(10);
/// How long `profile overflow clear` waits for the rotate state lock, and
/// how long a step's spend block (issue #2890) waits before giving it up.
pub(super) const CLEAR_LOCK_WAIT: Duration = Duration::from_secs(10);

/// The store whose rotator `status` and `stop` act on, and whether it was
/// found through `~/.amplihack/rotate-root`. The record is followed only when
/// the rotator under the resolved root is not running and the one under the
/// recorded root is. An unreadable or stale record is ignored: it can only
/// choose which pid file is read, and `stop` verifies the process before it
/// signals anything. Also returns the state found for the chosen root, so
/// callers do not probe the pid file and `/proc` a second time.
pub fn locate(store: &ProfileStore, home: Option<&Path>) -> (ProfileStore, bool, DaemonState) {
    match followed(store.root(), home) {
        Ok((root, recorded)) => (ProfileStore::new(root), true, recorded),
        Err(state) => (store.clone(), false, state),
    }
}

/// The rule [`locate`] applies, on a bare root: `Ok` with the recorded root
/// and its state when that root's rotator is the running one, else `Err`
/// with the state under `root`.
fn followed(root: &Path, home: Option<&Path>) -> Result<(PathBuf, DaemonState), DaemonState> {
    let state = current_state(&RotateState::new(root));
    if !matches!(state, DaemonState::Running(_))
        && let Some(home) = home
        && let Ok(Some(recorded)) = read_saved(&config_dir(home).join(ROTATE_ROOT_FILE))
    {
        let recorded_state = current_state(&RotateState::new(&recorded));
        if matches!(recorded_state, DaemonState::Running(_)) {
            return Ok((recorded, recorded_state));
        }
    }
    Err(state)
}

/// Issue #3663: the profile root whose rotate ledger a step writes its limit
/// block to and reads blocks from. It is `root`, the root the step resolved,
/// unless [`locate`]'s rule finds the rotator running under the root
/// recorded in `~/.amplihack/rotate-root` and not under `root`. Steps then
/// read and write the ledger the running rotator reads, as `status` and
/// `stop` act on that rotator. A stale or unreadable record keeps `root`.
pub fn ledger_root(root: &Path) -> PathBuf {
    let home = crate::commands::profile::usage_cmd::home_dir();
    ledger_root_in(root, home.as_deref())
}

/// [`ledger_root`] with `home` given, for tests.
pub(super) fn ledger_root_in(root: &Path, home: Option<&Path>) -> PathBuf {
    followed(root, home).map_or_else(|_| root.to_path_buf(), |(recorded, _)| recorded)
}

/// `status`: `key: value` lines after the root; changes nothing.
pub fn status(store: &ProfileStore, home: Option<&Path>, source: RootSource) {
    let (store, pinned, state) = locate(store, home);
    if pinned {
        println!("{}", pinned_line(store.root()));
    } else {
        println!("{}", root_line(store.root(), source));
    }
    let rs = RotateState::new(store.root());
    let fallback =
        status_fields::credit_fallback_with(store.root(), state, &|k| std::env::var_os(k));
    let (word, pid) = match state {
        DaemonState::Running(pid) => ("running", pid.to_string()),
        DaemonState::Stopped => ("stopped", "-".into()),
        DaemonState::Stale => ("stale", "-".into()),
        DaemonState::Unverifiable => ("unverifiable", "-".into()),
    };
    let ledger = rs.load_ledger();
    // One read, so the `overflow:`, `on credits:` and `default:` lines agree.
    let names = overflow_names(store.root());
    // One clock too: both fields expire the same blocks, so reading it
    // twice would let one list a block the other had just dropped.
    let at = now();
    let overflow = overflow_line(&names, ledger.as_ref().map(Option::as_ref), at);
    // Issue #2890: blocks on logins the `overflow:` field does not list,
    // from the same ledger read.
    let blocked_logins = blocked_logins_line(&names, ledger.as_ref().map(Option::as_ref), at);
    let last_tag = ledger
        .as_ref()
        .ok()
        .and_then(Option::as_ref)
        .and_then(|l| l.last_cycle.as_ref())
        .and_then(|c| c.overflow.clone());
    let pin = super::pin::read(&rs);
    let on_overflow = on_overflow_line(&store, &rs, home, &names, last_tag.as_deref(), &pin, at);
    let api_key = api_key_line(&store, home, ledger.as_ref().ok().and_then(Option::as_ref));
    let live = match &ledger {
        Ok(l) => super::status_live(&store, &rs, home, l.as_ref().and_then(|l| l.live.clone())),
        Err(e) => super::handfix_msg::status_live_unreadable(super::ledger::refused_field(e)),
    };
    let ledger = ledger.ok().flatten();
    let last = last_cycle_line(ledger.as_ref());
    let auto = super::autostart_line(store.root());
    // Issue #1803: read only under a private root; never echoes the marker.
    let owner = super::owner::describe(store.root(), &proc_root(), exe_name().as_deref());
    let binary = super::follow::status_line(state, &rs, home, &proc_root()); // Issue #2339.
    println!(
        "rotate: {word}\n{auto}\n{owner}\npid: {pid}\n{binary}\nlive: {live}\nlast cycle: {last}"
    );
    super::observe::affinity::print_status(store.root());
    // Issue #1797: from the usage history only; no probe and no `claude`.
    let (capacity, warnings) = history::capacity(store.root(), now());
    for w in warnings {
        eprintln!("{w}");
    }
    println!("{capacity}");
    println!(
        "overflow: {overflow}\napi key: {api_key}\nblocked logins: {blocked_logins}\non overflow: {on_overflow}"
    );
    let live_name = ledger.as_ref().and_then(|l| l.live.as_deref()); // Issue #3867.
    let fallback = status_fields::credit_fallback_line(&fallback, live_name);
    let shared = status_fields::shared_live_line(store.root(), state); // Issue #3157.
    println!("credit fallback: {fallback}\nshared live dir: {shared}");
    // Issue #3768: the standing records of a limit on one model.
    for line in model_limit_lines(ledger.as_ref(), at) {
        println!("{line}");
    }
    if let Some(line) = super::platform_live_line(store.root()) {
        println!("{line}");
    }
    // Issue #1818: profiles whose stored reading has no session window. Not
    // labelled "no session limit": the stored reading cannot tell a plan
    // with none from a session window that was not recorded.
    let names_now = store.list().unwrap_or_default();
    if let Some(line) =
        crate::commands::profile::auto_switch::no_session_window_line(store.root(), &names_now)
    {
        println!("{line}");
    }
    // `.default` bypasses the rotator: say so when it names an overflow profile.
    if let Ok(Some(d)) = pointer::read(store.root())
        && names.contains(&d)
    {
        println!("default: {d} (overflow; launches use it directly)");
    }
    // Issue #3733: the record that the rotator wrote the pointer, which then ends by itself.
    if let Some(line) = super::credit_pointer::status_line(store.root()) {
        println!("{line}");
    }
    // Issue #3988: the link the rotator made in the credit fallback's folder.
    if let Some(line) = super::swap_check::credit_link_words::status_line(&rs) {
        println!("{line}");
    }
    // Issue #1691: a hold leaves the switch as the last cycle, so say it.
    // Issue #3981: annotated while a standing block, or a stored reading
    // with no room, means the pin is not followed. The login identified in
    // `~/.claude`, as the cycle gate uses, else the ledger's record.
    let id = home.and_then(|h| identify::live(&store, &rs, h).ok());
    let ledger_live = ledger.as_ref().and_then(|l| l.live.as_deref());
    let pin_live = super::pin::status_live(id.as_ref().map(|(i, _)| i), ledger_live);
    let blocks = super::pin::blocks(&rs, &pin, pin_live.as_ref(), at);
    if let Some(line) = super::pin::status_line(&pin, pin_live.as_ref(), &blocks, at) {
        println!("{line}");
    }
    for line in ledger.as_ref().map(status_alerts).unwrap_or_default() {
        println!("{line}");
    }
    if let Some(line) = exhausted::status_line(store.root(), now()) {
        println!("{}", sanitize_display(&line, false));
    }
    match rs.load_journal() {
        Ok(Some(j)) if j.phase == Phase::Inconsistent => println!("journal: inconsistent"),
        Ok(Some(j)) => println!("journal: pending (phase {})", j.phase.as_str()),
        Ok(None) => {}
        Err(_) => println!("journal: damaged"),
    }
    // Issue #3750: each profile's sign-in end time, in UTC or `unknown`, as
    // the cache holds it. Status starts nothing: `profile usage` and the
    // rotator's cycles read the times.
    let claude = crate::commands::profile::sign_in_end::Claude::CacheOnly;
    for line in super::sign_in_end::status_lines(&store, home, live_name, claude) {
        println!("{line}");
    }
    let hooks = hook_heal::status_line(&rs, now());
    println!("{hooks}\nlog: {}", rs.log.display());
}

/// The ledger's hand-change guidance as `note:` or `alert:` lines, then a
/// `warning:` line for each profile in `lost_login` (#1693, #1886). Shows
/// what the last cycle decided; compares no accounts.
pub fn status_alerts(l: &RotateLedger) -> Vec<String> {
    let line = |kind: &str, text: &str| format!("{kind}: {}", sanitize_display(text, false));
    let alerts = l
        .guidance
        .iter()
        .flatten()
        .map(|g| match g.strip_prefix("note: ") {
            Some(note) => line("note", note),
            None => line("alert", g.strip_prefix("ALERT: ").unwrap_or(g)),
        });
    let lost = l
        .lost_login
        .iter()
        .filter_map(|n| ProfileName::parse(n).ok());
    let warnings = lost.map(|n| line("warning", msg::lost_login(&n).trim_start_matches("ALERT: ")));
    alerts.chain(warnings).collect()
}

/// `stop`: SIGTERM to a verified rotator only, then up to 10 seconds for it
/// to exit. A stale pid file is removed and never signalled. Leaves
/// `~/.amplihack/rotate-root` in place; the next `start` replaces it.
pub fn stop(store: &ProfileStore, home: Option<&Path>) -> Result<(), ProfileError> {
    let (store, _, state) = locate(store, home);
    let rs = RotateState::new(store.root());
    match state {
        DaemonState::Stopped => println!("rotate: not running"),
        DaemonState::Stale => {
            std::fs::remove_file(&rs.pid)?;
            println!("rotate: removed a stale pid file");
        }
        DaemonState::Unverifiable => {
            return Err(daemon_err(
                "cannot verify the rotator process on this host; nothing was signalled",
            ));
        }
        DaemonState::Running(pid) => {
            terminate(&rs, pid)?;
            let start = Instant::now();
            while matches!(current_state(&rs), DaemonState::Running(p) if p == pid) {
                if start.elapsed() >= STOP_WAIT {
                    return Err(daemon_err(format!(
                        "the rotator (pid {pid}) did not exit within 10 seconds"
                    )));
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            match std::fs::remove_file(&rs.pid) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
            println!("rotate: stopped (pid {pid})");
        }
    }
    Ok(())
}

/// SIGTERM to `pid`, verified on the real `/proc` (#2042) after a pidfd pins it on Linux.
fn terminate(rs: &RotateState, pid: u32) -> Result<(), ProfileError> {
    let verified = || exe_name().is_some_and(|n| running_on_host(&rs.pid, pid, &n));
    let gone = || {
        daemon_err(format!(
            "the rotator (pid {pid}) changed before it was signalled"
        ))
    };
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        // SAFETY: pidfd_open takes a pid and flags and touches no memory.
        let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0) };
        if fd >= 0 {
            // SAFETY: `fd` is a new descriptor owned by nothing else.
            let fd = unsafe { OwnedFd::from_raw_fd(fd as i32) };
            if !verified() {
                return Err(gone());
            }
            // SAFETY: a valid pidfd, a signal number, no siginfo and no flags.
            let rc = unsafe {
                libc::syscall(
                    libc::SYS_pidfd_send_signal,
                    fd.as_raw_fd(),
                    libc::SIGTERM,
                    std::ptr::null::<libc::siginfo_t>(),
                    0,
                )
            };
            return if rc == 0 {
                Ok(())
            } else {
                Err(std::io::Error::last_os_error().into())
            };
        }
    }
    if !verified() {
        return Err(gone());
    }
    let pid = libc::pid_t::try_from(pid).map_err(|_| gone())?;
    // SAFETY: kill has no memory-safety preconditions; the pid was verified
    // as this user's rotator just above.
    if unsafe { libc::kill(pid, libc::SIGTERM) } == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error().into())
    }
}

/// The `on overflow:` value: `yes (<name>, held by switch)` when the pin
/// names the live overflow profile and the pin gate holds at `now` (not
/// while a standing block makes the cycle ignore it, issue #3981); `yes (<name>)` when the login identified in
/// `~/.claude` is an overflow profile and the rotator's last cycle recorded
/// `overflow=in` or `on` (it found no plan capacity), `no (<name> is
/// overflow; plan capacity remains)` when it is an overflow profile without
/// that tag, `no` for a plan profile, `-` when the live profile cannot be
/// identified. Runs no probe.
pub(super) fn on_overflow_line(
    store: &ProfileStore,
    rs: &RotateState,
    home: Option<&Path>,
    overflow: &[ProfileName],
    last_tag: Option<&str>,
    pin: &super::pin::PinState,
    now: i64,
) -> String {
    let live = home.and_then(|h| identify::live(store, rs, h).ok());
    // An API-key login is always billed per token, whatever the last cycle.
    if let Some((LiveId::Known(n), _)) = &live
        && rs.load_ledger().ok().flatten().is_some_and(|l| {
            l.live_kind.as_deref() == Some(super::ledger::LIVE_KIND_PLATFORM)
                && l.live.as_deref() == Some(n.as_str())
        })
    {
        return format!("yes ({n})");
    }
    match live {
        Some((LiveId::Known(n), _)) if overflow.contains(&n) => {
            // A pin holds every cycle before the overflow policy runs, so a
            // `profile switch` onto an overflow profile spends credits until
            // `profile switch --none`, plan capacity or not, unless it is blocked.
            let blocks = super::pin::blocks(rs, pin, Some(&n), now);
            let gate = super::pin::gate(pin, Some(&n), &blocks, now);
            if *pin == super::pin::PinState::Pinned(n.clone())
                && matches!(gate, super::pin::Gate::Held(_))
            {
                format!("yes ({n}, held by switch)")
            } else if matches!(last_tag, Some("in" | "on")) {
                format!("yes ({n})")
            } else {
                format!("no ({n} is overflow; plan capacity remains)")
            }
        }
        Some((LiveId::Known(_), _)) => "no".into(),
        _ => "-".into(),
    }
}

/// The active spend blocks under `root`, by profile name, with their end
/// time. Empty when there is no ledger. Takes no lock.
pub fn overflow_blocks(root: &Path, now: i64) -> Result<BTreeMap<String, i64>, ProfileError> {
    let l = RotateState::new(root).load_ledger()?;
    Ok(l.map(|l| {
        active_blocks(&l, now)
            .into_iter()
            .map(|(n, b)| (n, b.until))
            .collect()
    })
    .unwrap_or_default())
}

/// Removes the spend block for `name` under the rotate state lock, waiting
/// up to [`CLEAR_LOCK_WAIT`]. `Ok(false)` when there was none. Never creates
/// the ledger, and never writes it without the lock.
pub fn clear_overflow_block(root: &Path, name: &ProfileName) -> Result<bool, ProfileError> {
    let rs = RotateState::new(root);
    if !crate::commands::profile::auto_switch::kit::exists(&rs.ledger) {
        return Ok(false);
    }
    let state = State::new(root)?;
    let Some(_lock) = state.try_lock(CLEAR_LOCK_WAIT)? else {
        return Err(daemon_err("rotator busy, retry"));
    };
    let Some(mut l) = rs.load_ledger()? else {
        return Ok(false);
    };
    if l.overflow_blocked.remove(name.as_str()).is_none() {
        return Ok(false);
    }
    rs.save_ledger(&l)?;
    Ok(true)
}
