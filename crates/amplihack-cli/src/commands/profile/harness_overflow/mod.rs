//! Issue #1621: an agent step that its own harness cannot run runs again on a
//! configured overflow harness.
//!
//! Off unless `agent.overflow_harnesses` or `AMPLIHACK_OVERFLOW_HARNESSES`
//! lists harnesses. With the list empty nothing here reads a file, writes a
//! line or changes a step.
//!
//! With the list set, a supervised recipe agent step on Claude runs again
//! from the start on the first listed harness that has an adapter, is
//! installed and is logged in, in two cases:
//!
//! - the step met a usage limit and the limit wait would wait for capacity:
//!   no login of Claude has room (the `waiting_for_capacity` case of
//!   `limit_wait`);
//! - Claude rejected the login, and the step failed with no limit message.
//!
//! The step is never moved part way: the overflow attempt is a whole new run
//! of the same prompt and tier on the other harness. Later steps of the run
//! go straight to the overflow harness until the primary's limit wait would
//! have ended (its reset, a login with room or a login change), read from
//! the run's overflow state (`state`). With no harness available the step
//! waits, or fails, exactly as it does with the list unset.
//!
//! An explicit choice of harness is never overridden: an untagged
//! `AMPLIHACK_AGENT_BINARY` (which is also how a recipe step sets its own
//! harness), one tagged as the user's `agent.binary`, and a configured
//! `agent.binary`. The session default and amplihack's own guess are not
//! choices. A direct `amplihack claude -p` with no recipe run never
//! overflows either: a person typed the harness.
//!
//! Nothing here adds a timer, an interval, a retry count or a check that
//! ends a run. The only process started is the overflow attempt itself.
//! Every line is static text, closed-set words and harness names.
//!
//! See docs/reference/usage-limit-waits.md#harness-overflow.

pub(crate) mod attempt;
pub(crate) mod form;
pub(crate) mod record;
pub(crate) mod state;

#[cfg(test)]
mod tests_final;
#[cfg(test)]
mod tests_form;
#[cfg(test)]
mod tests_record;
#[cfg(test)]
mod tests_state;
#[cfg(test)]
mod tests_target;

use super::limit_wait::plan::Waiting;
use amplihack_utils::agent_binary::{InheritedBinary, classify_inherited};
use record::Event;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The run folder a recipe agent step records into.
const RUN_DIR_ENV: &str = "AMPLIHACK_RUN_DIR";

/// An agent harness amplihack launches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Harness {
    Claude,
    Codex,
    Copilot,
}

impl Harness {
    /// The harness a lowercase name means, if any.
    pub(crate) fn parse(name: &str) -> Option<Self> {
        match name {
            "claude" => Some(Harness::Claude),
            "codex" => Some(Harness::Codex),
            "copilot" => Some(Harness::Copilot),
            _ => None,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Harness::Claude => "claude",
            Harness::Codex => "codex",
            Harness::Copilot => "copilot",
        }
    }

    /// Whether a step can be run again on this harness: this build knows
    /// how to hand it the step's prompt and tier ([`form::Form::launch`]).
    /// Codex is the one. Claude and Copilot are listed harnesses with no
    /// adapter yet, and are skipped as `no_adapter`.
    pub(crate) fn has_adapter(self) -> bool {
        matches!(self, Harness::Codex)
    }
}

/// Why a step ran on another harness: the `waiting_for_capacity` reason of
/// the limit it met, or a rejected login.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Reason {
    ResetTooFar,
    NoReset,
    SpendLimit,
    Credits,
    PassedReset,
    LoginRejected,
}

impl Reason {
    /// The reason a capacity wait would have given.
    pub(crate) fn from_waiting(why: Waiting) -> Self {
        match why {
            Waiting::ResetTooFar => Reason::ResetTooFar,
            Waiting::NoReset => Reason::NoReset,
            Waiting::SpendLimit => Reason::SpendLimit,
            Waiting::Credits => Reason::Credits,
            Waiting::PassedReset => Reason::PassedReset,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Reason::ResetTooFar => "reset_too_far",
            Reason::NoReset => "no_reset",
            Reason::SpendLimit => "spend_limit",
            Reason::Credits => "credits",
            Reason::PassedReset => "passed_reset",
            Reason::LoginRejected => "login_rejected",
        }
    }
}

/// Which harness a step's result came from, for its record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ran {
    /// The step's own harness.
    Primary,
    /// An overflow harness, and why.
    Overflow(Harness, Reason),
}

/// Why a step may not run on another harness, whatever happens to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Held {
    /// The harness was chosen explicitly.
    ExplicitChoice,
    /// The step's command line is not the recipe runner's Claude form, so
    /// its prompt cannot be handed to another harness ([`form::Form`]).
    LaunchForm,
}

impl Held {
    fn as_str(self) -> &'static str {
        match self {
            Held::ExplicitChoice => "explicit_choice",
            Held::LaunchForm => "launch_form",
        }
    }
}

/// The overflow harness a step runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Target {
    pub(crate) harness: Harness,
}

/// Overflow for one supervised step, read once as it starts. Exists only
/// when the list is set and the step is a recipe agent step with a run
/// folder.
pub(crate) struct Step {
    /// The configured names, in order, lowercase and never empty.
    list: Vec<String>,
    run_dir: PathBuf,
    /// The step's own harness.
    primary: Harness,
    held: Option<Held>,
    form: Option<form::Form>,
    /// Which skips this step has already reported, so each is written once.
    reported: BTreeSet<String>,
}

