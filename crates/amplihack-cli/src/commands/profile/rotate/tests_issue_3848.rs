//! Issue #3848: a rotator swapped onto a login on a stored reading after
//! another host had spent that login. The swap target's usage figure now
//! comes from a confirming read made for that swap. A 429 or a failed
//! confirming read moves the rotator to a candidate already confirmed by a
//! read in the cycle, or keeps it on its current login. A target whose
//! probe failed in the cycle is rejected without a read, which leaves the
//! decision's one confirming read for the next candidate. Wired from
//! `prelude.rs`.
//!
//! The fixture is `tests_issue_2910_fixture`: the real cycle, swap, ledger
//! and log under a temporary HOME and profile root, a stubbed measurement
//! and a synthetic decision clock. Every usage figure comes from a stand-in
//! reader shared by the rotators of a test, which counts its calls. Nothing
//! reads a login, starts `claude` or uses the network. The assertions are on
//! decisions, probes, call counts and the live login, never on log text.

use crate::commands::profile::auto_switch::kit::State;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::{Ctx, CycleOutcome, Mode};
use crate::commands::profile::rotate::decide::target_confirm::{Unconfirmed, Why};
use crate::commands::profile::rotate::decide::target_msg::reject;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    BOTH, Fleet, clock, fleet, name, run_tuned, stub, unread,
};
use crate::commands::profile::rotate::decide::target_seen::{Extra, Seen};
use crate::commands::profile::rotate::decide::{Decision, Probed, Reading, Reason};
use crate::commands::profile::rotate::fresh::{self, Reread};
use crate::commands::profile::rotate::fresh_msg::time_limit;
use crate::commands::profile::rotate::measure::ProbeLabel;
use crate::commands::profile::rotate::observe::{Measurement, decide_with, snapshot};
use crate::commands::profile::rotate::settings::CreditFallback;
use crate::commands::profile::rotate::tests_issue_1870::rd;
use crate::commands::profile::rotate::tests_revalidate_cause::ctx_with;
use amplihack_utils::rotator_status::swap_record::{SWAP_FILE, SwapRecord};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::time::Duration;

// --- The stand-in reader ------------------------------------------------------------

/// What the stand-in reader answers for one login.
#[derive(Debug, Clone, PartialEq)]
enum Answer {
    /// A successful read with these figures.
    Read(Probed),
    /// The usage endpoint answered HTTP 429.
    Http429,
    /// The read failed in transport.
    Failed,
}

impl Answer {
    fn probe(&self) -> (Probed, Option<ProbeLabel>) {
        match self {
            Answer::Read(p) => (p.clone(), None),
            Answer::Http429 => (unread(), Some(ProbeLabel::Http429)),
            Answer::Failed => (unread(), Some(ProbeLabel::Transport)),
        }
    }
}

#[derive(Default)]
struct Reader {
    answers: BTreeMap<String, Answer>,
    calls: BTreeMap<String, usize>,
}

thread_local! {
    static READER: RefCell<Reader> = RefCell::new(Reader::default());
    /// What the gate of [`gate_on`] has spent of its time budget.
    static SPENT: std::cell::Cell<Duration> = const { std::cell::Cell::new(Duration::ZERO) };
}

fn reset_reader() {
    READER.with(|r| *r.borrow_mut() = Reader::default());
}

fn answer(who: &str, a: Answer) {
    READER.with(|r| r.borrow_mut().answers.insert(who.to_string(), a));
}

/// Confirming reads the stand-in served for `who`.
fn calls(who: &str) -> usize {
    READER.with(|r| r.borrow().calls.get(who).copied().unwrap_or(0))
}

/// The stand-in's answer for `who`, without counting a call: what the
/// cycle's own probe of `who` gives.
fn cycle_probe(who: &str) -> (Probed, Option<ProbeLabel>) {
    READER.with(|r| {
        r.borrow()
            .answers
            .get(who)
            .map_or((unread(), None), Answer::probe)
    })
}

/// The confirming read: the stand-in's answer for `who`, counted.
fn stand_in(_: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    READER.with(|r| {
        let mut r = r.borrow_mut();
        *r.calls.entry(who.as_str().to_string()).or_default() += 1;
        r.answers
            .get(who.as_str())
            .map_or((unread(), None), Answer::probe)
    })
}

/// The labels a cycle's probes of `who` earned, for the fixture.
/// A cycle's probes and the labels they earned, as the fixture takes them.
type Table = (Vec<(&'static str, Probed)>, Vec<(&'static str, ProbeLabel)>);

