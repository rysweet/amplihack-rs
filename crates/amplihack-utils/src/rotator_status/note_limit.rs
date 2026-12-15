//! Issue #3392: the contract between the `limit-resume` hook and the hidden
//! `amplihack profile note-limit` command it starts. The hooks cannot depend
//! on the CLI, so both sides read the argv from here: the hook starts
//! exactly [`NOTE_LIMIT_ARGS`] followed by the login, with
//! [`ROOT_ENV`](super::ROOT_ENV) set to the profile root, and does not wait
//! for it. The CLI's tests run the real binary with the same argv and read
//! the exit statuses below, which the command gives to anyone who does
//! wait for it. Issue #3896: the launcher marks a supervised step's Claude
//! session with [`STEP_SUPERVISED_ENV`], naming itself, and the hook reads
//! it with [`step_supervisor`].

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

/// Issue #3896: set, in the environment of a Claude session that runs as an
/// attempt under amplihack's step supervisor (the auto-switch rerun
/// supervisor, #1569, or the usage-limit wait, #1618), to the process id of
/// the `amplihack` launch that started that session. The supervisor records
/// that step's limit stops itself, under the step's own rules (#3702,
/// #3817), so the hook hands no print-mode stop on for it.
///
/// The value names the one process the mark is for. A variable alone is
/// inherited: a `claude` started from inside a supervised step (by a tool
/// call, or by a program that spawns `claude` itself) would carry it too,
/// and its stop, which the supervisor never sees, would go unrecorded. The
/// hook therefore counts a session as supervised only when its Claude
/// process is a child of the named process ([`step_supervisor`] reads the
/// value). A session started inside the step has a shell, Claude Code or
/// another program as its parent, so its print-mode stop is handed on.
///
/// The launcher sets it only on a launch that is itself a supervised
/// attempt and removes it from every other, so an `amplihack` launch nested
/// inside a supervised step does not inherit it. It is separate from
/// `AMPLIHACK_AUTO_SWITCH_SUPERVISED`, which the launcher removes before
/// Claude starts so that a nested launch supervises itself.
pub const STEP_SUPERVISED_ENV: &str = "AMPLIHACK_STEP_SUPERVISED";

/// Issue #3896: the launcher's process id from a value of
/// [`STEP_SUPERVISED_ENV`], or `None` when the value is not a process id
/// above 1 in plain decimal digits. A session with `None` is not
/// supervised.
pub fn step_supervisor(value: &std::ffi::OsStr) -> Option<u32> {
    let digits = value.to_str()?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u32>().ok().filter(|&pid| pid > 1)
}

#[cfg(test)]
mod tests {
    use super::step_supervisor;
    use std::ffi::OsStr;

    #[test]
    fn only_a_process_id_above_one_names_a_supervisor() {
        assert_eq!(step_supervisor(OsStr::new("4242")), Some(4242));
        for value in [
            "",
            "1",
            "0",
            "+42",
            "-42",
            " 42",
            "42 ",
            "4x",
            "99999999999",
        ] {
            assert_eq!(step_supervisor(OsStr::new(value)), None, "{value:?}");
        }
    }
}
