//! Configured-model entry limits use ordinary records, even on credits.
//! Reuse the private HOME, profile root and fake Claude of #3818, but run
//! the installed recurring checks during measurement as production does.

use super::*;
use crate::commands::profile::rotate::decide::target_seen::Extra;
use crate::commands::profile::rotate::ledger::{MAX_BLOCK_SECS, OverflowBlock};
use crate::commands::profile::rotate::observe::decide_with;
use crate::commands::profile::rotate::spend_blocks::{call_check, model_check};

fn measure_with_checks(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let (live, table) = TABLE.with(|t| t.borrow().clone()).expect("readings");
    let calls = call_check::for_cycle(ctx, snap);
    let extra = Extra {
        accepted: calls.accepted,
        model_accepted: calls.models,
        ..Extra::default()
    };
    decide_with(ctx, snap, live, probes_for(snap, &table), clock(), &extra)
}

fn install_checks(ctx: &mut Ctx) {
    ctx.measure = Some(measure_with_checks);
    ctx.call_check = Some(call_check::check);
    ctx.model_check = Some(model_check::check);
}

fn targets() -> Vec<(&'static str, Probed)> {
    vec![
        ("spare", live_out()),
        ("work", live_out()),
        ("credit", read(0.0, 0.0, &[])),
        ("reserve", read(0.0, 0.0, &[])),
    ]
}

#[test]
fn a_credit_entry_limit_is_model_only_without_recurring_calls_and_allows_opus() {
    exercise(
        &["credit", "reserve", "sentinel"],
        &[Fable],
        false,
        |f, ctx, dir| {
            f.mark_overflow("credit");
            f.mark_overflow("reserve");
            install_checks(ctx);
            answers(dir, "credit", "limit");
            let table = targets();
            // The limit excludes credit from the next decision and the
            // revalidation under the lock, so reserve is entered instead.
            assert_eq!(
                cycle(ctx, live_out(), &table, Mode::Watch),
                CycleOutcome::Swapped
            );
            assert!(f.live_is("reserve"), "{}", f.log());
            let l = f.e.rs.load_ledger().unwrap().unwrap();
            assert_eq!(l.model_limits.len(), 1);
            assert!(l.overflow_blocked.is_empty());
            let rec = record(f, "credit", Fable).unwrap();
            assert!(!rec.credit);
            assert_eq!(rec.until, rec.at + 7 * DAY);
            assert!(
                !f.log().lines().any(|line| line.contains("ALERT")),
                "{}",
                f.log()
            );
            let first = calls(dir);
            assert_eq!(first.len(), 2, "{first:?}");
            assert_eq!(first[0].0, "credit");
            assert!(first[0].1.ends_with("--model fable"));
            assert_eq!(first[1].0, "reserve");
            assert!(first[1].1.ends_with("--model fable"));

            // A separate step-created credit record proves the installed
            // recurring path actually runs. Its declined checks leave it intact.
            f.mark_overflow("sentinel");
            let control = ModelLimit {
                at: clock(),
                until: clock() + 10 * DAY,
                stated: true,
                credit: true,
            };
            let mut l = f.e.rs.load_ledger().unwrap().unwrap();
            assert!(
                model_limit::insert(
                    &mut l,
                    &name("sentinel"),
                    LimitModel::Sonnet,
                    control,
                    clock()
                )
                .unwrap()
            );
            let block = OverflowBlock::spend_limit_until(clock(), clock() + DAY);
            l.overflow_blocked.insert("spare".into(), block.clone());
            f.e.rs.save_ledger(&l).unwrap();
            answers(dir, "sentinel", "limit");
            std::fs::write(dir.join("calls"), "").unwrap();
            for _ in 0..2 {
                cycle(ctx, read(20.0, 20.0, &[]), &table, Mode::Watch);
                assert!(f.live_is("reserve"));
                assert_eq!(record(f, "credit", Fable), Some(rec));
            }
            let later = calls(dir);
            assert_eq!(later.len(), 2, "{later:?}");
            assert!(
                later
                    .iter()
                    .all(|(who, args)| who == "sentinel" && args.ends_with("--model sonnet")),
                "{later:?}"
            );
            let l = f.e.rs.load_ledger().unwrap().unwrap();
            assert_eq!(
                l.model_limits.get("sentinel", LimitModel::Sonnet),
                Some(&control)
            );
            assert_eq!(l.overflow_blocked.get("spare"), Some(&block));
            assert!(!l.overflow_blocked.contains_key("credit"));

            // A due move still cannot call or enter credit on Fable while
            // its record stands, even though it is the first credit candidate.
            std::fs::write(dir.join("calls"), "").unwrap();
            cycle(ctx, live_out(), &table, Mode::Watch);
            assert!(!f.live_is("credit"), "{}", f.log());
            let due = calls(dir);
            assert!(due.iter().all(|(who, _)| who != "credit"), "{due:?}");
            assert_eq!(record(f, "credit", Fable), Some(rec));

            // The same newly written Fable record cannot prevent Opus entry.
            ctx.settings.models = HostModels::of(&[Opus]);
            answers(dir, "credit", "accept");
            std::fs::write(dir.join("calls"), "").unwrap();
            assert_eq!(
                cycle(ctx, live_out(), &table, Mode::Watch),
                CycleOutcome::Swapped
            );
            assert!(f.live_is("credit"), "{}", f.log());
            let opus = calls(dir);
            let on_credit: Vec<_> = opus.iter().filter(|(who, _)| who == "credit").collect();
            assert_eq!(on_credit.len(), 1, "{opus:?}");
            assert!(on_credit[0].1.ends_with("--model opus"));
            assert_eq!(record(f, "credit", Fable), Some(rec));
        },
    );
}

