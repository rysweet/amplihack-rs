//! Usage and status share display evidence without granting swap authority.
use super::super::needs_sign_in::Login;
use super::super::sign_in_end::status_lines;
use super::super::tests_swap::{Env, env, n, private};
use crate::commands::profile::sign_in_end::Claude;
use crate::commands::profile::tests_sign_in_end::StandIn;
use crate::commands::profile::tests_usage_cmd::row;
use crate::commands::profile::usage_cmd::{
    ApiKeys, ErrorReason, Row, read_sign_in_ends, render_json, render_table, sign_in_end_block,
};
use crate::commands::profile::usage_direct::reason;
use crate::commands::profile::usage_parse::{UsageReport, UsageState};

pub(super) fn rows(e: &Env, claude: &Claude) -> Vec<Row> {
    let ledger = e.rs.load_ledger().unwrap().unwrap();
    let keys = ApiKeys::load(&e.store, Some(&e.home), &[n("work"), n("spare")]);
    let mut rows: Vec<Row> = ["work", "spare"]
        .into_iter()
        .map(|name| {
            let mut r = row(name, UsageReport::empty(UsageState::Ok));
            r.live_in = ledger.live.as_deref() == Some(name);
            r.api_key = keys.names.contains(&n(name));
            r
        })
        .collect();
    read_sign_in_ends(&e.store, Some(&e.home), &mut rows, 2, claude);
    rows
}

pub(super) fn status(e: &Env) -> String {
    let ledger = e.rs.load_ledger().unwrap().unwrap();
    status_lines(
        &e.store,
        Some(&e.home),
        ledger.live.as_deref(),
        Claude::CacheOnly,
    )
    .join("\n")
}

pub(super) fn assert_ended(rows: &[Row], who: &str) {
    let json: serde_json::Value = serde_json::from_str(&render_json(rows)).unwrap();
    let found = json
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["profile"] == who)
        .unwrap();
    assert_eq!(found["state"], "sign-in ended");
    assert!(
        render_table(rows)
            .lines()
            .any(|l| l.starts_with(who) && l.contains("sign-in ended"))
    );
    assert!(
        sign_in_end_block(rows)
            .lines()
            .any(|l| l.contains(who) && l.contains("sign-in ended"))
    );
    assert_eq!(
        rows.iter().find(|r| r.profile == who).unwrap().report.state,
        UsageState::Ok,
        "display evidence must not rewrite the usage report"
    );
}

#[test]
fn issue_3808_status_retained_tokenless_live_login_uses_swap_evidence() {
    let e = env();
    e.swap().unwrap();
    private(&e.live(), "{}");
    assert_ended(&rows(&e, &Claude::CacheOnly), "spare");
    assert!(status(&e).contains("spare unknown (sign-in ended)"));

    // Replacement breaks the swap proof, leaving ordinary API-key detection.
    std::fs::rename(e.live(), e.home.join("old-fixture-login")).unwrap();
    private(&e.live(), "{}");
    let shown = rows(&e, &Claude::CacheOnly);
    assert!(shown[1].api_key);
    assert!(!shown[1].sign_in_ended);
    assert!(!status(&e).contains("sign-in ended"));
}

#[test]
fn issue_3808_status_elapsed_end_is_visible_even_when_usage_answers() {
    let (e, s) = (env(), StandIn::new());
    s.answer("live", "2001-01-01T00:00:00Z");
    s.answer("spare", "2036-12-13T09:00:00Z");
    let shown = rows(&e, &s.claude());
    assert_ended(&shown, "work");
    let status = status(&e);
    assert!(
        status.contains("work 2001-01-01T00:00:00Z (sign-in ended)"),
        "{status}"
    );
    assert!(
        !status
            .lines()
            .find(|l| l.contains("spare"))
            .unwrap()
            .contains("sign-in ended")
    );
    assert!(
        e.rs.load_ledger()
            .unwrap()
            .unwrap()
            .needs_sign_in
            .is_empty(),
        "an elapsed reported end never grants recovery authority"
    );
    assert_eq!(
        (s.count("live"), s.count("spare")),
        (1, 1),
        "status starts nothing"
    );
}

