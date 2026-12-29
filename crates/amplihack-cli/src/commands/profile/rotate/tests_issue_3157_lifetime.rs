//! Issue #3157, ruling 12 and the round 11 rulings: the record of each
//! rotator's live login in the lifetime preference (`prefer`) and the
//! lifetime ranking (`by_lifetime`) of `target_lifetime.rs`. Wired from
//! there. Pure: no file, clock or reader is used.
//!
//! A login live in another rotator goes after the others only while a login
//! live in none has room in the ranking's meaning (`Measured::with_room`):
//! model room and a session below `--session-at`.

use super::{by_lifetime, prefer};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::reporter;
use crate::commands::profile::rotate::decide::{Measured, Probed, target};
use crate::commands::profile::rotate::tests_issue_1870::rd;
use crate::commands::profile::usage_parse::UsageWindow;

fn n(s: &str) -> ProfileName {
    ProfileName::parse(s).unwrap()
}

fn login(name: &str, p: &Probed, elsewhere: bool) -> Measured {
    let mut m = Measured::new(n(name), p);
    m.live_elsewhere = elsewhere;
    m
}

/// A login with room but with one model's week at 95%, above `--week-at`
/// (90 in `reporter`), so it has no model room.
fn no_model_room() -> Probed {
    let mut p = rd(10.0, 20.0, None);
    p.windows.week_models = vec![UsageWindow {
        label: "Fable".into(),
        used_percentage: 95.0,
        resets_text: None,
        resets_at: None,
        observed_at: None,
    }];
    p
}

/// `aa` is live elsewhere, with more room and the later sign-in end.
fn aa_ends_later(who: &ProfileName) -> Option<i64> {
    (who.as_str() == "aa").then_some(10_000)
}

fn names(v: &[ProfileName]) -> Vec<&str> {
    v.iter().map(ProfileName::as_str).collect()
}

/// `aa` has more room and the later end, but another rotator records it as
/// live and `bb`, live in none, has room: the preference keeps `bb` only.
#[test]
fn prefer_leaves_out_a_login_live_elsewhere_with_more_room() {
    let s = reporter();
    let candidates = [
        login("aa", &rd(10.0, 20.0, None), true),
        login("bb", &rd(50.0, 40.0, None), false),
    ];
    let mut pool = vec![n("aa"), n("bb")];
    prefer(&s, &candidates, &mut pool, aa_ends_later);
    assert_eq!(names(&pool), ["bb"]);
}

/// `bb` is live in no other rotator but has no model room, so no login live
/// in none has room: the preference keeps `aa`, as `target::order` ranks it
/// first.
#[test]
fn prefer_keeps_a_login_live_elsewhere_when_the_others_have_no_model_room() {
    let s = reporter();
    let candidates = [
        login("aa", &rd(10.0, 20.0, None), true),
        login("bb", &no_model_room(), false),
    ];
    let mut pool = vec![n("aa"), n("bb")];
    prefer(&s, &candidates, &mut pool, |_| None);
    assert_eq!(names(&pool), ["aa", "bb"]);
    let ranked = target::ranked(&s, &candidates, 0, 0);
    assert_eq!(ranked.first().map(|(n, _)| n.as_str()), Some("aa"));
}

fn lifetime_order(candidates: &[Measured], end: fn(&ProfileName) -> Option<i64>) -> Vec<&str> {
    let s = reporter();
    let mut ranked = target::ranked(&s, candidates, 0, 0);
    by_lifetime(&s, candidates, &mut ranked, end);
    ranked.into_iter().map(|(n, _)| n.as_str()).collect()
}

/// The sign-in-end ranking puts `bb`, with less room, ahead of `aa`, live
/// elsewhere with more room and the later end.
#[test]
fn the_lifetime_ranking_puts_a_login_live_elsewhere_after_one_with_less_room() {
    let candidates = [
        login("aa", &rd(10.0, 20.0, None), true),
        login("bb", &rd(50.0, 40.0, None), false),
    ];
    assert_eq!(lifetime_order(&candidates, aa_ends_later), ["bb", "aa"]);
}

/// With `bb` out of model room, `aa` keeps its place ahead of it.
#[test]
fn the_lifetime_ranking_keeps_a_login_live_elsewhere_first_when_the_others_have_no_room() {
    let candidates = [
        login("aa", &rd(10.0, 20.0, None), true),
        login("bb", &no_model_room(), false),
    ];
    assert_eq!(lifetime_order(&candidates, |_| None), ["aa", "bb"]);
}
