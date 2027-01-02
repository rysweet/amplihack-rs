use anyhow::Error;
use std::error::Error as StdError;
use std::fmt;

#[derive(Debug)]
pub struct CliExitError {
    code: i32,
    /// No child process was started, so `code` is not one's exit status.
    never_started: bool,
}

impl CliExitError {
    pub fn new(code: i32) -> Self {
        Self {
            code,
            never_started: false,
        }
    }

    pub fn code(&self) -> i32 {
        self.code
    }
}

impl fmt::Display for CliExitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "cli exited with status {}", self.code)
    }
}

impl StdError for CliExitError {}

pub fn exit_error(code: i32) -> Error {
    CliExitError::new(code).into()
}

pub fn exit_code(error: &Error) -> Option<i32> {
    error.downcast_ref::<CliExitError>().map(CliExitError::code)
}

/// An exit with `code` for a launch that never started its child.
pub(crate) fn never_started_error(code: i32) -> Error {
    CliExitError {
        code,
        never_started: true,
    }
    .into()
}

/// [`exit_code`] when it may be a child's own exit status: `None` for a
/// launch that never started its child, as for any other error.
pub(crate) fn child_exit_code(error: &Error) -> Option<i32> {
    error
        .downcast_ref::<CliExitError>()
        .filter(|e| !e.never_started)
        .map(CliExitError::code)
}