#[test]
fn entry_records_use_the_earlier_future_reset_or_seven_days() {
    exercise(&["credit"], &[Fable], false, |f, ctx, _| {
        f.mark_overflow("credit");
        let at = clock();
        for (reset, until, stated) in [
            (Some(at + DAY), at + DAY, true),
            (Some(at + 10 * DAY), at + 7 * DAY, true),
            (None, at + 7 * DAY, false),
            (Some(at), at + 7 * DAY, false),
            (Some(at - 1), at + 7 * DAY, false),
            (Some(-1), at + 7 * DAY, false),
            (Some(at + MAX_BLOCK_SECS + 1), at + 7 * DAY, false),
            (Some(i64::MAX), at + 7 * DAY, false),
        ] {
            let mut l = f.e.rs.load_ledger().unwrap().unwrap();
            l.model_limits = model_limit::ModelLimits::default();
            f.e.rs.save_ledger(&l).unwrap();
            assert_eq!(
                model_entry::record(ctx, &name("credit"), Fable, reset, at),
                Ok(until)
            );
            let rec = record(f, "credit", Fable).unwrap();
            assert_eq!(
                rec,
                ModelLimit {
                    at,
                    until,
                    stated,
                    credit: false
                }
            );
            assert!(!rec.stands(Fable, at - 1, &[]));
            assert!(rec.stands(Fable, at, &[]));
            assert!(rec.stands(Fable, until - 1, &[]));
            assert!(!rec.stands(Fable, until, &[]));
        }
    });
}

#[test]
fn unscoped_credit_entry_keeps_whole_login_handling() {
    // No setting, an existing model week, or a failed model call all reach
    // the ordinary unscoped credit check. Fake Claude supplies its limit.
    for (models, weeks, answer, count) in [
        (&[][..], &[][..], "limit", 1),
        (&[Fable][..], &[("Fable", 20.0)][..], "limit", 1),
        (&[Fable][..], &[][..], "fail-model", 2),
    ] {
        exercise(&["credit", "reserve"], models, false, |f, ctx, dir| {
            f.mark_overflow("credit");
            f.mark_overflow("reserve");
            install_checks(ctx);
            answers(dir, "credit", answer);
            let mut table = targets();
            table
                .iter_mut()
                .find(|(who, _)| *who == "credit")
                .unwrap()
                .1 = read(0.0, 0.0, weeks);
            assert_eq!(
                cycle(ctx, live_out(), &table, Mode::Watch),
                CycleOutcome::Swapped
            );
            assert!(f.live_is("reserve"), "{}", f.log());
            assert!(blocked(f, "credit"));
            assert!(
                f.log().lines().any(|line| line.contains("ALERT")),
                "{}",
                f.log()
            );
            assert_eq!(record(f, "credit", Fable), None);
            let got = calls(dir);
            let on_credit: Vec<_> = got.iter().filter(|(who, _)| who == "credit").collect();
            assert_eq!(on_credit.len(), count, "{got:?}");
            assert!(!on_credit.last().unwrap().1.contains("--model"));
            if count == 2 {
                assert!(on_credit[0].1.ends_with("--model fable"));
            }
        });
    }
}
