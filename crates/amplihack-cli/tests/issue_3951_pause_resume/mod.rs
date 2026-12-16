//! Issue #3951: the outside-in QA of #3937 found that a killed run could not
//! resume, a recipe with two pauses could not finish, a pause read as a
//! failure, and a run started from a recipe file could not resume from it.
//!
//! Run with `cargo test -p amplihack-cli --test cli_integration issue_3951`.

mod killed_run;
mod paused_status;
mod recipe_file;
mod two_pauses;
mod varying_question;
