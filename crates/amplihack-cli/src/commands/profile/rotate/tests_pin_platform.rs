//! Issue #1700 (D8): `profile switch` onto an API-key profile, and the text
//! it adds. The end-to-end behaviour (the `{}` login moved by the
//! journalled rename swap, the pin, the held cycle that never probes the key) is in
//! `tests/profile_platform.rs`; this file holds the texts to the reference.
//!
//! Contract:
//! - `log::msg::switch_platform_note(&ProfileName) -> String`: the one line
//!   a successful switch onto an API-key profile prints, naming the profile
//!   and `amplihack profile switch --none`.

use super::log::msg;
use crate::commands::profile::name::ProfileName;

const REFERENCE: &str = include_str!("../../../../../../docs/reference/profile-command.md");

fn n(s: &str) -> ProfileName {
    ProfileName::parse(s).unwrap()
}

#[test]
fn the_switch_note_names_the_profile_and_the_release_command() {
    let note = msg::switch_platform_note(&n("console"));
    assert_eq!(
        note,
        "note: console is an API-key profile; work in ~/.claude is billed per token \
         until you run: amplihack profile switch --none"
    );
    assert!(!note.contains('\n'), "one line");
}

#[test]
fn docs_the_switch_note_is_quoted_word_for_word() {
    let note = msg::switch_platform_note(&n("api-key"));
    assert!(REFERENCE.contains(&note), "reference lacks: {note}");
}
