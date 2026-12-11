//! Issue #3706: a stop on one model's limit resumes only onto a login with
//! room for that model. The swap record lists, in `no_room_models`, each
//! model the new login has no room for: a week for that model at or above
//! `--week-at`, or a step's record of that model's limit. The hook reads
//! the field and nothing else; which of the two put a model there is the
//! rotator's concern. Uses the event-scripted fake; no timers.
use super::*;
use amplihack_hooks::limit_resume::decide::stop_model;
use amplihack_utils::limit_model::LimitModel;
use amplihack_utils::rotator_status::swap_record::parse_swap;

const FABLE_STOP: &str = "You've hit your Fable limit · resets 5pm (UTC)";

/// A fresh swap whose new login has no room for these models.
fn listing(seq: u64, models: &[&str]) -> SwapRecord {
    SwapRecord {
        no_room_models: models.iter().map(|m| (*m).to_string()).collect(),
        ..fresh(seq)
    }
}

#[test]
fn a_fable_stop_is_not_resumed_onto_a_login_without_fable_room() {
    // The first new login's Fable week is full; the second has Fable room.
    let mut d = Fake::with_pane()
        .then(Act::Swap(listing(2, &["Fable"])))
        .then(Act::Swap(listing(3, &[])));
    let out = run_with(&limit_input("s", FABLE_STOP), &mut d);
    assert_eq!(out, Outcome::ResumedKeys);
    assert_eq!(d.outcomes(), [Outcome::SwapNoRoom, Outcome::ResumedKeys]);
    assert_eq!(d.last_log().swap_seq, Some(3));
}

#[test]
fn a_fable_stop_is_not_resumed_onto_a_login_with_a_fable_record() {
    // A step recorded the new login's Fable limit: the field reads the same,
    // so the hook waits, and the next swap with Fable room resumes.
    let mut d = Fake::with_pane()
        .then(Act::Swap(listing(2, &["Fable", "Opus"])))
        .then(Act::Swap(listing(3, &["Opus"])));
    let out = run_with(&limit_input("s", FABLE_STOP), &mut d);
    assert_eq!(out, Outcome::ResumedKeys);
    assert_eq!(d.outcomes(), [Outcome::SwapNoRoom, Outcome::ResumedKeys]);
    assert_eq!(d.last_log().swap_seq, Some(3));
}

#[test]
fn a_fable_stop_is_resumed_onto_a_login_with_fable_room() {
    let mut d = Fake::with_pane().then(Act::Swap(listing(2, &["Opus"])));
    assert_eq!(
        run_with(&limit_input("s", FABLE_STOP), &mut d),
        Outcome::ResumedKeys
    );
    assert_eq!(d.outcomes(), [Outcome::ResumedKeys]);
}

#[test]
fn a_fable_stop_named_only_in_the_details_is_read_the_same() {
    let mut d = Fake::with_pane()
        .then(Act::Swap(listing(2, &["Fable"])))
        .then(Act::Swap(listing(3, &[])));
    let stop = input(json!({
        "hook_event_name": "StopFailure",
        "session_id": "s",
        "error": "rate_limit",
        "error_details": FABLE_STOP,
    }));
    assert_eq!(run_with(&stop, &mut d), Outcome::ResumedKeys);
    assert_eq!(d.outcomes(), [Outcome::SwapNoRoom, Outcome::ResumedKeys]);
}

#[test]
fn a_session_limit_stop_is_resumed_as_today() {
    // The listed model is not the one the session stopped on.
    for msg in [
        "You've hit your session limit",
        "You've hit your weekly limit",
    ] {
        let mut d = Fake::with_pane().then(Act::Swap(listing(2, &["Fable"])));
        assert_eq!(
            run_with(&limit_input("s", msg), &mut d),
            Outcome::ResumedKeys,
            "{msg}"
        );
    }
}

#[test]
fn a_record_without_the_field_is_judged_as_today() {
    // A record from an older rotator has no `no_room_models`: it parses to
    // an empty list, and a Fable stop resumes onto it as before.
    let mut v = serde_json::to_value(fresh(2)).unwrap();
    assert!(
        v.get("no_room_models").is_none(),
        "an empty list is not written"
    );
    v.as_object_mut().unwrap().remove("no_room_models");
    let r = parse_swap(&serde_json::to_vec(&v).unwrap(), START + 600).unwrap();
    assert!(r.no_room_models.is_empty());
    let mut d = Fake::with_pane().then(Act::Swap(r));
    assert_eq!(
        run_with(&limit_input("s", FABLE_STOP), &mut d),
        Outcome::ResumedKeys
    );
}

#[test]
fn a_full_session_or_week_is_no_room_whatever_the_model() {
    let mut d = Fake::with_pane()
        .then(Act::Swap(SwapRecord {
            no_room_models: Vec::new(),
            rotator_plan_move: false,
            ..record_at(2, 600, 100, 40)
        }))
        .then(Act::Swap(listing(3, &[])));
    assert_eq!(
        run_with(&limit_input("s", FABLE_STOP), &mut d),
        Outcome::ResumedKeys
    );
    assert_eq!(d.outcomes(), [Outcome::SwapNoRoom, Outcome::ResumedKeys]);
}

#[test]
fn the_stop_model_is_read_from_the_message_first_then_the_details() {
    let opus = "You've hit your Opus limit · resets 5pm (UTC)";
    assert_eq!(stop_model(Some(FABLE_STOP), None), Some(LimitModel::Fable));
    assert_eq!(stop_model(None, Some(FABLE_STOP)), Some(LimitModel::Fable));
    assert_eq!(
        stop_model(Some(opus), Some(FABLE_STOP)),
        Some(LimitModel::Opus)
    );
    assert_eq!(
        stop_model(Some("You've hit your session limit"), Some(FABLE_STOP)),
        Some(LimitModel::Fable)
    );
    assert_eq!(
        stop_model(Some("You've hit your session limit"), None),
        None
    );
    assert_eq!(stop_model(None, None), None);
}