impl Step {
    /// The overflow context for a supervised Claude print step in `cwd`,
    /// whose Claude arguments are `claude_args`; `None` when overflow is
    /// off, which reads nothing beyond the setting.
    pub(crate) fn read(cwd: &Path, claude_args: &[String]) -> Option<Self> {
        let list = crate::user_config::overflow_harnesses(cwd);
        if list.is_empty() {
            return None;
        }
        // A direct launch named its harness itself, and has no run to
        // record into.
        if !crate::commands::launch::model_tiers::recipe_agent_step() {
            return None;
        }
        let Some(run_dir) = run_dir() else {
            record::emit(&Event::Skipped {
                harness: None,
                why: "no_run_dir",
            });
            return None;
        };
        let explicit = explicit_choice(
            classify_inherited(
                std::env::var(amplihack_utils::agent_binary::BINARY_ENV)
                    .ok()
                    .as_deref(),
                std::env::var(amplihack_utils::agent_binary::SOURCE_ENV)
                    .ok()
                    .as_deref(),
            ),
            matches!(
                crate::user_config::configured_agent_binary(cwd),
                crate::user_config::AgentBinaryConfig::Set(_)
            ),
        );
        let form = form::Form::parse(claude_args);
        let held = if explicit {
            Some(Held::ExplicitChoice)
        } else if form.is_none() {
            Some(Held::LaunchForm)
        } else {
            None
        };
        Some(Self {
            list,
            run_dir,
            primary: Harness::Claude,
            held,
            form,
            reported: BTreeSet::new(),
        })
    }

    pub(crate) fn run_dir(&self) -> &Path {
        &self.run_dir
    }

    pub(crate) fn primary(&self) -> Harness {
        self.primary
    }

    /// The step's launch form, when it may run on another harness.
    pub(crate) fn form(&self) -> Option<&form::Form> {
        self.form.as_ref().filter(|_| self.held.is_none())
    }

    /// Whether this step may ever run on another harness. Reads nothing.
    pub(crate) fn may_overflow(&self) -> bool {
        self.held.is_none()
    }

    /// The harness this step runs on now if it cannot run on its own:
    /// the first listed one that is not the primary, has an adapter, is
    /// installed and is logged in. `None` when there is none, or the step
    /// is held to its harness. Each entry passed over, and a hold, is
    /// reported once per step.
    pub(crate) fn target(&mut self) -> Option<Target> {
        self.target_with(&|h| installed(h), &|h| logged_in(h))
    }

    /// [`Step::target`] with the two host checks given, for tests.
    pub(crate) fn target_with(
        &mut self,
        installed: &dyn Fn(Harness) -> bool,
        logged_in: &dyn Fn(Harness) -> bool,
    ) -> Option<Target> {
        if let Some(held) = self.held {
            self.report(None, held.as_str());
            return None;
        }
        let list = self.list.clone();
        for name in &list {
            let why = match Harness::parse(name) {
                None => "unknown",
                Some(h) if h == self.primary => "primary",
                Some(h) if !h.has_adapter() => "no_adapter",
                Some(h) if !installed(h) => "not_installed",
                Some(h) if !logged_in(h) => "not_logged_in",
                Some(harness) => return Some(Target { harness }),
            };
            self.report(Some(name), why);
        }
        None
    }

    fn report(&mut self, harness: Option<&str>, why: &'static str) {
        let key = format!("{}:{why}", harness.unwrap_or(""));
        if self.reported.insert(key) {
            // A listed name is one of the closed set the setting allows.
            let harness = harness.and_then(Harness::parse).map(Harness::as_str);
            record::emit(&Event::Skipped { harness, why });
        }
    }

    /// Writes the step's record and its log line: the harness its result
    /// came from.
    pub(crate) fn record(&self, ran: Ran) {
        let (harness, from) = match ran {
            Ran::Primary => (self.primary, None),
            Ran::Overflow(h, reason) => (h, Some((self.primary, reason))),
        };
        record::emit(&Event::Step { harness, from });
        record::append(&self.run_dir, &record::Record::new(harness, from));
    }
}

/// Whether the harness of this step was chosen explicitly: `inherited` is
/// how `AMPLIHACK_AGENT_BINARY` came to be set, and `configured` whether
/// the user config sets `agent.binary`.
///
/// An untagged value, a tag amplihack does not know, a tag naming another
/// binary, and a value tagged as the user's own `agent.binary` are choices.
/// A value tagged as the session's, the tmux server's or amplihack's own
/// guess is not, and nor is no value at all.
pub(crate) fn explicit_choice(inherited: InheritedBinary, configured: bool) -> bool {
    configured
        || matches!(
            inherited,
            InheritedBinary::Explicit(_) | InheritedBinary::UserConfig(_)
        )
}

/// `AMPLIHACK_RUN_DIR`, when it names an existing directory by an absolute
/// path.
fn run_dir() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os(RUN_DIR_ENV).filter(|v| !v.is_empty())?);
    (dir.is_absolute() && std::fs::metadata(&dir).is_ok_and(|m| m.is_dir())).then_some(dir)
}

/// Whether `harness` is installed where amplihack would find it, found
/// without starting it.
fn installed(harness: Harness) -> bool {
    amplihack_utils::binary_finder::BinaryFinder::locate(harness.as_str()).is_ok()
}

/// Whether `harness` has a login file: Codex `auth.json` in `$CODEX_HOME`
/// or `~/.codex`. One metadata read; nothing is started.
fn logged_in(harness: Harness) -> bool {
    crate::run_guidance::login_event::login_file(harness.as_str(), |k| std::env::var(k).ok())
        .is_some_and(|(dir, name)| std::fs::metadata(dir.join(name)).is_ok_and(|m| m.is_file()))
}
