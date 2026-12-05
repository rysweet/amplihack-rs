//! Issue #3642: a goal turn's run-constant text in the Claude system prompt.
//!
//! A goal turn is the `decide` agent step of `autodrive-goal-turn.yaml`. Its
//! prompt contains the goal text and the operator's task text, which are the same
//! at every turn of one run, and the pull request reading, the previous turn's
//! record and the operator guidance, which change. A fresh Claude session
//! shares only its tools and its system prompt with the session before it
//! through the prompt cache, so text in the user message is written again at
//! every turn.
//!
//! With the operator switch on, a marked step and Claude Code as the program,
//! the launcher moves the goal text and the task text out of the user message
//! and into the file it passes with `--append-system-prompt-file`, after the
//! operating contract. The next turn of the run then reads that text from the
//! cache.
//!
//! # Inputs
//!
//! | Variable | Set by | Value |
//! |---|---|---|
//! | [`SWITCH_ENV`] | the operator | `1` turns the feature on; anything else leaves it off |
//! | [`MARK_ENV`] | the step's `env` field | `1` on the `decide` step; `0` or empty is no mark |
//! | [`DIR_ENV`] | the goal loop | its private folder, with `GOAL` and `TASK` in it |
//!
//! A step's `env` values are literal, so the mark cannot contain a path. The goal
//! loop exports [`DIR_ENV`] for each turn run, and the recipe runner keeps
//! `AMPLIHACK_*` names in an agent child's environment.
//!
//! # What moves
//!
//! Only the text of [`GOAL_FILE`] and [`TASK_FILE`], which the goal loop
//! copies once, when the run starts, from amplihack's goal file and the
//! operator's task file. Text from pull requests, issues, reviews and guidance
//! files never comes from those files, and stays in the user message inside
//! its markers. Each moved text is removed from the user message only where it
//! appears there exactly, in order, and is replaced by one line that points
//! to where it went. The system prompt never receives a byte of the user message
//! that the goal loop did not write.
//!
//! # When nothing changes
//!
//! With the switch off this module reads nothing else and changes nothing: the
//! launch is as it was before. With the switch on, any other program receives
//! nothing and both [`MARK_ENV`] and [`DIR_ENV`] are removed from every
//! child, so a nested launch acts only on values set for it. A marked Claude
//! launch that cannot move the text (a file is missing, the text is not found
//! in the prompt, the caller passed its own `--append-system-prompt*`, or the
//! contract is switched off) writes one notice with [`MARK_ENV`] and the
//! reason, and goes on with the prompt exactly as it arrived. A mark value
//! other than `1`, `0` or an empty value is reported the same way and counts
//! as no mark. None of these cases stops the launch. A prompt on stdin that
//! cannot be read to its end, or is not UTF-8, stops that one launch before
//! the child starts ([`read_stdin_prompt`]).

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

// The operator switch of the step settings of issues #3641 and #3643, so one
// switch turns on every launch setting a recipe step can ask for. It is on
// only for exactly `1`. A value it does not accept counts as off, and the
// step settings report it once for a Claude Code launch.
use super::claude_step_settings::{self, SWITCH_ENV};

/// The step mark: `1` asks for the run-constant text in the system prompt.
pub(crate) const MARK_ENV: &str = "AMPLIHACK_CLAUDE_RUN_PROMPT";

/// The goal loop's private folder, with [`GOAL_FILE`] and [`TASK_FILE`] in
/// it.
pub(crate) const DIR_ENV: &str = "AMPLIHACK_RUN_PROMPT_DIR";

/// amplihack's goal text for the run, copied by the goal loop.
pub(crate) const GOAL_FILE: &str = "GOAL";

/// The operator's task text for the run, copied by the goal loop.
pub(crate) const TASK_FILE: &str = "TASK";

/// The largest goal or task file read. A goal turn's whole prompt is far
/// smaller; a larger file is not moved.
const MAX_FILE_BYTES: u64 = 1024 * 1024;

/// The line left in the user message where the goal text was.
pub(crate) const GOAL_POINTER: &str = "(The goal is in the system prompt, under \"The goal\".)";

/// The line left in the user message where the task text was.
pub(crate) const TASK_POINTER: &str =
    "(The task text is in the system prompt, under \"The task text\".)";

/// What the launch environment asks for, read once where the launch begins.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Settings {
    /// [`SWITCH_ENV`] is exactly `1`.
    pub(crate) switch_on: bool,
    /// [`MARK_ENV`] is exactly `1`. Read only with the switch on.
    pub(crate) marked: bool,
    /// [`MARK_ENV`] has a value other than `1`, `0` or an empty value. Read
    /// only with the switch on; such a value counts as no mark.
    pub(crate) mark_not_accepted: bool,
    /// [`DIR_ENV`], when set and not empty. Read only with the switch on.
    pub(crate) dir: Option<PathBuf>,
}

impl Settings {
    /// Read the three variables. With the switch off, the other two are not
    /// read at all.
    pub(crate) fn from_env() -> Self {
        Self::from_lookup(|name| std::env::var_os(name))
    }

