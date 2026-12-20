//! Issue #2910 (D13, S5): the limit kinds a login can meet, and their log
//! labels. Wired from `spend_blocks.rs`.
//!
//! Issue #3997: a kind token names the limit in a one-time hand-off event
//! and in its log lines; nothing is stored by kind. `kind_label` always
//! returns fixed text (`&'static str`), so a byte a writer chose never
//! reaches the rotate log.

use super::*;

#[test]
fn the_constants_have_the_documented_values() {
    assert_eq!(SPEND_LIMIT, "spend_limit");
    assert_eq!(SESSION_LIMIT, "session_limit");
    assert_eq!(WEEK_LIMIT, "week_limit");
    assert_eq!(CREDIT_LIMIT, "credit_limit");
}

// --- kind_label ---------------------------------------------------------------------

#[test]
fn a_known_kind_gets_its_own_fixed_label() {
    assert_eq!(kind_label(SPEND_LIMIT), "spend limit");
    assert_eq!(kind_label(SESSION_LIMIT), "session limit");
    assert_eq!(kind_label(WEEK_LIMIT), "week limit");
    assert_eq!(kind_label(CREDIT_LIMIT), "credit limit");
}

#[test]
fn an_unknown_valid_kind_gets_one_fixed_fallback_and_is_never_echoed() {
    let a = kind_label("weekly_pool_7");
    let b = kind_label("model_limit");
    assert_eq!(
        a, b,
        "one fallback for every kind this binary does not know"
    );
    assert!(!a.contains("weekly_pool_7") && !a.contains("pool"), "{a}");
    // The return type is `&'static str`: a byte a writer chose cannot reach it.
    let _: &'static str = kind_label("anything");
}

#[test]
fn kind_label_never_echoes_what_it_was_given() {
    for k in [
        "SECRET-REASON",
        "session_limit\nforged log line",
        "\u{1b}[31mred",
        "../etc/passwd",
        "",
    ] {
        let label = kind_label(k);
        assert!(
            !label.contains("SECRET") && !label.contains("forged"),
            "{label}"
        );
        assert!(
            !label.contains('\n') && !label.contains('\u{1b}') && !label.contains('/'),
            "{label:?}"
        );
    }
}
