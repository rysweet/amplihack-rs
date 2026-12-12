//! Issue #3804: the line that says what a live re-read returned writes its
//! figures as the other rotate lines write them (`msg::usage`): rounded down
//! by the one rounding of every rotate line, a full (`Exhausted`) answer
//! marked as full and with its figures, and a figure that is not finite as a
//! whole number, so the line stays in the log grammar. The checks are on
//! figures, not wording. The login is invented and the figures synthetic.

use super::super::decide::Probed;
use super::super::fresh_msg::{self, Source};
use super::super::log::Shown;
use super::super::log::msg::usage;
use super::super::tests_issue_1870::{exh, rd};
use crate::commands::profile::name::ProfileName;

fn answered(p: &Probed) -> String {
    fresh_msg::answered(&ProfileName::parse("work").unwrap(), Source::Direct, p)
}

/// The figures as the other rotate lines write them, with a space between.
fn figures(p: &Probed) -> String {
    format!(" {} ", usage(&Shown::of(p), " "))
}

#[test]
fn a_full_answer_is_marked_and_keeps_its_figures() {
    let full = exh(100.0, 40.0);
    let line = answered(&full);
    assert!(line.contains(" s=100% w=40% "), "{line}");
    assert!(line.contains(&figures(&full)), "{line}");
    // Not written as a measured reading with the same figures, nor as a
    // read that gave none.
    assert_ne!(line, answered(&rd(100.0, 40.0, None)));
    assert_ne!(line, answered(&Probed::failed()));
}

#[test]
fn figures_round_down_as_on_the_cycle_line() {
    // At --session-at 95, 94.6% is below the line on both lines.
    let p = rd(94.6, 15.4, Some(1_762_697_160));
    let line = answered(&p);
    assert!(line.contains(" s=94% w=15% "), "{line}");
    assert!(line.contains(&figures(&p)), "{line}");
}

#[test]
fn a_figure_that_is_not_finite_is_written_as_a_whole_number() {
    for p in [rd(f64::NAN, 15.0, None), rd(f64::INFINITY, 15.0, None)] {
        let line = answered(&p);
        assert!(line.contains(" s=0% w=15% "), "{line}");
        assert!(!line.contains("NaN") && !line.contains("inf"), "{line}");
    }
}

#[test]
fn a_failed_read_is_written_as_the_cycle_line_writes_it() {
    let p = Probed::failed();
    assert!(answered(&p).contains(&figures(&p)), "{}", answered(&p));
}