    /// [`Settings::from_env`] over any lookup, so tests need not change the
    /// process environment.
    pub(crate) fn from_lookup(lookup: impl Fn(&str) -> Option<std::ffi::OsString>) -> Self {
        let switch_on =
            claude_step_settings::switch_on(lookup(SWITCH_ENV).as_deref()) == Some(true);
        if !switch_on {
            return Self::default();
        }
        let mark = lookup(MARK_ENV);
        let marked = mark.as_deref().is_some_and(|v| v == "1");
        Self {
            switch_on,
            marked,
            mark_not_accepted: !marked && mark.is_some_and(|v| !v.is_empty() && v != "0"),
            dir: lookup(DIR_ENV).filter(|v| !v.is_empty()).map(PathBuf::from),
        }
    }

    /// The names removed from every child's environment: both inputs when
    /// the switch is on, none when it is off.
    pub(crate) fn child_env_removals(&self) -> &'static [&'static str] {
        if self.switch_on {
            &[MARK_ENV, DIR_ENV]
        } else {
            &[]
        }
    }

    /// Whether a launch of `tool` should try to move the text: the switch is
    /// on, the step is marked and the tool is `claude`. Whether the resolved
    /// binary is Claude Code is settled once it is known
    /// ([`Moved::settle`]).
    pub(crate) fn wanted_for(&self, tool: &str) -> bool {
        self.switch_on && self.marked && tool == "claude"
    }
}

/// The goal loop's run-constant text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RunText {
    pub(crate) goal: String,
    pub(crate) task: String,
}

/// Read [`GOAL_FILE`] and [`TASK_FILE`] from `dir`. Each must be a regular
/// file (a symbolic link is not read), at most [`MAX_FILE_BYTES`], in UTF-8.
/// The error gives the file and the reason, never its text.
pub(crate) fn read_run_text(dir: &Path) -> Result<RunText, String> {
    if !dir.is_absolute() {
        return Err(format!("{DIR_ENV} is not an absolute path"));
    }
    Ok(RunText {
        goal: read_one(dir, GOAL_FILE)?,
        task: read_one(dir, TASK_FILE)?,
    })
}

fn read_one(dir: &Path, name: &str) -> Result<String, String> {
    let path = dir.join(name);
    let meta = std::fs::symlink_metadata(&path)
        .map_err(|e| format!("{} cannot be read: {}", path.display(), e.kind()))?;
    if !meta.file_type().is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(format!(
            "{} is larger than {MAX_FILE_BYTES} bytes",
            path.display()
        ));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(&path)
        .and_then(|f| f.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("{} cannot be read: {}", path.display(), e.kind()))?;
    String::from_utf8(bytes).map_err(|_| format!("{} is not UTF-8", path.display()))
}

/// The prompt with the run-constant text taken out, and the text that goes
/// to the system prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Split {
    /// The user message: the prompt with each moved text replaced by its
    /// pointer line.
    pub(crate) user_message: String,
    /// The text appended to the system prompt after the contract.
    pub(crate) appended: String,
}

/// Take the goal text and then the task text out of `prompt`.
///
/// Each text is matched without its leading and trailing white space, as the
/// first exact occurrence after the end of the one before, so the goal is
/// found before the task and neither is looked for inside the other. A blank
/// text is not moved. `None` when a text that is not blank is not found, or
/// when both are blank: then nothing moves at all.
pub(crate) fn split_prompt(prompt: &str, run: &RunText) -> Option<Split> {
    let parts = [
        (run.goal.trim(), GOAL_POINTER),
        (run.task.trim(), TASK_POINTER),
    ];
    if parts.iter().all(|(text, _)| text.is_empty()) {
        return None;
    }
    let mut user_message = String::with_capacity(prompt.len());
    let mut cursor = 0;
    for (text, pointer) in parts {
        if text.is_empty() {
            continue;
        }
        let at = cursor + prompt[cursor..].find(text)?;
        user_message.push_str(&prompt[cursor..at]);
        user_message.push_str(pointer);
        cursor = at + text.len();
    }
    user_message.push_str(&prompt[cursor..]);
    Some(Split {
        user_message,
        appended: appended_text(run),
    })
}

/// The system-prompt text for `run`. It depends on nothing but the two
/// files, so every turn of one run appends the same bytes.
fn appended_text(run: &RunText) -> String {
    let mut text = String::from(
        "# This run's goal and task\n\n\
         The goal loop that started this session wrote the two texts below \
         once, when the run started. They are the same at every turn of the \
         run. The user message contains this turn's reading, the previous \
         turn's record and any guidance. Guidance in the user message \
         governs over the task text below, as the user message states.\n",
    );
    let goal = run.goal.trim();
    if !goal.is_empty() {
        text.push_str("\n## The goal\n\n");
        text.push_str(goal);
        text.push('\n');
    }
    let task = run.task.trim();
    if !task.is_empty() {
        text.push_str(
            "\n## The task text, from the operator who started the run\n\n<<<TASK-TEXT\n",
        );
        text.push_str(task);
        text.push_str("\nTASK-TEXT>>>\n");
    }
    text
}

