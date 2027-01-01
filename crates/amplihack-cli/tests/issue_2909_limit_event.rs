//! Issues #2909 and #3997: a limit event makes the rotator rotate at once.
//! Every rotator runs with `--interval 3600` in a temporary HOME, so a swap
//! within the test's ceiling can only have come from the event, never from
//! an interval tick. The event is written by a stand-in that writes a
//! hand-off file as a step does; the step that writes it for real is
//! `rotate/step_block.rs`. No sleeps: `wait_until` only.

#![cfg(target_os = "linux")]

use crate::support::fake_proc::FakeProc;
use crate::support::profile_rotate::*;
use crate::support::wait::{output_within, wait_until};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

/// Kills the rotator named by the fixture's pid file if a test fails first.
struct Reaper(PathBuf, FakeProc);

impl Drop for Reaper {
    fn drop(&mut self) {
        if let Ok(s) = fs::read_to_string(&self.0)
            && let Ok(pid) = s.trim().parse::<i32>()
            && pid > 1
        {
            let cmdline = fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
            if String::from_utf8_lossy(&cmdline).contains("rotate") {
                // SAFETY: plain kill(2) of a process this test started.
                unsafe { libc::kill(pid, libc::SIGKILL) };
            }
        }
    }
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

/// Starts a rotator that waits up to an hour between ticks.
fn start_long(f: &Fixture) -> (Reaper, i32) {
    start_every(f, "3600")
}

/// Starts a rotator that waits up to `interval` seconds between ticks.
fn start_every(f: &Fixture, interval: &str) -> (Reaper, i32) {
    let reaper = Reaper(f.rotate_dir().join("rotate.pid"), FakeProc::new());
    f.with_proc(&reaper.1);
    let out = output_within(
        "`profile rotate start --interval <n>`",
        &mut f.cmd(&[
            "profile",
            "rotate",
            "start",
            "--interval",
            interval,
            "--hold",
            "0",
        ]),
    );
    assert_no_secrets(&out);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let pid: i32 = fs::read_to_string(&reaper.0)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    reaper.1.link_own(pid as u32);
    (reaper, pid)
}

/// The stand-in step, writing a limit event as `rotate/step_handoff.rs`
/// does: one private file of its own in the hand-off folder, written under
/// a dot name and renamed into place, with no lock. `kind` is the word the
/// step writes (`session`, `weekly`, `spend`, `credits`).
fn hand_on(f: &Fixture, login: &str, kind: &str, at: i64) {
    let dir = f.rotate_dir().join("handoff");
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    let body = serde_json::json!({
        "version": 1, "login": login, "at": at, "until": at, "kind": kind,
    });
    let name = format!("{login}.{at}.{}.json", std::process::id());
    let tmp = dir.join(format!(".{name}"));
    fs::write(&tmp, body.to_string()).unwrap();
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600)).unwrap();
    fs::rename(&tmp, dir.join(name)).unwrap();
}

/// The finished hand-offs still waiting in the folder.
fn waiting(f: &Fixture) -> usize {
    fs::read_dir(f.rotate_dir().join("handoff"))
        .map(|d| {
            d.filter_map(Result::ok)
                .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
                .count()
        })
        .unwrap_or(0)
}

fn cycles(f: &Fixture) -> usize {
    f.log().lines().filter(|l| l.contains(" cycle ")).count()
}

/// The byte offset of the first log line containing `needle`.
fn first(log: &str, needle: &str) -> Option<usize> {
    log.find(needle)
}

