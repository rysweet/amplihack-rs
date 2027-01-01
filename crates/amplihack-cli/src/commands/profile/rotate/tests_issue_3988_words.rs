//! Issue #3988, points 7 and 8: the credit link's status and log lines,
//! the reason logged when the link route cannot be taken, and the reference
//! that documents them word for word.

use super::credit_link::{self, At};
use super::credit_link_back::{not_acted_line, put_back_line};
use super::credit_link_move::{DIFFERENT_FILE_SYSTEMS, NO_EXCHANGE};
use super::credit_link_renew::{failed_line, renewed_line};
use super::credit_link_words::{after_swap, ended, linked, not_used, standing, status_line};
use crate::commands::profile::auto_switch::kit::{FakeExchange, Liveness, State};
use crate::commands::profile::rotate::cycle::Ctx;
use crate::commands::profile::rotate::identify::Skip;
use crate::commands::profile::rotate::observe::snapshot;
use crate::commands::profile::rotate::prelude::locked_prelude;
use crate::commands::profile::rotate::settings::{self, CreditFallback};
use crate::commands::profile::rotate::swap::{Source, swap};
use crate::commands::profile::rotate::tests_swap::{Env, NOW, env, n};
use std::collections::BTreeSet;
use std::fs;

const REFERENCE: &str = include_str!("../../../../../../docs/reference/profile-command.md");

fn link_in(e: &Env) {
    let out = swap(
        &e.store,
        &e.rs,
        &e.home,
        Source::Profile(n("work")),
        &n("spare"),
        NOW,
    );
    assert_eq!(out.unwrap(), n("work"));
}

/// A context whose scan sees a session on `spare`, the named fallback.
fn ctx(e: &Env, exchange_supported: bool) -> Ctx {
    let s = settings::resolve(&super::super::TuneFlags::default(), None, &|_| None).unwrap();
    let mut ctx = Ctx::new(e.store.clone(), e.home.clone(), s);
    ctx.settings.credit_fallback = CreditFallback::of("spare");
    ctx.scan = |_| Liveness::Known(BTreeSet::from(["spare".to_string()]));
    ctx.exchange = if exchange_supported {
        FakeExchange::working()
    } else {
        FakeExchange::absent()
    };
    ctx
}

#[test]
fn docs_every_credit_link_line_is_in_the_reference_word_for_word() {
    let p = "<name>";
    let lines = [
        linked(p),
        ended(p),
        not_used(p, "<reason>"),
        put_back_line(p),
        not_acted_line(p),
        renewed_line(p),
        failed_line(p, "<reason>"),
        format!("credit link: {p} folder holds a newer sign-in; put back at the next cycle"),
        super::credit_link_guard::stale_line(p),
        super::credit_link_guard::unverified_line(p, "<cause>"),
        super::credit_link_guard::removed_line(p, "<why>"),
        // Issue #4007: a replaced link's status lines.
        super::credit_link_words::replaced(p),
        super::credit_link_words::replaced_needs_rotator(p),
        super::credit_link_words::replaced_waits(p),
    ];
    for line in lines {
        assert!(
            REFERENCE.contains(&line),
            "missing from the reference: {line}"
        );
    }
    for reason in [DIFFERENT_FILE_SYSTEMS, NO_EXCHANGE] {
        let line = not_used(p, reason);
        assert!(
            REFERENCE.contains(&line),
            "missing from the reference: {line}"
        );
    }
    assert!(REFERENCE.contains("#### The credit link"));
    assert!(REFERENCE.contains("| `credit link` |"), "status table row");
}

#[test]
fn a_move_in_logs_the_link_and_a_move_away_logs_its_end() {
    let e = env();
    assert_eq!(standing(&e.rs), None);
    link_in(&e);
    assert_eq!(standing(&e.rs).as_deref(), Some("spare"));
    assert_eq!(
        after_swap(&e.rs, None, &n("spare")),
        vec!["credit link: spare folder links to the host sign-in".to_string()]
    );
    let before = standing(&e.rs);
    let out = swap(
        &e.store,
        &e.rs,
        &e.home,
        Source::Profile(n("spare")),
        &n("work"),
        NOW + 60,
    );
    assert_eq!(out.unwrap(), n("spare"));
    assert_eq!(
        after_swap(&e.rs, before, &n("work")),
        vec![
            "credit link: ended for spare".to_string(),
            "credit link: work folder links to the host sign-in".to_string(),
        ]
    );
}

#[test]
fn a_swap_by_the_exchange_logs_no_credit_link_line() {
    let e = env();
    super::credit_link_move::EXCHANGE.with(|c| c.set(true));
    let out = swap(
        &e.store,
        &e.rs,
        &e.home,
        Source::Profile(n("work")),
        &n("spare"),
        NOW,
    );
    super::credit_link_move::EXCHANGE.with(|c| c.set(false));
    assert_eq!(out.unwrap(), n("work"));
    assert!(after_swap(&e.rs, None, &n("spare")).is_empty());
}

#[test]
fn status_shows_the_record_and_what_stands_at_its_path() {
    let e = env();
    assert_eq!(status_line(&e.rs), None, "no record, no line");
    link_in(&e);
    assert_eq!(
        status_line(&e.rs).unwrap(),
        "credit link: spare folder links to the host sign-in"
    );
    // A rename write on the profile's side leaves a plain file there.
    let p = e.slot("spare");
    let tmp = p.with_file_name(".credentials.json.tmp.7");
    fs::write(&tmp, "{}").unwrap();
    fs::rename(&tmp, &p).unwrap();
    assert_eq!(credit_link::load(&e.rs).unwrap().unwrap().at(), At::Plain);
    assert_eq!(
        status_line(&e.rs).unwrap(),
        "credit link: spare folder holds a newer sign-in; put back at the next cycle"
    );
    fs::remove_file(&p).unwrap();
    assert_eq!(status_line(&e.rs).unwrap(), not_acted_line("spare"));
    fs::write(e.rs.dir.join(credit_link::RECORD), "not json").unwrap();
    assert!(
        status_line(&e.rs)
            .unwrap()
            .starts_with("credit link: record unreadable ("),
    );
}

/// Point 8: without the atomic exchange a profile a session runs on is
/// skipped as `link not possible`, and the snapshot carries the reason.
#[test]
fn without_the_exchange_the_fallback_keeps_its_skip_with_the_reason() {
    let e = env();
    let ctx = ctx(&e, false);
    let state = State::new(ctx.store.root()).unwrap();
    let snap = snapshot(&ctx, &state).unwrap();
    assert!(!snap.candidates.contains(&n("spare")));
    assert!(snap.skips.contains(&(n("spare"), Skip::NoLink)));
    assert_eq!(snap.link_unavailable, Some(NO_EXCHANGE));
}

#[test]
fn with_the_exchange_the_fallback_is_a_candidate_for_the_link() {
    let e = env();
    let ctx = ctx(&e, true);
    let state = State::new(ctx.store.root()).unwrap();
    let snap = snapshot(&ctx, &state).unwrap();
    assert!(snap.candidates.contains(&n("spare")));
    assert_eq!(snap.link_unavailable, None);
}

#[test]
fn the_cycle_logs_why_the_link_route_is_not_used() {
    let e = env();
    let mut ctx = ctx(&e, false);
    let (_out, _prelude) = locked_prelude(&mut ctx, false, false).unwrap();
    let log = fs::read_to_string(&e.rs.log).unwrap_or_default();
    let skip = log.find("skip: spare (link not possible)").expect(&log);
    let why = log
        .find("credit link: not used for spare: atomic exchange not supported")
        .expect(&log);
    assert!(skip < why, "{log}");
}
