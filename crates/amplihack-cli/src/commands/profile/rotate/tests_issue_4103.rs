//! Issue #4103, on the fixture of `tests_issue_4026.rs` (its parent module):
//! `alder` ranks first with 78% of room and `birch` second with 77%. The
//! first confirming read is `alder`'s, and it may put `birch` first.
//! `alder` is then taken on that read when it still qualifies.

use super::*;

thread_local! {
    /// The session `alder` shows when it is read again, and its Fable week.
    static ALDER: Cell<(f64, f64)> = const { Cell::new((0.0, 0.0)) };
    /// The logins the cycle read again, in order.
    static REREAD: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Runs one watch cycle with the live login at `live`. `alder`'s confirming
/// read shows its session at `alder.0`% and its `/usage` text its Fable week
/// at `alder.1`%. `then` is live after the cycle, which made one confirming
/// read, `alder`'s, and ran the text of the logins `asked`.
fn check(s: Settings, live: Probed, alder: (f64, f64), then: &str, asked: &[&str]) {
    let f = fleet(&["alder", "birch"], &[]);
    ALDER.with(|a| a.set(alder));
    REREAD.with(|r| r.borrow_mut().clear());
    ASKED.with(|a| a.borrow_mut().clear());
    let table = [
        ("alder", rd(22.0, 3.0, None)),
        ("birch", rd(3.0, 23.0, None)),
    ];
    run_tuned(&f, s, live, &table, &[], Mode::Watch, &|ctx| {
        ctx.reread = Some(|_, who, _| {
            REREAD.with(|r| r.borrow_mut().push(who.to_string()));
            let p = match who.as_str() {
                "alder" => rd(ALDER.with(Cell::get).0, 3.0, None),
                _ => rd(3.0, 23.0, None),
            };
            (p, None)
        });
        ctx.model_read = Some(|_, who, _| {
            ASKED.with(|a| a.borrow_mut().push(who.to_string()));
            let (session, model) = ALDER.with(Cell::get);
            Some(with_model(session, 3.0, model))
        });
    });
    let log = f.log();
    assert_eq!(REREAD.with(|r| r.borrow().clone()), ["alder"], "{log}");
    assert_eq!(ASKED.with(|a| a.borrow().clone()), asked, "{log}");
    assert!(f.live_is(then), "{then}: {log}");
}

/// A live login that has to be left: 2% of its session remains.
fn due() -> Probed {
    with_model(98.0, 50.0, 50.0)
}

/// `alder` reads at 24%, so `birch` ranks first, unread. The host moves to
/// `alder`, also when it names no model.
#[test]
fn the_login_the_read_confirmed_is_taken_when_another_then_ranks_first() {
    check(settings(), due(), (24.0, 10.0), "alder", &["alder"]);
    check(reporter_deployed(), due(), (24.0, 10.0), "alder", &[]);
}

/// `alder` reads at 97%, which is not the room a swap needs.
#[test]
fn a_confirmed_login_without_the_room_a_swap_needs_is_not_taken() {
    check(
        settings(),
        with_model(94.0, 98.0, 50.0),
        (97.0, 10.0),
        "work",
        &[],
    );
}

/// `alder`'s text shows its Fable week as spent, and `birch` gets no read.
#[test]
fn a_confirmed_login_whose_named_model_is_spent_is_not_taken() {
    check(settings(), due(), (24.0, 99.0), "work", &["alder"]);
}

/// `alder` reads as it was measured, so it stays first.
#[test]
fn a_first_choice_that_stays_first_is_taken_on_its_one_read() {
    check(settings(), due(), (22.0, 10.0), "alder", &["alder"]);
}

/// The live login has 40% of room, so the move to `alder` is only an
/// improvement. It is not made once `birch` ranks first.
#[test]
fn a_move_that_is_only_an_improvement_is_not_made_when_the_order_changes() {
    let live = with_model(60.0, 50.0, 50.0);
    check(settings(), live, (24.0, 10.0), "work", &[]);
}

/// Run the gate with two candidates. `first` can seed the watch before the read.
fn confirm_first(s: Settings, session: f64, first: impl Fn(&mut Ctx) -> Probed, then: &str) {
    thread_local! {
        static FIRST: Cell<Option<Probed>> = const { Cell::new(None) };
    }
    let f = fleet(&["alder", "birch"], &[]);
    REREAD.with(|r| r.borrow_mut().clear());
    let table = [("alder", rd(10., 10., None)), ("birch", rd(20., 20., None))];
    // The week alone makes the swap due below the session threshold.
    let live = rd(session, 98., Some(clock() - 1));
    run_tuned(&f, s, live, &table, &[], Mode::Watch, &|ctx| {
        FIRST.with(|p| p.set(Some(first(ctx))));
        ctx.reread = Some(|_, who, _| {
            REREAD.with(|r| r.borrow_mut().push(who.to_string()));
            let p = match who.as_str() {
                "alder" => FIRST.with(Cell::take).unwrap(),
                "birch" => rd(20., 20., None),
                _ => panic!("unexpected confirmation of {who}"),
            };
            (p, None)
        });
    });
    let reads = REREAD.with(|r| r.borrow().clone());
    let expected = if then == "birch" {
        &["alder", "birch"][..]
    } else {
        &["alder"][..]
    };
    assert_eq!(reads, expected, "live {session}%: {}", f.log());
    assert!(f.live_is(then), "{}", f.log());
}

#[test]
fn a_full_confirmation_leaves_the_next_read_only_at_the_live_session_threshold() {
    use crate::commands::profile::rotate::tests_issue_1870::exh;

    for (session, then) in [(94., "work"), (97., "birch"), (95., "birch")] {
        confirm_first(reporter_deployed(), session, |_| exh(100., 10.), then);
    }
}

#[test]
fn a_full_named_model_week_leaves_the_next_candidate_its_read() {
    // At 90% the named week alone rejects alder. Its remaining ten
    // points clear the relief margin and its week is below the ceiling.
    let s = Settings {
        week_at: 90,
        ..settings()
    };
    confirm_first(s, 97., |_| with_model(10., 10., 90.), "birch");
}

#[test]
fn a_stale_full_answer_spends_the_confirmation() {
    confirm_first(
        reporter_deployed(),
        97.,
        |_| rd(97., 10., Some(clock() - 2)),
        "work",
    );
}

#[test]
fn a_fresh_but_superseded_full_answer_spends_the_confirmation() {
    confirm_first(
        reporter_deployed(),
        97.,
        |ctx| {
            // The answer is as recent as the live reading, but the watch
            // already holds a newer reading for this candidate.
            let held = (unread(), vec![(name("alder"), rd(10., 10., None))]);
            ctx.stored.keep(None, Some(&held), clock());
            rd(97., 10., Some(clock() - 1))
        },
        "work",
    );
}