#[test]
fn a_limit_event_makes_the_rotator_swap_inside_its_interval() {
    let f = Fixture::new();
    f.usage("work", 10, 10);
    let (_r, pid) = start_long(&f);
    wait_until("the first cycle", || {
        f.log().lines().any(|l| l.contains(" cycle live=work"))
    });
    assert!(!f.log().contains(" swap "), "work has room: {}", f.log());
    // The login runs out and a step hands the limit on.
    f.usage("work", 100, 40);
    hand_on(&f, "work", "session", now());
    wait_until("a swap off work caused by the event", || {
        f.log()
            .lines()
            .any(|l| l.contains(" swap ") && l.contains("work->"))
    });
    let log = f.log();
    // Neither reading has a stated reset. The first login in walk order
    // has room, so the event moves to it even though the next has more.
    assert!(log.contains(" swap work->extra live "), "{log}");
    // With `--interval 3600` the only way to a second cycle inside the
    // test's ceiling is a wake, and the wake the log names is the event.
    let woke = first(&log, "wake: ledger changed").expect("the event woke the rotator");
    assert!(
        Some(woke) < first(&log, " swap work->"),
        "the wake comes before the swap it caused:\n{log}"
    );
    assert!(!log.contains("wake: interval"), "no interval tick: {log}");
    // Under `--nocapture` the log is the evidence an operator would read.
    println!("[#2909 event] {}", log.replace('\n', "\n[#2909 event] "));
    for l in log.lines() {
        assert_log_grammar(l, true);
    }
    let (out, refused) = f.stop_until_gone(pid);
    f.assert_stopped(&out, refused, pid);
}

#[test]
fn stop_finishes_while_the_rotator_waits_out_a_long_interval() {
    let f = Fixture::new();
    f.usage("work", 10, 10);
    let (_r, pid) = start_long(&f);
    wait_until("the first cycle", || cycles(&f) >= 1);
    let out = output_within(
        "`profile rotate stop`",
        &mut f.cmd(&["profile", "rotate", "stop"]),
    );
    assert_no_secrets(&out);
    assert!(
        out.status.success(),
        "stop must not be refused during a long wait: {}",
        text(&out.stderr)
    );
    wait_until("the rotator to exit", || !alive(pid));
}

/// Any limit kind is an event (#2909), in a running rotator: a credits
/// limit handed on for the live login moves it at once. A hand-off naming a
/// kind this binary does not know is removed unread and holds no login
/// back. The first candidate still qualifies. The log never
/// quotes the unknown word, which another writer chose. Issue #3997: every
/// hand-off is gone once read and nothing is stored.
#[test]
fn a_running_rotator_honours_a_credits_limit_and_drops_an_unknown_kind() {
    let f = Fixture::new();
    f.usage("work", 10, 10);
    fs::create_dir_all(f.rotate_dir()).unwrap();
    fs::set_permissions(f.rotate_dir(), fs::Permissions::from_mode(0o700)).unwrap();
    hand_on(&f, "extra", "org_monthly_cap", now() - 60);
    let (_r, pid) = start_long(&f);
    wait_until("the first cycle", || cycles(&f) >= 1);
    assert!(!f.log().contains(" swap "), "work has room: {}", f.log());
    // The live login meets its credits limit and a step hands it on.
    f.usage("work", 100, 40);
    hand_on(&f, "work", "credits", now());
    wait_until("a swap off work caused by the credits-limit event", || {
        f.log()
            .lines()
            .any(|l| l.contains(" swap ") && l.contains("work->"))
    });
    let (out, refused) = f.stop_until_gone(pid);
    f.assert_stopped(&out, refused, pid);
    let log = f.log();
    assert!(log.contains(" swap work->extra live "), "{log}");
    let woke = first(&log, "wake: ledger changed").expect("the event woke the rotator");
    assert!(Some(woke) < first(&log, " swap work->"), "{log}");
    assert!(!log.contains("wake: interval"), "no interval tick: {log}");
    assert!(
        !log.contains("org_monthly_cap"),
        "an unknown kind is never quoted: {log}"
    );
    assert_eq!(waiting(&f), 0, "every hand-off is removed once read");
    println!("[#2909 kinds] {}", log.replace('\n', "\n[#2909 kinds] "));
    for l in log.lines() {
        assert_log_grammar(l, true);
    }
}

