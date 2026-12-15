//! Issue #3392: the contract between the `limit-resume` hook and the hidden
//! `amplihack profile note-limit` command it starts. The hooks cannot depend
//! on the CLI, so both sides read the argv from here: the hook starts
//! exactly [`NOTE_LIMIT_ARGS`] followed by the login, with
//! [`ROOT_ENV`](super::ROOT_ENV) set to the profile root, and does not wait
//! for it. The CLI's tests run the real binary with the same argv and read
//! the exit statuses below, which the command gives to anyone who does
//! wait for it.

/// The arguments before the login: `amplihack profile note-limit -- <login>`.
pub const NOTE_LIMIT_ARGS: [&str; 3] = ["profile", "note-limit", "--"];

/// The exit status when the stop text holds no usage-limit message the CLI
/// recognises, so nothing was handed to the ledger writer. The hook decides
/// a limit stop from the error code alone and the CLI from the text, so the
/// two can disagree (a new stop wording, for example); the command also
/// logs this case in the rotate log.
pub const NOTE_LIMIT_UNRECOGNISED: i32 = 3;

/// The exit status when there is no rotate ledger under the profile root,
/// so the rotator has never run there and nothing was recorded.
pub const NOTE_LIMIT_NO_LEDGER: i32 = 4;