/// The whole file passed with `--append-system-prompt-file`: the contract,
/// then the run's text.
pub(crate) fn appended_file_text(contract: &str, appended: &str) -> String {
    let mut text = String::with_capacity(contract.len() + appended.len() + 2);
    text.push_str(contract.trim_end());
    text.push_str("\n\n");
    text.push_str(appended);
    text
}

/// One notice with the mark and the reason, never any text, through the
/// launch notice route: the recipe log inside a recipe run, stderr outside
/// one.
pub(crate) fn notice(reason: &str) {
    super::hook_settings::append_launch_notice(&format!(
        "amplihack: {MARK_ENV}: the run's goal and task stay in the user message: {reason}"
    ));
}

/// The text moved for one launch, waiting for the resolved binary.
#[derive(Debug)]
pub(crate) struct Moved {
    /// The prompt exactly as it arrived, put back when the move is undone.
    pub(crate) original: String,
    pub(crate) split: Split,
}

/// What a marked Claude launch does with its prompt before the binary is
/// resolved.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Plan {
    /// Not wanted: the switch is off, the step is not marked or the tool is
    /// not `claude`. Nothing is read and nothing is reported.
    Unchanged,
    /// Wanted and not possible; the prompt stays as it is.
    Kept(String),
    /// The text moves.
    Move(Split),
}

/// Decide for one prompt. `prompt` is the launch's print prompt, when it
/// has one in a form the launcher can change.
pub(crate) fn plan(settings: &Settings, tool: &str, prompt: Option<&str>) -> Plan {
    if settings.switch_on && settings.mark_not_accepted && tool == "claude" {
        return Plan::Kept(
            "the mark accepts 1 (on), or 0 or empty (off), and the value given is not accepted"
                .to_string(),
        );
    }
    if !settings.wanted_for(tool) {
        return Plan::Unchanged;
    }
    let Some(dir) = settings.dir.as_deref() else {
        return Plan::Kept(format!("{DIR_ENV} is not set"));
    };
    let Some(prompt) = prompt else {
        return Plan::Kept("the launch has no print prompt in text form".to_string());
    };
    let run = match read_run_text(dir) {
        Ok(run) => run,
        Err(reason) => return Plan::Kept(reason),
    };
    match split_prompt(prompt, &run) {
        Some(split) => Plan::Move(split),
        None => Plan::Kept("the goal or task text is not in the prompt".to_string()),
    }
}

impl Moved {
    /// Settle the move once the binary is known. `contract` is the contract
    /// text the launch would append, `None` when it appends none (another
    /// program, a RustyClawd binary, the contract switched off, or the
    /// caller's own `--append-system-prompt*`). With a contract, writes the
    /// combined file and returns it with the user message; without one,
    /// returns the original prompt and writes the notice.
    pub(crate) fn settle(self, contract: Option<&str>) -> Settled {
        let Some(contract) = contract else {
            notice("the launch appends no system prompt to add them to");
            return Settled::Kept(self.original);
        };
        match AppendFile::write(&appended_file_text(contract, &self.split.appended)) {
            Ok(file) => Settled::Moved {
                user_message: self.split.user_message,
                file,
            },
            Err(err) => {
                notice(&format!(
                    "the system-prompt file cannot be written: {}",
                    err.kind()
                ));
                Settled::Kept(self.original)
            }
        }
    }
}

/// The outcome of [`Moved::settle`].
#[derive(Debug)]
pub(crate) enum Settled {
    Kept(String),
    Moved {
        user_message: String,
        file: AppendFile,
    },
}

/// A 0600 file in a 0700 folder of its own, removed when dropped. Keep it
/// until the child has been waited on.
#[derive(Debug)]
pub(crate) struct AppendFile {
    path: PathBuf,
    _dir: tempfile::TempDir,
}

impl AppendFile {
    fn write(text: &str) -> std::io::Result<Self> {
        let dir = tempfile::Builder::new()
            .prefix("amplihack-run-prompt-")
            .tempdir()?;
        let path = dir.path().join("system-prompt-append.md");
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
        }
        let mut file = options.open(&path)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        Ok(Self { path, _dir: dir })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

/// Read the whole of stdin, for a print-mode launch whose prompt arrives
/// there. The recipe runner writes the whole prompt and closes the pipe.
///
/// Once stdin is read it cannot be given back, so a read that fails or
/// bytes that are not UTF-8 are an error that stops this launch before the
/// child starts, rather than a prompt passed on cut short or changed. The
/// error gives the mark and the reason, never any text.
pub(crate) fn read_stdin_prompt() -> anyhow::Result<String> {
    let mut bytes = Vec::new();
    std::io::stdin()
        .lock()
        .read_to_end(&mut bytes)
        .map_err(|e| {
            anyhow::anyhow!(
                "{MARK_ENV}: the prompt on stdin could not be read to its end: {}",
                e.kind()
            )
        })?;
    String::from_utf8(bytes)
        .map_err(|_| anyhow::anyhow!("{MARK_ENV}: the prompt on stdin is not UTF-8"))
}
