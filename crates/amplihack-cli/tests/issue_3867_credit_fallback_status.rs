//! Issue #3867: `rotate status` shows the credit fallback. With no rotator
//! running, the name comes from `AMPLIHACK_ROTATE_CREDIT_FALLBACK`; with
//! none set, the field shows `-`. The fixture runs the real binary under a
//! private HOME and profile root with a cleared environment.

#![cfg(unix)]

use crate::support::profile_rotate::{Fixture, text};
use crate::support::wait::output_within;

const VAR: &str = "AMPLIHACK_ROTATE_CREDIT_FALLBACK";

fn status_field(f: &Fixture, fallback: Option<&str>) -> String {
    let mut c = f.cmd(&["profile", "rotate", "status"]);
    if let Some(name) = fallback {
        c.env(VAR, name);
    }
    let out = output_within("`profile rotate status`", &mut c);
    let stdout = text(&out.stdout);
    assert!(out.status.success(), "{stdout}\n{}", text(&out.stderr));
    stdout
        .lines()
        .find_map(|l| l.strip_prefix("credit fallback: "))
        .unwrap_or_else(|| panic!("no `credit fallback:` field in {stdout}"))
        .to_string()
}

#[test]
fn rotate_status_shows_no_credit_fallback_when_none_is_set() {
    let f = Fixture::new();
    assert_eq!(status_field(&f, None), "-");
}

#[test]
fn rotate_status_names_the_credit_fallback_from_its_variable() {
    let f = Fixture::new();
    let shown = status_field(&f, Some("spare"));
    assert!(shown.contains("spare"), "{shown}");
}