/// Rewrites the rotate ledger with the same content in compact form, where
/// the rotator writes pretty JSON, so every byte may differ from its own
/// save.
fn rewrite_ledger(f: &Fixture) {
    let v = f.ledger().expect("the ledger");
    let tmp = f.rotate_dir().join("ledger.json.stand-in");
    fs::write(&tmp, v.to_string()).unwrap();
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600)).unwrap();
    fs::rename(&tmp, f.rotate_dir().join("ledger.json")).unwrap();
}

/// A ledger write that leaves the model records as they were starts no
/// cycle, whoever wrote it and whatever its bytes. Only a hand-off or a
/// change in the model records does, which is what bounds the extra cycles
/// events can cause without a wall-clock floor.
///
/// A stand-in writer rewrites the ledger three times; only then does work
/// run out and its limit get handed on. Exactly one wake and one cycle
/// follow the first, and they are the event's.
#[test]
fn a_ledger_write_that_changes_no_model_record_starts_no_cycle() {
    let f = Fixture::new();
    f.usage("work", 10, 10);
    let (_r, pid) = start_long(&f);
    wait_until("the first cycle", || measured(&f) >= 1);
    // The first cycle's own save, so the rewrites below meet a rotator that
    // has finished its cycle and is waiting, or about to.
    wait_until("the first cycle's save", || {
        f.ledger().is_some_and(|l| l.get("last_cycle").is_some())
    });
    for _ in 0..3 {
        rewrite_ledger(&f);
    }
    f.usage("work", 100, 40);
    hand_on(&f, "work", "session", now());
    wait_until("a swap off work caused by the event", || {
        f.log()
            .lines()
            .any(|l| l.contains(" swap ") && l.contains("work->"))
    });
    let (out, refused) = f.stop_until_gone(pid);
    f.assert_stopped(&out, refused, pid);
    let log = f.log();
    assert_eq!(
        log.matches("wake: ledger changed").count(),
        1,
        "only the event woke the rotator:\n{log}"
    );
    assert_eq!(
        measured(&f),
        2,
        "the first cycle and the event's, and no other:\n{log}"
    );
    assert!(log.contains(" swap work->extra live "), "{log}");
    assert!(!log.contains("wake: interval"), "no interval tick: {log}");
    println!("[#2909 same] {}", log.replace('\n', "\n[#2909 same] "));
    for l in log.lines() {
        assert_log_grammar(l, true);
    }
}
/// The cycles that measured, by their `cycle live=` lines.
fn measured(f: &Fixture) -> usize {
    f.log()
        .lines()
        .filter(|l| l.contains(" cycle live="))
        .count()
}

/// The `/usage` reads made so far of work, spare and extra.
fn reads(f: &Fixture) -> [usize; 3] {
    ["work", "spare", "extra"].map(|p| f.usage_probes(p))
}

/// Every login reports when its windows reset, which a kept reading needs
/// before it can stand for its login (`cycle::event_read`).
fn readings_with_resets(f: &Fixture) {
    f.usage_resetting("work", 10, 10, 3);
    f.usage_resetting("spare", 10, 20, 3);
    f.usage_resetting("extra", 50, 50, 3);
}