fn cycle_table(who: &[&'static str]) -> Table {
    let mut table = Vec::new();
    let mut labels = Vec::new();
    for w in who {
        let (p, l) = cycle_probe(w);
        table.push((*w, p));
        if let Some(l) = l {
            labels.push((*w, l));
        }
    }
    (table, labels)
}

/// One watch cycle of the rotator `f`, its live login at `live`, every
/// figure from the stand-in.
fn cycle(
    f: &Fleet,
    s: fn() -> crate::commands::profile::rotate::settings::Settings,
    live: Probed,
    who: &[&'static str],
) -> CycleOutcome {
    let (table, labels) = cycle_table(who);
    run_tuned(f, s(), live, &table, &labels, Mode::Watch, &|ctx| {
        ctx.reread = Some(stand_in);
    })
}

/// A stored low reading of `who`, taken `age` seconds before the decision,
/// with a known per-model week below `--week-at`: what rotator A held on
/// 14 December.
fn stored_low(f: &Fleet, who: &str, age: i64) {
    f.history(who, age, 21, 30);
    f.model_week(who, 10.0);
}

/// The live login at its session threshold under both settings.
fn at_threshold() -> Probed {
    rd(99.0, 50.0, None)
}

// --- The 14 December reproduction ---------------------------------------------------

/// Two rotators over the same logins. Rotator B reads `rr` with room and
/// swaps onto it. B's use spends `rr`: the stand-in now answers 429 for a
/// read of it, and shows it spent if read. Rotator A holds a low stored
/// reading of `rr` from ten minutes before, and its live login is at its
/// threshold. A must not swap onto `rr`.
#[test]
fn a_rotator_does_not_swap_onto_a_login_another_rotator_spent() {
    for (label, s) in BOTH {
        reset_reader();
        let b = fleet(&["rr"], &[]);
        answer("rr", Answer::Read(rd(21.0, 30.0, None)));
        let out = cycle(&b, s, at_threshold(), &["rr"]);
        assert_eq!(out, CycleOutcome::Swapped, "{label}: {}", b.log());
        assert!(b.live_is("rr"), "{label}: {}", b.log());
        assert_eq!(calls("rr"), 1, "{label}: B confirmed rr once");

        // B's use spends rr, and the endpoint answers 429 for it.
        answer("rr", Answer::Http429);
        let a = fleet(&["rr"], &[]);
        stored_low(&a, "rr", 600);
        let out = cycle(&a, s, at_threshold(), &["rr"]);
        assert_ne!(out, CycleOutcome::Swapped, "{label}: {}", a.log());
        assert!(a.live_is("work"), "{label}: {}", a.log());

        // Read successfully, rr shows spent: A still does not swap onto it.
        answer("rr", Answer::Read(rd(100.0, 100.0, None)));
        let out = cycle(&a, s, at_threshold(), &["rr"]);
        assert_ne!(out, CycleOutcome::Swapped, "{label}: {}", a.log());
        assert!(a.live_is("work"), "{label}: {}", a.log());
    }
}

// --- A confirming read that answers 429 or fails ------------------------------------

/// The decision and the freshness gate of one cycle of rotator `f`, whose
/// live login is at its threshold. `rr` was read in the cycle with the
/// most room and is chosen; `bb` was read in the cycle with less. When
/// `bb_confirmed`, `bb` is already confirmed by a read made in the cycle.
fn gate(f: &Fleet, bb_confirmed: bool) -> Measurement {
    let probes = vec![
        (name("rr"), rd(10.0, 10.0, None)),
        (name("bb"), rd(30.0, 30.0, None)),
    ];
    gate_with(f, bb_confirmed, probes, Vec::new())
}

/// [`gate`] with the cycle's probes and the labels their errors earned
/// given by the test. The decision must still choose `rr` first.
fn gate_with(
    f: &Fleet,
    bb_confirmed: bool,
    probes: Vec<(ProfileName, Probed)>,
    labels: Vec<(ProfileName, ProbeLabel)>,
) -> Measurement {
    gate_first(f, bb_confirmed, probes, labels, "rr")
}

/// [`gate_with`], where the decision must choose `first` first.
fn gate_first(
    f: &Fleet,
    bb_confirmed: bool,
    probes: Vec<(ProfileName, Probed)>,
    labels: Vec<(ProfileName, ProbeLabel)>,
    first: &str,
) -> Measurement {
    gate_on(
        f,
        at_threshold(),
        bb_confirmed,
        (probes, labels),
        first,
        |_| {},
    )
}

/// The cycle's probes and the labels their errors earned.
type Probes = (Vec<(ProfileName, Probed)>, Vec<(ProfileName, ProbeLabel)>);

/// [`gate_first`] with the live login's probe `live` and the context changed
/// by `tune`.
fn gate_on(
    f: &Fleet,
    live: Probed,
    bb_confirmed: bool,
    (probes, labels): Probes,
    first: &str,
    tune: impl FnOnce(&mut Ctx),
) -> Measurement {
    let mut ctx = ctx_with(&f.e, stub);
    ctx.now = clock;
    ctx.reread = Some(stand_in);
    tune(&mut ctx);
    let snap = snapshot(&ctx, &State::new(ctx.store.root()).unwrap()).unwrap();
    let at = clock();
    let mut extra = Extra::for_cycle(
        ctx.store.root(),
        labels,
        ctx.stored.times(at),
        &snap.decision_overflow(),
        snap.measured_live(),
        at,
    );
    if bb_confirmed {
        extra.confirmed.insert(name("bb"));
    }
    extra.limited = ctx.limited.clone(); // This cycle's limit events (#3997).
    let m = decide_with(&ctx, &snap, live, probes, at, &extra).unwrap();
    assert!(
        matches!(&m.decision, Decision::Swap { to, .. } if to == &name(first)),
        "the decision chooses {first} first: {:?}",
        m.decision
    );
    fresh::settle_timed(
        &ctx,
        &snap,
        m,
        Reread::Allowed,
        Duration::from_secs(60),
        || SPENT.with(std::cell::Cell::get),
        |live, probes, extra, at| decide_with(&ctx, &snap, live, probes, at, extra),
    )
    .unwrap()
}

fn swap_target(m: &Measurement) -> Option<&ProfileName> {
    match &m.decision {
        Decision::Swap { to, .. } => Some(to),
        _ => None,
    }
}

/// With `bb` already confirmed, a confirming read of `rr` that gives
/// `bad` moves the rotator to `bb`, and `bb` is not read again.
fn moves_to_the_confirmed_candidate(bad: Answer) {
    reset_reader();
    let f = fleet(&["rr", "bb"], &[]);
    answer("rr", bad.clone());
    answer("bb", Answer::Read(rd(30.0, 30.0, None)));
    let m = gate(&f, true);
    assert_eq!(
        swap_target(&m),
        Some(&name("bb")),
        "{bad:?}: {:?}",
        m.decision
    );
    assert_eq!(calls("rr"), 1, "{bad:?}: rr is read once for the swap");
    assert_eq!(calls("bb"), 0, "{bad:?}: bb was already confirmed");
}

/// With no other candidate confirmed, a confirming read of `rr` that gives
/// `bad` keeps the rotator on its live login, in the gate and in a cycle.
fn stays_with_none_confirmed(bad: Answer) {
    reset_reader();
    let f = fleet(&["rr", "bb"], &[]);
    answer("rr", bad.clone());
    answer("bb", Answer::Read(rd(30.0, 30.0, None)));
    let m = gate(&f, false);
    assert_eq!(swap_target(&m), None, "{bad:?}: {:?}", m.decision);
    assert_eq!(calls("rr"), 1, "{bad:?}");
    assert_eq!(calls("bb"), 0, "{bad:?}: one confirmation per decision");

    for (label, s) in BOTH {
        reset_reader();
        let f = fleet(&["rr", "bb"], &[]);
        answer("rr", Answer::Read(rd(10.0, 10.0, None)));
        answer("bb", Answer::Read(rd(30.0, 30.0, None)));
        let (table, labels) = cycle_table(&["rr", "bb"]);
        answer("rr", bad.clone());
        let out = run_tuned(
            &f,
            s(),
            at_threshold(),
            &table,
            &labels,
            Mode::Watch,
            &|ctx| {
                ctx.reread = Some(stand_in);
            },
        );
        assert_ne!(out, CycleOutcome::Swapped, "{label} {bad:?}: {}", f.log());
        assert!(f.live_is("work"), "{label} {bad:?}: {}", f.log());
        assert_eq!(calls("rr"), 1, "{label} {bad:?}");
    }
}

#[test]
fn a_429_confirming_read_moves_to_a_candidate_already_confirmed() {
    moves_to_the_confirmed_candidate(Answer::Http429);
}

#[test]
fn a_429_confirming_read_with_no_candidate_confirmed_stays() {
    stays_with_none_confirmed(Answer::Http429);
}

#[test]
fn a_failed_confirming_read_moves_to_a_candidate_already_confirmed() {
    moves_to_the_confirmed_candidate(Answer::Failed);
}

#[test]
fn a_failed_confirming_read_with_no_candidate_confirmed_stays() {
    stays_with_none_confirmed(Answer::Failed);
}

// --- A candidate rejected without a read ------------------------------------------

/// `rr`'s probe answered `bad` in this cycle, and its recent low stored
/// reading ranks it first. Rejecting it makes no read. After a failed read
/// that is not a 429, the decision's one confirming read is left for `bb`,
/// read in the cycle with less room but enough: `bb` is read once to confirm
/// it and the rotator swaps onto it. Issue #3962: the same after a 429, which
/// is `rr`'s own and does not stop the read of `bb`.
fn a_failed_probe_leaves_the_confirmation_to_the_next(bad: Answer) {
    reset_reader();
    let f = fleet(&["rr", "bb"], &[]);
    stored_low(&f, "rr", 60);
    answer("rr", bad.clone());
    answer("bb", Answer::Read(rd(60.0, 70.0, None)));
    let (rr_probe, rr_label) = bad.probe();
    let probes = vec![(name("rr"), rr_probe), (name("bb"), rd(60.0, 70.0, None))];
    let labels = rr_label.map(|l| (name("rr"), l)).into_iter().collect();
    let m = gate_with(&f, false, probes, labels);
    assert!(
        m.seen.extra.rejected.contains(&name("rr")),
        "{bad:?}: rr is rejected"
    );
    assert_eq!(
        calls("rr"),
        0,
        "{bad:?}: rr's failed probe is not read again"
    );
    assert_eq!(calls("bb"), 1, "{bad:?}: bb gets the one confirming read");
    assert_eq!(
        swap_target(&m),
        Some(&name("bb")),
        "{bad:?}: {:?}",
        m.decision
    );
    assert!(m.seen.extra.confirmed.contains(&name("bb")));
}

#[test]
fn a_429_cycle_probe_leaves_the_confirmation_to_the_next_candidate() {
    a_failed_probe_leaves_the_confirmation_to_the_next(Answer::Http429);
}

#[test]
fn a_failed_cycle_probe_leaves_the_confirmation_to_the_next_candidate() {
    a_failed_probe_leaves_the_confirmation_to_the_next(Answer::Failed);
}

/// The same, with `bb`'s read set to answer 429. Issue #3962: after `rr`'s
/// 429 the gate still makes its one confirming read of `bb`, which answers
/// 429, and the rotator stays.
#[test]
fn a_429_probe_then_a_429_read_of_the_next_candidate_stays() {
    reset_reader();
    let f = fleet(&["rr", "bb"], &[]);
    stored_low(&f, "rr", 60);
    answer("rr", Answer::Http429);
    answer("bb", Answer::Http429);
    let probes = vec![(name("rr"), unread()), (name("bb"), rd(60.0, 70.0, None))];
    let m = gate_with(&f, false, probes, vec![(name("rr"), ProbeLabel::Http429)]);
    assert_eq!(swap_target(&m), None, "{:?}", m.decision);
    assert_eq!(calls("rr"), 0);
    assert_eq!(calls("bb"), 1, "one confirming read after rr's 429");
}

/// Ruling 6: three targets rejected without a read, each ranked first on a
/// recent stored reading after its probe answered 429 in the cycle. Issue
/// #3962: those 429s are the three logins' own, so the fourth, `bb`, read in
/// the cycle with less room, gets the one confirming read and the rotator
/// swaps onto it.
#[test]
fn three_rejections_after_a_429_leave_the_confirming_read_to_the_fourth() {
    reset_reader();
    let failed = ["r1", "r2", "r3"];
    let f = fleet(&["r1", "r2", "r3", "bb"], &[]);
    for who in failed {
        stored_low(&f, who, 60);
        answer(who, Answer::Http429);
    }
    answer("bb", Answer::Read(rd(60.0, 70.0, None)));
    let mut probes: Vec<_> = failed.iter().map(|w| (name(w), unread())).collect();
    probes.push((name("bb"), rd(60.0, 70.0, None)));
    let labels = failed
        .iter()
        .map(|w| (name(w), ProbeLabel::Http429))
        .collect();
    let m = gate_first(&f, false, probes, labels, "r1");
    for who in failed {
        assert!(m.seen.extra.rejected.contains(&name(who)), "{who}");
        assert_eq!(calls(who), 0, "{who} is not read again");
    }
    assert_eq!(calls("bb"), 1, "bb gets the one confirming read");
    assert_eq!(swap_target(&m), Some(&name("bb")), "{:?}", m.decision);
}

// --- The approving figure -----------------------------------------------------------

/// A swap that goes ahead is approved on the stand-in's read made for it,
/// not on the figure the decision ranked on (10% and 10%, read now 15% and
/// 20%, still ahead of `bb`): the reader is called for the
/// target, and the target's probe the decision ends on is that read.
#[test]
fn the_swap_is_approved_on_the_read_made_for_it() {
    reset_reader();
    let f = fleet(&["rr", "bb"], &[]);
    let read = rd(15.0, 20.0, None);
    answer("rr", Answer::Read(read.clone()));
    answer("bb", Answer::Read(rd(30.0, 30.0, None)));
    let m = gate(&f, false);
    assert_eq!(swap_target(&m), Some(&name("rr")), "{:?}", m.decision);
    assert_eq!(calls("rr"), 1);
    let (_, probes) = m.probed.as_ref().expect("the gate keeps the probes");
    let (_, swapped_to) = probes
        .iter()
        .find(|(n, _)| n == &name("rr"))
        .expect("rr's probe");
    assert_eq!(swapped_to.reading, read.reading);
    assert_eq!(swapped_to.windows, read.windows);
    assert!(m.seen.extra.confirmed.contains(&name("rr")));
}

// --- A live login that cannot run (the maintainer's ruling on #3848) ----------------

/// The live login with its session window at 100%: it cannot run.
fn cannot_run() -> Probed {
    rd(100.0, 50.0, None)
}

/// Each side of the ruling at the gate. `rr`, read in the cycle with the
/// most room, is chosen; its confirming read gives `bad`. While the live
/// login can still run (at its threshold, below 100%), `bb` is left unread
/// at the decision's one confirmation and the rotator stays. When it cannot
/// run, `rr`'s failed read does not end the choice (issue #3962): `bb`, read
/// in this cycle with room, is taken on that read, with no second one.
#[test]
fn a_failed_confirming_read_stays_while_the_live_login_can_run_and_moves_when_it_cannot() {
    for (bad, label) in [
        (Answer::Http429, ProbeLabel::Http429),
        (Answer::Failed, ProbeLabel::Transport),
    ] {
        for (live, moves) in [(at_threshold(), false), (cannot_run(), true)] {
            reset_reader();
            let f = fleet(&["rr", "bb"], &[]);
            answer("rr", bad.clone());
            answer("bb", Answer::Read(rd(30.0, 30.0, None)));
            let probes = vec![
                (name("rr"), rd(10.0, 10.0, None)),
                (name("bb"), rd(30.0, 30.0, None)),
            ];
            let m = gate_on(&f, live, false, (probes, Vec::new()), "rr", |_| {});
            let case = format!("{bad:?}, moves={moves}");
            assert_eq!(calls("rr"), 1, "{case}: rr is read once for the swap");
            assert_eq!(calls("bb"), 0, "{case}: bb is not read again");
            assert!(!m.seen.extra.confirmed.contains(&name("rr")), "{case}");
            if moves {
                assert_eq!(
                    swap_target(&m),
                    Some(&name("bb")),
                    "{case}: {:?}",
                    m.decision
                );
                assert!(m.seen.extra.confirmed.contains(&name("bb")), "{case}");
                assert_eq!(m.seen.unconfirmed, None, "{case}");
                let refused = bad == Answer::Http429;
                assert_eq!(m.seen.extra.refused(), refused, "{case}");
                let rejected = reject(&name("rr"), &Why::Unknown(label), 95);
                assert!(
                    m.fresh_lines.iter().any(|l| l.starts_with(&rejected)),
                    "{case}: {:?}",
                    m.fresh_lines
                );
            } else {
                assert_eq!(swap_target(&m), None, "{case}: {:?}", m.decision);
                assert_eq!(m.seen.unconfirmed, None, "{case}");
            }
        }
    }
}

/// Round 6, finding 26, under issue #3962: a confirming read of `rr` that
/// answers 429, with the live login unable to run, does not end the choice:
/// `bb`, read in this cycle with room, is taken on that read. An entry call
/// on `bb` that answers with a spend limit then decides again without `bb`
/// (`model_entry::refuse`). No login is read a second time, and as `bb`'s
/// read answered, no move is made on `rr`'s reading: the cycle alerts.
#[test]
fn a_move_refused_by_its_entry_call_reads_no_login_again() {
    use crate::commands::profile::rotate::log::Sink;
    use crate::commands::profile::rotate::spend_blocks::model_entry;
    use crate::commands::profile::usage_cmd::CallReply;
    use amplihack_utils::limit_model::LimitModel;
    reset_reader();
    let f = fleet(&["rr", "bb"], &[]);
    answer("rr", Answer::Http429);
    answer("bb", Answer::Read(rd(30.0, 30.0, None)));
    let probes = vec![
        (name("rr"), rd(10.0, 10.0, None)),
        (name("bb"), rd(30.0, 30.0, None)),
    ];
    let m = gate_on(&f, cannot_run(), false, (probes, Vec::new()), "rr", |_| {});
    assert_eq!(swap_target(&m), Some(&name("bb")), "{:?}", m.decision);
    let mut ctx = ctx_with(&f.e, stub);
    ctx.now = clock;
    ctx.reread = Some(stand_in);
    let snap = snapshot(&ctx, &State::new(ctx.store.root()).unwrap()).unwrap();
    let limit = CallReply::Limit {
        spend: true,
        reset: Some(clock() + 3600),
    };
    let mut out = Sink::new(None, false, false);
    let to = (name("bb"), LimitModel::Fable);
    let m = model_entry::answer(&ctx, &snap, m, to, limit, &mut out).unwrap();
    assert_eq!(calls("rr"), 1, "rr is read once, for the swap");
    assert_eq!(calls("bb"), 0, "bb is not read again: {:?}", m.decision);
    assert_eq!(m.decision, Decision::Alert, "{:?}", m.fresh_lines);
    assert_eq!(m.seen.unconfirmed, None);
}

/// The 14 December case, with the live login of rotator A unable to run:
/// `rr`, its only candidate, answers 429 in the cycle and A holds a low
/// stored reading of it from ten minutes before. A stay is a certain stop,
/// so A moves onto `rr` on that reading, with no read of it. With A's live
/// login at its threshold below 100%, A stays
/// (`a_rotator_does_not_swap_onto_a_login_another_rotator_spent`). The swap
/// record holds the stored reading the move was made on, as the swap line
/// shows it (ruling 1 of round 12; #3702, #3728), so the limit-resume hook
/// sees the room the move was made for.
#[test]
fn a_live_login_that_cannot_run_moves_on_the_stored_reading_when_every_read_fails() {
    for (label, s) in BOTH {
        reset_reader();
        answer("rr", Answer::Http429);
        let a = fleet(&["rr"], &[]);
        stored_low(&a, "rr", 600);
        let out = cycle(&a, s, cannot_run(), &["rr"]);
        assert_eq!(out, CycleOutcome::Swapped, "{label}: {}", a.log());
        assert!(a.live_is("rr"), "{label}: {}", a.log());
        assert_eq!(calls("rr"), 0, "{label}: no read is added for the move");
        let raw = std::fs::read(a.e.rs.dir.join(SWAP_FILE)).expect("a swap record");
        let rec: SwapRecord = serde_json::from_slice(&raw).unwrap();
        assert_eq!(rec.live_login, "rr", "{label}");
        let figures = (rec.reading.session, rec.reading.week);
        assert_eq!(figures, (21, 30), "{label}: the stored reading");
    }
}

/// Round 12, minors 4 and 5. The live login cannot run. `rr`, whose probe
/// answered 429 in the cycle, is chosen on its stored reading and rejected
/// without a read; the decision then takes `bb`, on a stored reading older
/// than `rr`'s. Issue #3962: `rr`'s 429 does not stop the confirming read
/// of `bb`, which answers 429 too. Issue #3965: no candidate's read answered
/// in the cycle, so the move onto `rr` is restored. The restored
/// measurement holds `bb` as the gate's read left it, failed, which the
/// cycle records, and the gate's lines hold no rejection of `rr`, the login
/// moved onto.
#[test]
fn a_restored_move_after_a_429_keeps_the_next_read_and_drops_its_rejection() {
    reset_reader();
    let f = fleet(&["rr", "bb"], &[]);
    stored_low(&f, "rr", 60);
    answer("rr", Answer::Http429);
    answer("bb", Answer::Http429);
    // `rr`'s stored reading (21% and 30%) has more room than `bb`'s, which
    // is a stored one too, taken before `rr`'s.
    let bb_stored = rd(40.0, 40.0, Some(clock() - 120));
    let probes = vec![(name("rr"), unread()), (name("bb"), bb_stored)];
    let labels = vec![(name("rr"), ProbeLabel::Http429)];
    let m = gate_on(&f, cannot_run(), false, (probes, labels), "rr", |_| {});
    assert_eq!(swap_target(&m), Some(&name("rr")), "{:?}", m.decision);
    assert!(
        matches!(m.seen.unconfirmed, Some((ref n, _)) if n == &name("rr")),
        "{:?}",
        m.seen.unconfirmed
    );
    assert_eq!((calls("rr"), calls("bb")), (0, 1));
    let failed = Some(Reading::Failed);
    let (_, probes) = m.probed.as_ref().expect("the gate keeps the probes");
    let bb = probes.iter().find(|(n, _)| n == &name("bb"));
    assert_eq!(bb.map(|(_, p)| p.reading), failed, "the gate's read");
    let bb = m.others.iter().find(|(n, _)| n == &name("bb"));
    assert_eq!(bb.map(|(_, r)| *r), failed, "the capacity file's");
    assert!(
        m.seen.extra.rejected.contains(&name("bb")),
        "bb's rejection"
    );
    let rejected = reject(&name("rr"), &Why::Unknown(ProbeLabel::Http429), 95);
    assert!(
        !m.fresh_lines.iter().any(|l| l.starts_with(&rejected)),
        "{:?}",
        m.fresh_lines
    );
}

/// The order against the credit fallback (#3873): the unconfirmed move
/// comes first, and the fallback applies only when there is no candidate at
/// all. `reserve` is named as the credit fallback and is spent; the live
/// login cannot run. With `rr` a candidate whose read failed, and no read
/// answered in the cycle (`reserve`'s figures are a stored reading, issue
/// #3965), the rotator moves onto `rr`, unconfirmed. Without it, the credit
/// fallback is used.
#[test]
fn the_unconfirmed_move_comes_before_the_credit_fallback() {
    let fallback = |ctx: &mut Ctx| ctx.settings.credit_fallback = CreditFallback::of("reserve");
    reset_reader();
    let f = fleet(&["rr", "reserve"], &[]);
    stored_low(&f, "rr", 60);
    answer("rr", Answer::Http429);
    let probes = vec![
        (name("rr"), unread()),
        (name("reserve"), rd(100.0, 100.0, Some(clock() - 60))),
    ];
    let labels = vec![(name("rr"), ProbeLabel::Http429)];
    let m = gate_on(&f, cannot_run(), false, (probes, labels), "rr", fallback);
    assert_eq!(swap_target(&m), Some(&name("rr")), "{:?}", m.decision);
    assert!(
        matches!(m.seen.unconfirmed, Some((ref n, _)) if n == &name("rr")),
        "{:?}",
        m.seen.unconfirmed
    );
    assert_eq!(calls("rr"), 0, "rr's failed probe is not read again");

    reset_reader();
    let f = fleet(&["reserve"], &[]);
    let probes = vec![(name("reserve"), rd(100.0, 100.0, None))];
    let m = gate_on(
        &f,
        cannot_run(),
        false,
        (probes, Vec::new()),
        "reserve",
        fallback,
    );
    assert!(
        matches!(
            m.decision,
            Decision::Swap {
                reason: Reason::CreditFallback,
                ..
            }
        ),
        "{:?}",
        m.decision
    );
    assert_eq!(m.seen.unconfirmed, None);
}

/// Issue #3965, part 3, with a credit fallback login's read: the first case
/// of [`the_unconfirmed_move_comes_before_the_credit_fallback`] with
/// `reserve`'s figures read in the cycle. That read answered, and `rr`'s
/// did not, so no move is made onto `rr` on its stored reading. `rr` is not
/// read again. By the maintainer's ruling on #3967, `rr`'s room is unknown
/// only because its own read failed in the cycle, which does not keep the
/// credit fallback out, so the gate ends with the move onto `reserve`.
#[test]
fn a_read_of_the_credit_fallback_login_that_answered_rules_out_the_blind_move() {
    let fallback = |ctx: &mut Ctx| ctx.settings.credit_fallback = CreditFallback::of("reserve");
    reset_reader();
    let f = fleet(&["rr", "reserve"], &[]);
    stored_low(&f, "rr", 60);
    answer("rr", Answer::Http429);
    let probes = vec![
        (name("rr"), unread()),
        (name("reserve"), rd(100.0, 100.0, None)),
    ];
    let labels = vec![(name("rr"), ProbeLabel::Http429)];
    let m = gate_on(&f, cannot_run(), false, (probes, labels), "rr", fallback);
    assert_ne!(swap_target(&m), Some(&name("rr")), "{:?}", m.decision);
    assert_eq!(m.seen.unconfirmed, None);
    assert_eq!(calls("rr"), 0, "rr's failed probe is not read again");
    let onto_reserve = Decision::Swap {
        to: name("reserve"),
        reason: Reason::CreditFallback,
    };
    assert_eq!(m.decision, onto_reserve, "{:?}", m.fresh_lines);
}

/// Issue #3965, part 3, with a credit login read inside the gate. The live
/// login `work` is a credit login with a spend limit event this cycle, so it
/// cannot run.
/// `rr`, refused, is chosen on its stored reading and rejected without a
/// read. The decision then moves onto `cc`, another credit login, on a
/// reading carried from an earlier cycle, so the gate reads `cc` before that
/// move (#3728, point 12). The read answers with `cc`'s one model's week
/// used up, so it is no target. `rr`'s read did not answer, so no move is
/// made onto `rr`, and the cycle ends in an ALERT.
#[test]
fn a_credit_login_read_in_the_gate_that_answered_rules_out_the_blind_move() {
    use crate::commands::profile::rotate::spend_blocks::SPEND_LIMIT;
    use crate::commands::profile::usage_parse::UsageWindow;
    reset_reader();
    let f = fleet(&["rr", "cc"], &[]);
    f.mark_overflow("work");
    f.mark_overflow("cc");
    stored_low(&f, "rr", 60);
    answer("rr", Answer::Http429);
    // Read, `cc` shows its one model's week used up, so it is no target.
    let mut spent = rd(20.0, 30.0, None);
    spent.windows.week_models = vec![UsageWindow {
        label: "Fable".into(),
        used_percentage: 100.0,
        resets_at: Some(clock() + 2 * 86_400),
        resets_text: None,
        observed_at: None,
    }];
    spent.reading = spent.with_model_weeks(spent.aggregate_reading());
    answer("cc", Answer::Read(spent));
    let carried = Probed {
        carried: true,
        ..rd(10.0, 10.0, None)
    };
    let probes = vec![(name("rr"), unread()), (name("cc"), carried)];
    let labels = vec![(name("rr"), ProbeLabel::Http429)];
    // No plan login reports a reset, so only this lets the move onto `cc`.
    let tune = |ctx: &mut Ctx| {
        ctx.settings.overflow_unknown_reset = true;
        ctx.limited.insert(name("work"), SPEND_LIMIT);
    };
    let live = rd(40.0, 20.0, None);
    let m = gate_on(&f, live, false, (probes, labels), "rr", tune);
    assert_eq!(calls("cc"), 1, "cc is read once, before the move onto it");
    assert_eq!(calls("rr"), 0, "rr's failed probe is not read again");
    assert_ne!(swap_target(&m), Some(&name("rr")), "{:?}", m.decision);
    assert_eq!(m.seen.unconfirmed, None);
    assert_eq!(m.decision, Decision::Alert, "{:?}", m.fresh_lines);
}

/// Minor 5 at the gate's time limit. The live login cannot run and the
/// gate's time budget is spent, so `rr`, then `bb`, are left unread at the
/// time limit, each with its line. The move onto `rr` is restored, its
/// line is dropped, and `bb`'s stays.
#[test]
fn a_move_restored_at_the_time_limit_drops_its_line() {
    reset_reader();
    let f = fleet(&["rr", "bb"], &[]);
    let probes = vec![
        (name("rr"), rd(10.0, 10.0, None)),
        (name("bb"), rd(30.0, 30.0, None)),
    ];
    SPENT.with(|s| s.set(Duration::from_secs(60)));
    let m = gate_on(&f, cannot_run(), false, (probes, Vec::new()), "rr", |_| {});
    SPENT.with(|s| s.set(Duration::ZERO));
    assert_eq!(swap_target(&m), Some(&name("rr")), "{:?}", m.decision);
    assert!(
        matches!(m.seen.unconfirmed, Some((ref n, Unconfirmed::TimeLimit { .. })) if n == &name("rr")),
        "{:?}",
        m.seen.unconfirmed
    );
    assert_eq!((calls("rr"), calls("bb")), (0, 0));
    let lines = &m.fresh_lines;
    assert!(!lines.contains(&time_limit(&name("rr"))), "{lines:?}");
    assert!(lines.contains(&time_limit(&name("bb"))), "{lines:?}");
}

/// Issue #3965: the gate off `work`, which cannot run: a spend limit event
/// names it this cycle. `rr` is chosen first on a stored reading with room
/// taken a minute before, which only a read made may confirm, and the
/// gate's time budget is spent, so `rr` is left unread at the time limit.
/// `reserve` was read in the cycle at 100%. That read answered, so no move
/// is made onto `rr` on its stored reading. `tune` names the fallback, or
/// leaves none.
fn time_limited_off_a_limited_login(tune: impl FnOnce(&mut Ctx)) -> Measurement {
    use crate::commands::profile::rotate::spend_blocks::SPEND_LIMIT;
    reset_reader();
    let f = fleet(&["rr", "reserve"], &[]);
    let tune = |ctx: &mut Ctx| {
        ctx.limited.insert(name("work"), SPEND_LIMIT);
        tune(ctx);
    };
    f.model_week("rr", 10.0);
    let probes = vec![
        (name("rr"), rd(10.0, 10.0, Some(clock() - 60))),
        (name("reserve"), rd(100.0, 100.0, None)),
    ];
    SPENT.with(|s| s.set(Duration::from_secs(60)));
    let live = rd(20.0, 20.0, None);
    let m = gate_on(&f, live, false, (probes, Vec::new()), "rr", tune);
    SPENT.with(|s| s.set(Duration::ZERO));
    assert_eq!(calls("rr"), 0, "rr is left unread at the time limit");
    let lines = &m.fresh_lines;
    assert!(lines.contains(&time_limit(&name("rr"))), "{lines:?}");
    assert_ne!(swap_target(&m), Some(&name("rr")), "{lines:?}");
    assert_eq!(m.seen.unconfirmed, None);
    m
}

/// Issue #3965, by the maintainer's ruling 7835121944 on #3967: while the
/// live login has no room now, a candidate the cycle ruled out of the
/// last-resort move does not keep the credit fallback out, as a read that
/// failed does not: its room is unknown and nothing in this cycle shows it
/// has room. In [`time_limited_off_a_limited_login`] that is `rr`, left
/// unread at the time limit, so with `reserve` named the gate ends with the
/// move onto it. At f345ec0c9 `rr`'s unknown room kept the fallback out and
/// the gate ended in an ALERT on the login with no room.
#[test]
fn a_candidate_left_unread_at_the_time_limit_leaves_the_credit_fallback_to_be_taken() {
    let fallback = |ctx: &mut Ctx| ctx.settings.credit_fallback = CreditFallback::of("reserve");
    let m = time_limited_off_a_limited_login(fallback);
    let onto_reserve = Decision::Swap {
        to: name("reserve"),
        reason: Reason::CreditFallback,
    };
    assert_eq!(m.decision, onto_reserve, "{:?}", m.fresh_lines);
}

/// The control of
/// [`a_candidate_left_unread_at_the_time_limit_leaves_the_credit_fallback_to_be_taken`]:
/// with no credit fallback named, the gate ends in an ALERT and the host
/// stays on the login with no room.
#[test]
fn with_no_credit_fallback_a_candidate_left_unread_at_the_time_limit_leaves_the_host_staying() {
    let m = time_limited_off_a_limited_login(|_| {});
    assert_eq!(m.decision, Decision::Alert, "{:?}", m.fresh_lines);
}

/// The cycle records a target taken unconfirmed as read nothing, so no
/// room is claimed for it; every other reading is recorded as it is.
#[test]
fn an_unconfirmed_target_is_recorded_as_read_nothing() {
    let why = Unconfirmed::Unknown {
        label: ProbeLabel::Http429,
        age: 600,
    };
    let seen = Seen {
        unconfirmed: Some((name("rr"), why)),
        ..Seen::default()
    };
    let others = vec![
        (name("rr"), rd(21.0, 30.0, None).reading),
        (name("bb"), rd(30.0, 30.0, None).reading),
    ];
    let recorded = seen.recorded(&others);
    assert_eq!(recorded[0], (name("rr"), Reading::Failed));
    assert_eq!(recorded[1], others[1]);
}