#[test]
fn issue_3808_status_missing_tokens_and_preserved_login_marker_are_ended() {
    for missing in [false, true] {
        let e = env();
        if missing {
            private(&e.slot("spare"), r#"{"claudeAiOauth":{}}"#);
        } else {
            let mut ledger = e.rs.load_ledger().unwrap().unwrap();
            ledger
                .needs_sign_in
                .insert("spare".into(), Login::at(&e.root.join("spare")).unwrap());
            e.rs.save_ledger(&ledger).unwrap();
        }
        assert_ended(&rows(&e, &Claude::CacheOnly), "spare");
        assert!(status(&e).contains("spare unknown (sign-in ended)"));
        private(
            &e.slot("spare"),
            r#"{"claudeAiOauth":{"accessToken":"replacement-fixture"}}"#,
        );
        let shown = rows(&e, &Claude::CacheOnly);
        assert!(
            !shown[1].sign_in_ended,
            "replacement supersedes affected login"
        );
        assert!(!status(&e).contains("sign-in ended"));
    }
}

#[test]
fn issue_3808_status_api_key_profiles_have_no_ended_oauth_sign_in() {
    for explicit in [false, true] {
        let (e, s) = (env(), StandIn::new());
        if explicit {
            private(
                &e.root.join(".auto-switch"),
                "enabled=off\nkind=work:platform,spare:platform\n",
            );
        } else {
            // The documented API-key fallback, in both live and parked files.
            private(&e.live(), "{}");
            private(&e.slot("spare"), "{}");
        }
        let lines = status_lines(&e.store, Some(&e.home), Some("work"), s.claude());
        assert_eq!(
            lines,
            ["sign-in ends: spare unknown", "sign-in ends: work unknown"]
        );
        assert_eq!((s.count("live"), s.count("spare")), (0, 0));
        let mut shown = vec![
            row("work", UsageReport::empty(UsageState::Ok)),
            row("spare", UsageReport::empty(UsageState::Ok)),
        ];
        for r in &mut shown {
            r.api_key = true;
        }
        read_sign_in_ends(&e.store, Some(&e.home), &mut shown, 2, &s.claude());
        assert!(shown.iter().all(|r| !r.sign_in_ended));
        assert!(!render_json(&shown).contains("sign-in ended"));
        assert!(!render_table(&shown).contains("sign-in ended"));
    }
}

#[test]
fn issue_3808_status_inconclusive_failures_and_exclusions_remain_distinct() {
    let e = env();
    for why in [
        reason::NO_TOKEN,
        reason::SIGN_IN_ENDED,
        reason::HTTP_401,
        reason::TIMEOUT,
    ] {
        let mut shown = rows(&e, &Claude::CacheOnly);
        shown[1].direct_failure = Some(why);
        read_sign_in_ends(&e.store, Some(&e.home), &mut shown, 2, &Claude::CacheOnly);
        assert_eq!(shown[1].sign_in_ended, reason::ended_login(why));
    }
    private(&e.slot("spare"), "{malformed");
    assert!(!rows(&e, &Claude::CacheOnly)[1].sign_in_ended);
    private(&e.slot("spare"), "{}");
    let mut shown = rows(&e, &Claude::CacheOnly);
    shown[1].error = Some(ErrorReason::Excluded);
    let json: serde_json::Value = serde_json::from_str(&render_json(&shown)).unwrap();
    assert_eq!(json[1]["state"], "excluded");
}

#[test]
fn issue_3808_display_observation_revalidates_the_file_and_adds_no_recovery_proof() {
    use super::super::needs_sign_in::record_ended;

    let e = env();
    let dir = e.home.join(".claude");
    let before = Login::at(&dir).unwrap();
    let original = e.rs.load_ledger().unwrap().unwrap();
    // A replacement between the read and recording cannot inherit the refusal.
    std::fs::rename(e.live(), e.home.join("retained-fixture")).unwrap();
    private(
        &e.live(),
        &std::fs::read_to_string(e.home.join("retained-fixture")).unwrap(),
    );
    record_ended(&e.rs, &dir, Some(before), Some(reason::SIGN_IN_ENDED)).unwrap();
    assert_eq!(e.rs.load_ledger().unwrap().unwrap(), original);
    for cause in [
        reason::HTTP_401,
        reason::TIMEOUT,
        reason::TRANSPORT,
        reason::NO_TOKEN,
    ] {
        record_ended(&e.rs, &dir, Login::at(&dir), Some(cause)).unwrap();
        assert_eq!(e.rs.load_ledger().unwrap().unwrap(), original);
    }
    record_ended(&e.rs, &dir, Login::at(&dir), Some(reason::SIGN_IN_ENDED)).unwrap();
    let mut observed = e.rs.load_ledger().unwrap().unwrap();
    assert_eq!(observed.ended_observation, Login::at(&dir));
    assert_ended(&rows(&e, &Claude::CacheOnly), "work");
    assert!(status(&e).contains("work unknown (sign-in ended)"));
    observed.ended_observation = None;
    assert_eq!(
        observed, original,
        "display evidence cannot manufacture provenance"
    );
}
