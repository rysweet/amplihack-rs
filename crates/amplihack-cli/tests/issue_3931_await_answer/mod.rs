//! Issue #3931: drive recipes run to merge and cleanup, and a question or an
//! outside wait pauses the run through await-answer instead of ending it.
//!
//! Run with `cargo test -p amplihack-cli --test cli_integration issue_3931_await_answer::`.

mod concurrent_resume;
mod drive_end;
mod failed_step;
pub(crate) mod fixture;
mod github_limit;
mod lifecycle;
mod loop_ends;
mod pause_resume;
mod pausing_exit;
mod recipe_itself;
mod static_routes;
mod task_drive_resume;
mod unpaused_end;
