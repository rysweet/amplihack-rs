//! Environment owned by a fixture that resolves a bundle or starts a recipe.
//!
//! These are the detached pane removals plus the selected bundle, recipe run
//! identity and active step recovery marker. Clear them before setting any
//! values that a fixture deliberately exercises.

#![allow(dead_code)]

use std::ffi::OsStr;
use std::process::Command;

pub const RUN_ENV_VARS: [&str; 13] = [
    "AMPLIHACK_RECOVERY_ATTACHMENT",
    "AMPLIHACK_RECOVERY_DESCRIPTOR",
    "AMPLIHACK_GOVERNOR_PARENT",
    "AMPLIHACK_GOVERNOR_RECIPE",
    "AMPLIHACK_PARENT_RECIPE_PID",
    "AMPLIHACK_PARENT_RECIPE_STARTTIME",
    "AMPLIHACK_AUTODRIVE_STATE_DIR",
    "AMPLIHACK_RUN_GUIDANCE_DIRS",
    "AMPLIHACK_RUN_ID",
    "AMPLIHACK_BUNDLE_ROOT",
    "AMPLIHACK_RECIPE_RUN_ID",
    "AMPLIHACK_STEP_RECOVERY_ACTIVE",
    // Issue #3869: no effect, and a set value prints a start warning.
    "AMPLIHACK_RECIPE_RUNNER_TIMEOUT_SECS",
];

/// Start a child without the enclosing recipe run's selection or attachments.
/// Later fixture-specific environment assignments take precedence.
pub fn command(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    for name in RUN_ENV_VARS {
        command.env_remove(name);
    }
    command
}