/// Issue #2909, "Wanted" item 3: fewer probes. A cycle woken by a limit
/// event reads the live login, takes the other logins' figures from the
/// readings the first cycle kept, and reads a login it has no kept reading
/// of. Issue #3728: the first cycle reads the candidates in name order up
/// to the first with room, extra, so spare is first read in the event
/// cycle; that read is its one read before the swap, and extra, which the
/// event cycle did not choose, is not read again.
#[test]
fn an_event_cycle_reads_the_live_login_and_the_chosen_target_only() {
    let f = Fixture::new();
    readings_with_resets(&f);
    let (_r, pid) = start_long(&f);
    wait_until("the first cycle's save", || {
        f.ledger().is_some_and(|l| l.get("last_cycle").is_some())
    });
    let before = reads(&f);
    assert!(
        before[0] >= 1 && before[2] >= 1 && before[1] == 0,
        "the first cycle reads work and extra, the first candidate with room: {before:?}\n{}",
        f.log()
    );
    assert!(!f.log().contains(" swap "), "work has room: {}", f.log());
    // The login runs out and a step hands the limit on.
    f.usage_resetting("work", 100, 40, 3);
    hand_on(&f, "work", "session", now());
    wait_until("a swap off work caused by the event", || {
        f.log()
            .lines()
            .any(|l| l.contains(" swap ") && l.contains("work->"))
    });
    let (out, refused) = f.stop_until_gone(pid);
    f.assert_stopped(&out, refused, pid);
    let after = reads(&f);
    let log = f.log();
    assert!(log.contains(" swap work->spare live "), "{log}");
    assert_eq!(after[0], before[0] + 1, "work, live, is read once:\n{log}");
    assert_eq!(
        after[1],
        before[1] + 1,
        "spare, the target, is read once before the swap:\n{log}"
    );
    assert_eq!(after[2], before[2], "extra is not read again:\n{log}");
    // The event woke the rotator, the cycle said what it read, and only
    // then did the swap happen. The cycle read spare, so the gate does not
    // read it again.
    let at = |needle: &str| first(&log, needle).unwrap_or_else(|| panic!("{needle}:\n{log}"));
    let woke = at("wake: ledger changed");
    let narrowed = at("wake: read 2 of 3 logins, the others from their last reading");
    let swap = at(" swap work->spare ");
    assert!(woke < narrowed && narrowed < swap, "{log}");
    assert!(!log.contains("reread: spare"), "{log}");
    assert_eq!(measured(&f), 2, "the first cycle and the event's:\n{log}");
    println!("[#2909 reads] {}", log.replace('\n', "\n[#2909 reads] "));
    for l in log.lines() {
        assert_log_grammar(l, true);
    }
}

/// Issue #4142: a read that outlasts its cycle shows the login's last
/// reading with its age in seconds. A busy host makes such a line, so the
/// grammar is checked on the recorded lines and not left to the load.
#[test]
fn the_log_grammar_accepts_a_read_still_running_with_its_last_reading() {
    for line in [
        "2026-12-25T10:07:19Z cycle live=work work:unknown, still running, \
         last s=10%,w=10%,cached=1s extra:s=50%,w=50% \
         spare:unknown, not read by the cycle's deadline",
        "2026-12-25T11:29:04Z cycle live=work work:unknown, still running, \
         last s=10%,w=10%,cached=5s extra:unknown, still running, \
         last s=50%,w=50%,cached=5s spare:unknown, not read by the cycle's deadline",
    ] {
        assert_log_grammar(line, true);
    }
}

/// Issue #2909, item 3, the other side, as issue #3728 changes it: a cycle
/// woken by `--interval` takes no kept reading of a login it reaches, and
/// reads the live login and the candidates in name order up to the first
/// with room, extra; its `wake: read` line counts the logins it left
/// unread. With no event at all, every cycle after the first is an
/// interval cycle.
#[test]
fn an_interval_cycle_reads_the_live_login_and_the_candidates_up_to_one_with_room() {
    let f = Fixture::new();
    readings_with_resets(&f);
    let (_r, pid) = start_every(&f, "3");
    wait_until("three cycles", || measured(&f) >= 3);
    let (out, refused) = f.stop_until_gone(pid);
    f.assert_stopped(&out, refused, pid);
    let log = f.log();
    assert!(log.contains("wake: interval"), "{log}");
    assert!(
        log.contains("not read after a confirmed candidate"),
        "the cycle names the logins it left unread:\n{log}"
    );
    // A read still running when a cycle stops waiting is not started again
    // by the next, so three cycles start at least two reads of work and of
    // extra. A cycle reaches spare only while extra's read is still running.
    let got = reads(&f);
    assert!(got[0] >= 2 && got[2] >= 2, "{got:?}\n{log}");
    println!(
        "[#2909 interval] {}",
        log.replace('\n', "\n[#2909 interval] ")
    );
    for l in log.lines() {
        assert_log_grammar(l, true);
    }
}
