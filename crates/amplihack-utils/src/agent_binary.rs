//! Single source of truth for resolving the active agent binary.
//!
//! Resolution precedence:
//! 1. `AMPLIHACK_AGENT_BINARY` env var (explicit override; CI/testing).
//! 2. A live session marker in this process's environment -- the CLI actually
//!    hosting this process, which outranks any file on disk. An
//!    `AMPLIHACK_AGENT_BINARY` that amplihack itself exported to describe a
//!    session ranks here too, among the markers of the CLI it names.
//! 3. The user's configured `agent.binary` (issue #1606), passed in by the
//!    caller through [`resolve_detailed_configured`], else an inherited value
//!    tagged [`user_config_tag`] for the same binary. It ranks above every
//!    value a tmux server may have supplied: a `tmux_server:*`-tagged value,
//!    and a live marker the caller reports the tmux server's global
//!    environment holds (a copy of whatever started the server).
//! 4. Those tmux-server-held values, in that order.
//! 5. `<cwd-or-ancestor>/.claude/runtime/launcher_context.json` `launcher` field
//!    (persisted state, possibly written by a different session).
//! 6. Built-in default: `"copilot"`.
//!
//! Only an `AMPLIHACK_AGENT_BINARY` with no [`SOURCE_ENV`] tag beside it is an
//! instruction. amplihack tags every value it exports itself, because that
//! value only reports what amplihack saw:
//!
//! * `default:<binary>`: a parent fell back to layer 4. While the tag still
//!   names the value, it is a guess handed down, so layer 1 ignores it and the
//!   lower layers answer again (issue #1481).
//! * `session:<binary>`: a launcher (`amplihack copilot`, ...) named the
//!   session it started, or `recipe run` passed its answer to its steps. That
//!   is evidence of the same kind as `COPILOT_CLI`, so it ranks among the
//!   session markers instead of above them (crusty review of #1490 at
//!   baaafb18; see [`session_tag`]).
//!
//! Either tag describes only the value it was exported with. Anyone who later
//! sets a different binary has made a choice, and the stale tag no longer
//! applies.
//!
//! All inputs are validated against a strict allowlist to prevent the resolved
//! value from being used as an arbitrary `Command::new` target by downstream
//! callers. Untrusted values silently fall through to the next layer.
//!
//! ## Security
//!
//! * Allowlist is exactly `{claude, copilot, codex, gemini, agy, amplifier}` — case-insensitive
//!   on input, lowercase on output.
//! * Env-var input is length-capped (32 bytes) and rejects path separators,
//!   control characters, and any name not in the allowlist.
//! * `launcher_context.json` is read with a 64 KiB size cap and parsed as a
//!   typed struct (extra fields ignored) — malformed input falls back, and
//!   is reported with its path in [`Resolution::unusable_contexts`] (#1525).
//!   A reason never echoes the file's contents.
//! * Walk-up ancestor search is capped at 32 levels and stops at any `.git`
//!   boundary, and at the first world-writable or foreign-owned directory. A
//!   context file in that directory is not read, only named in
//!   [`Resolution::unusable_contexts`]. Symlink escape is rejected by
//!   canonicalizing the resolved path and verifying it stays within the
//!   anchor tree.
//! * No shell invocation, no subprocess execution.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use thiserror::Error;
use tracing::{debug, warn};

/// Allowlist of valid agent binary names. Keep alphabetical and lowercase.
pub const ALLOWED_BINARIES: &[&str] = &["agy", "amplifier", "claude", "codex", "copilot", "gemini"];

/// Built-in default when no override is present and no launcher_context exists.
pub const DEFAULT_BINARY: &str = "copilot";

/// Environment variable naming the agent binary.
pub const BINARY_ENV: &str = "AMPLIHACK_AGENT_BINARY";

/// Companion to [`BINARY_ENV`], exported beside it when the value came from the
/// built-in default rather than from anything that observed a session.
///
/// Issue #1481: `amplihack recipe run` exports the binary to recipe-runner-rs
/// so every agent step agrees. When all it had was the vendor default, that
/// export used to be indistinguishable from an instruction: each step then
/// launched `amplihack copilot`, which persisted a launcher context saying
/// copilot, which pinned every later run in the checkout. The tag keeps the
/// guess a guess all the way down.
///
/// The value is `default:<binary>` -- see [`default_guess_tag`]. It names the
/// binary it describes because every descendant inherits it: a bash step that
/// sets `AMPLIHACK_AGENT_BINARY=codex` without clearing the tag has still
/// chosen codex, and must not be overruled by a tag describing an earlier
/// guess.
///
/// A launcher, and `recipe run` for an answer it did not get from layer 1,
/// export `session:<binary>` instead -- see [`session_tag`]. That value is not
/// a guess either, but it is not an instruction: it ranks with the session
/// markers.
///
/// `amplihack agent-binary --shell` writes one other value,
/// `tmux_server:<marker variable>` -- see [`tmux_server_marker_tag`]. It is not
/// a guess, but not an instruction either: it ranks below a live session
/// marker and the user's configured `agent.binary` (issue #1606), with what a
/// tmux server supplied, and lets the receiving run say where it came from.
pub const SOURCE_ENV: &str = "AMPLIHACK_AGENT_BINARY_SOURCE";

/// A random value every amplihack launcher exports beside its
/// `session:<cli>` tag (issue #1606). It is unique to that launch, so a
/// process holding one can tell its own session from a tmux server's copy of
/// another: a marker counts as the server's only when the server's global
/// environment holds this same value too.
pub const SESSION_NONCE_ENV: &str = "AMPLIHACK_SESSION_NONCE";

/// The [`SOURCE_ENV`] value marking `binary` as a default-layer guess.
pub fn default_guess_tag(binary: &str) -> String {
    format!("{}:{binary}", ResolutionSource::Default.label())
}

/// Prefix of a [`session_tag`].
const SESSION_TAG: &str = "session";

/// The [`SOURCE_ENV`] value marking `binary` as a description of a session
/// amplihack launched or observed, not an instruction.
///
/// Crusty review of #1490 at baaafb18: `amplihack copilot` used to export
/// `AMPLIHACK_AGENT_BINARY=copilot` untagged, which outranks every session
/// marker. tmux copies the environment of whatever starts its server into the
/// server's global environment, and every later session starts from that copy
/// (tmux(1), GLOBAL AND SESSION ENVIRONMENT). An agent of that Copilot session
/// that started a server therefore handed `copilot` to every session on it,
/// and a Claude Code session in one of its panes ran every recipe step under
/// copilot, through the documented hand-off as well, since the caller itself
/// resolved the explicit value. A launcher's export only says which session
/// it started, which is the same kind of evidence as `COPILOT_CLI`. With this
/// tag it ranks among the session markers (see [`rank_session_markers`]), so
/// the CLI actually running in that pane answers.
///
/// `recipe run` exports its answer to its steps the same way unless that
/// answer came from layer 1. A step that starts a tmux server would otherwise
/// leak the run's answer into the server as an instruction.
pub fn session_tag(binary: &str) -> String {
    format!("{SESSION_TAG}:{binary}")
}

/// The [`SOURCE_ENV`] value to export beside `binary`, which the resolver
/// answered from `source`, or `None` when the value is exported as an
/// instruction, untagged.
///
/// Only layer 1 hands on an instruction, because only there did someone
/// choose. A guess is tagged as one ([`default_guess_tag`]). A marker or a
/// launcher context only describes a session ([`session_tag`]).
pub fn export_tag(binary: &str, source: ResolutionSource) -> Option<String> {
    match source {
        ResolutionSource::Env => None,
        ResolutionSource::UserConfig => Some(user_config_tag(binary)),
        ResolutionSource::SessionMarker | ResolutionSource::LauncherContext => {
            Some(session_tag(binary))
        }
        ResolutionSource::Default => Some(default_guess_tag(binary)),
    }
}

/// Prefix of a [`user_config_tag`], and on its own the bare form of the tag.
pub const USER_CONFIG_TAG: &str = "user_config";

/// The [`SOURCE_ENV`] value marking `binary` as the user's configured
/// `agent.binary` (issue #1606).
///
/// It uses the same `kind:<binary>` form as [`session_tag`] and
/// [`default_guess_tag`], so it describes only the value it was exported with.
/// Someone who later sets a different binary beside a stale tag has made an
/// explicit choice, which [`classify_inherited`] reports as
/// [`InheritedBinary::Explicit`]. A bare `user_config` tag cannot tell the
/// configured value from a later override, so it binds to whatever value sits
/// next to it.
pub fn user_config_tag(binary: &str) -> String {
    format!("{USER_CONFIG_TAG}:{binary}")
}

/// What an inherited [`BINARY_ENV`] amounts to, given the [`SOURCE_ENV`] tag
/// beside it. See [`classify_inherited`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InheritedBinary {
    /// No value, or a value that is not on the allowlist. The tag is never
    /// read for such a value, so a tag cannot launder it.
    Absent,
    /// Untagged, tagged with something amplihack does not recognise, or
    /// carrying a tag that describes a different binary. Someone chose it.
    Explicit(String),
    /// Tagged [`user_config_tag`] for this binary, or with a bare
    /// [`USER_CONFIG_TAG`]: a parent resolved it from the user's config.
    UserConfig(String),
    /// Tagged [`tmux_server_marker_tag`] for a marker implying this binary:
    /// possibly the tmux server's copy of a foreign session's marker.
    Inherited(String),
    /// Tagged [`session_tag`] for this binary; ranks with the session markers.
    SessionDescribed(SessionMarker),
    /// Tagged [`default_guess_tag`] for this binary; ignored.
    DefaultGuess,
}

/// Classify an inherited `binary` by the `tag` exported beside it.
///
/// Pure and total. The value is checked against the allowlist before the tag
/// is looked at (a tag is bookkeeping, not authority), and every tag binds only
/// to the binary it names, compared case-insensitively.
pub fn classify_inherited(binary: Option<&str>, tag: Option<&str>) -> InheritedBinary {
    let Some(value) = binary.and_then(validate_binary_name) else {
        return InheritedBinary::Absent;
    };
    let Some(tag) = tag.map(str::trim).filter(|tag| !tag.is_empty()) else {
        return InheritedBinary::Explicit(value);
    };
    if tag == default_guess_tag(&value) {
        return InheritedBinary::DefaultGuess;
    }
    if let Some(marker) = session_described(Some(&value), Some(tag)) {
        return InheritedBinary::SessionDescribed(marker);
    }
    if tmux_server_marker(Some(&value), Some(tag)).is_some() {
        return InheritedBinary::Inherited(value);
    }
    if tag == USER_CONFIG_TAG {
        return InheritedBinary::UserConfig(value);
    }
    match tag
        .strip_prefix(USER_CONFIG_TAG)
        .and_then(|rest| rest.strip_prefix(':'))
    {
        Some(named) if named.eq_ignore_ascii_case(&value) => InheritedBinary::UserConfig(value),
        _ => InheritedBinary::Explicit(value),
    }
}

/// [`classify_inherited`] for this process's own [`BINARY_ENV`] and
/// [`SOURCE_ENV`].
pub fn inherited_binary() -> InheritedBinary {
    classify_inherited(
        std::env::var(BINARY_ENV).ok().as_deref(),
        std::env::var(SOURCE_ENV).ok().as_deref(),
    )
}

/// This process's [`BINARY_ENV`] when it is an explicit choice: valid, and not
/// tagged as anything amplihack exported itself (see [`classify_inherited`]).
pub fn explicit_env_binary() -> Option<String> {
    match inherited_binary() {
        InheritedBinary::Explicit(binary) => Some(binary),
        _ => None,
    }
}

/// The session marker that `binary`, exported with `tag`, amounts to: the
/// [`SOURCE_ENV`] variable, implying the binary its [`session_tag`] names.
///
/// `None` unless `tag` is `session:<binary>` for this same binary. Like the
/// guess tag, the tag describes only the value it was exported with: a
/// different value set later is an instruction.
pub fn session_described(binary: Option<&str>, tag: Option<&str>) -> Option<SessionMarker> {
    let binary = binary.and_then(validate_binary_name)?;
    if tag?.trim() == session_tag(&binary) {
        tag_marker(&binary)
    } else {
        None
    }
}

/// [`session_described`] for this process's own [`BINARY_ENV`] and
/// [`SOURCE_ENV`].
pub fn inherited_session_described() -> Option<SessionMarker> {
    session_described(
        std::env::var(BINARY_ENV).ok().as_deref(),
        std::env::var(SOURCE_ENV).ok().as_deref(),
    )
}

/// The marker a tag on [`BINARY_ENV`] makes of `binary`, which must already be
/// a validated name. Its variable is [`SOURCE_ENV`], whose value is what the
/// tmux check compares and what makes `binary` session evidence at all.
fn tag_marker(binary: &str) -> Option<SessionMarker> {
    ALLOWED_BINARIES
        .iter()
        .find(|&&allowed| allowed == binary)
        .map(|&binary| SessionMarker {
            variable: SOURCE_ENV,
            binary,
        })
}

/// Which of the first live marker in [`SESSION_MARKERS`] order and a
/// [`session_described`] value answers layer 2.
///
/// The described value ranks among the markers of the CLI it names, after
/// them: `session:claude` with Claude's markers, ahead of Copilot's;
/// `session:copilot` after Copilot's; codex and amplifier, which export no
/// marker, after every marker. So it loses to a marker of its own CLI or of a
/// CLI listed earlier, and beats a marker of a CLI listed later, exactly as two
/// markers would.
///
/// It must not simply rank last. `recipe run` unsets `CLAUDECODE` for its
/// steps, so that a `claude` step can start, and hands them `session:claude`
/// instead. In a pane of a tmux server started from a Copilot session, each of
/// those steps also holds the server's `COPILOT_CLI`. Ranked last, that marker
/// would take over a run its top level had resolved to claude.
pub fn rank_session_markers(
    live: Option<SessionMarker>,
    described: Option<SessionMarker>,
) -> Option<SessionMarker> {
    match (live, described) {
        (Some(live), Some(described))
            if marker_rank(described.binary) < marker_rank(live.binary) =>
        {
            Some(described)
        }
        (Some(live), _) => Some(live),
        (None, described) => described,
    }
}

/// Where the first [`SESSION_MARKERS`] entry implying `binary` sits, or after
/// all of them for a binary no marker implies.
fn marker_rank(binary: &str) -> usize {
    SESSION_MARKERS
        .iter()
        .position(|&(_, implied)| implied == binary)
        .unwrap_or(SESSION_MARKERS.len())
}

/// Every [`SESSION_MARKERS`] variable that implies a CLI other than `tool`.
///
/// A launcher removes these from the CLI it starts. A Copilot session started
/// from a Claude Code shell would otherwise inherit `CLAUDECODE`, which ranks
/// above the launcher's own `session:copilot`, and resolve to claude: the
/// mirror image of crusty's review of #1490 at baaafb18. The launched CLI
/// sets its own markers again; another CLI's are stale by definition.
pub fn other_clis_markers(tool: &str) -> impl Iterator<Item = &'static str> + '_ {
    SESSION_MARKERS
        .iter()
        .filter(move |&&(_, binary)| binary != tool)
        .map(|&(variable, _)| variable)
}

/// Prefix of a [`tmux_server_marker_tag`].
const TMUX_SERVER_TAG: &str = "tmux_server";

/// The [`SOURCE_ENV`] value `amplihack agent-binary --shell` hands on with a
/// binary it read from `marker`, a session marker that the tmux server's global
/// environment held with the same value.
///
/// Such a marker may be the server's copy of whatever started the server, not
/// the caller's own. The likeliest way to get one is a hand-off in a
/// single-quoted tmux command: `$(...)` then runs in the new session, not in
/// the caller's shell, and reads the server's markers. Handed on with an empty
/// tag, the value would reach `recipe run` as an explicit choice, and the
/// notice that names the marker would be printed only in the tmux pane, while
/// the run's log said nothing (crusty review of #1490 at ef441d81). With this
/// tag the run prints it in its own log. See [`tmux_server_marker`].
pub fn tmux_server_marker_tag(marker: SessionMarker) -> String {
    format!("{TMUX_SERVER_TAG}:{}", marker.variable)
}

/// The session marker a [`tmux_server_marker_tag`] names, when `tag` is one
/// and the marker implies `binary`.
///
/// Like [`is_default_guess`], the tag describes only the value it was handed
/// on with. A tag naming a marker of another CLI, or a variable that is not in
/// [`SESSION_MARKERS`], says nothing about the binary now set.
///
/// The one variable outside that list it accepts is [`SOURCE_ENV`] itself: the
/// marker a [`session_tag`] makes, which implies whatever binary it was
/// exported with.
pub fn tmux_server_marker(binary: Option<&str>, tag: Option<&str>) -> Option<SessionMarker> {
    let binary = binary.and_then(validate_binary_name)?;
    let variable = tag?
        .trim()
        .strip_prefix(TMUX_SERVER_TAG)?
        .strip_prefix(':')?;
    if variable == SOURCE_ENV {
        return tag_marker(&binary);
    }
    SESSION_MARKERS
        .iter()
        .find(|&&(name, implied)| name == variable && implied == binary)
        .map(|&(variable, binary)| SessionMarker { variable, binary })
}

/// [`tmux_server_marker`] for this process's own [`BINARY_ENV`] and
/// [`SOURCE_ENV`].
pub fn inherited_tmux_server_marker() -> Option<SessionMarker> {
    tmux_server_marker(
        std::env::var(BINARY_ENV).ok().as_deref(),
        std::env::var(SOURCE_ENV).ok().as_deref(),
    )
}

/// Maximum bytes accepted from the `AMPLIHACK_AGENT_BINARY` env var.
const ENV_VALUE_MAX_LEN: usize = 32;

/// Maximum bytes read from `launcher_context.json` before rejecting.
const LAUNCHER_CONTEXT_MAX_BYTES: u64 = 64 * 1024;

/// Maximum number of ancestor directories to inspect during walk-up.
const ANCESTOR_WALK_LIMIT: usize = 32;

/// Where a resolved agent-binary name came from.
///
/// Only [`ResolutionSource::Env`] means "the caller told us". The other two are
/// inferences, and an inference that lands on the wrong vendor is silent and
/// expensive: agents then run under a different CLI with a different tool
/// timeout policy than the session the user is actually sitting in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolutionSource {
    /// `AMPLIHACK_AGENT_BINARY` was set and valid, and not tagged as a guess
    /// or as a session description.
    Env,
    /// The user's configured `agent.binary` (issue #1606), or an inherited
    /// value tagged [`user_config_tag`] for the same binary. An explicit
    /// choice, made in a file instead of the environment.
    UserConfig,
    /// Determined from a live session marker in this process's environment.
    /// The session that is actually running, and it outranks any file.
    ///
    /// Also an `AMPLIHACK_AGENT_BINARY` tagged [`session_tag`], which amplihack
    /// exported to describe a session; [`Resolution::session_marker`] then has
    /// [`SOURCE_ENV`] as its variable.
    SessionMarker,
    /// Read from a persisted `launcher_context.json`, possibly written by an
    /// unrelated earlier session in the same repo.
    LauncherContext,
    /// Nothing said anything; [`DEFAULT_BINARY`] was assumed.
    Default,
}

impl ResolutionSource {
    /// `true` when the name was inferred rather than observed.
    ///
    /// A session marker counts as observed: it is exported by the CLI actually
    /// hosting this process, so it is evidence about the present, not a guess
    /// from a file that may describe someone else's session.
    pub fn is_inferred(self) -> bool {
        !matches!(
            self,
            ResolutionSource::Env | ResolutionSource::UserConfig | ResolutionSource::SessionMarker
        )
    }

    /// Short stable label for logs and run headers.
    pub fn label(self) -> &'static str {
        match self {
            ResolutionSource::Env => "env",
            ResolutionSource::UserConfig => "user_config",
            ResolutionSource::SessionMarker => "session_marker",
            ResolutionSource::LauncherContext => "launcher_context",
            ResolutionSource::Default => "default",
        }
    }
}

/// Errors returned by the resolver. Resolution is infallible from the caller's
/// perspective today — this type exists for future-proofing and to give tests a
/// concrete `Err` variant to bind against.
#[derive(Debug, Error)]
pub enum ResolveError {
    /// I/O failure that prevented even the default-fallback path from running.
    #[error("agent-binary resolver i/o failure: {0}")]
    Io(#[from] std::io::Error),
}

/// Returns `Some(canonicalized lowercase name)` when `name` is on the allowlist
/// and free of dangerous characters; `None` otherwise.
///
/// The check is case-insensitive but the returned value is always the canonical
/// lowercase form, suitable for direct use as a `Command` target identifier.
pub fn validate_binary_name(name: &str) -> Option<String> {
    // Reject any control char, NUL, path separator, dot, semicolon, or
    // whitespace anywhere in the *raw* input — these would otherwise be
    // smuggled past `trim()` and used as `Command::new` targets.
    if name.bytes().any(|b| {
        b.is_ascii_control() || b == b'/' || b == b'\\' || b == b'\0' || b == b';' || b == b'.'
    }) {
        return None;
    }
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.len() > ENV_VALUE_MAX_LEN {
        return None;
    }
    // After trim there must be no internal whitespace.
    if trimmed.bytes().any(|b| b == b' ' || b == b'\t') {
        return None;
    }
    let lowered = trimmed.to_ascii_lowercase();
    if ALLOWED_BINARIES.iter().any(|allowed| *allowed == lowered) {
        Some(lowered)
    } else {
        None
    }
}

/// Resolve the active agent binary for the given working directory.
///
/// Always returns an allowlisted name. On any failure mode (rejected env value,
/// missing/oversized/malformed `launcher_context.json`, walk-up limit reached,
/// symlink escape) the function falls through to the next precedence layer and
/// ultimately to [`DEFAULT_BINARY`].
pub fn resolve(cwd: &Path) -> Result<String, ResolveError> {
    resolve_with_source(cwd).map(|(name, _)| name)
}

/// Resolve the active agent binary and report which layer supplied it.
///
/// Prefer this over [`resolve`] anywhere the answer is about to be shown to a
/// user or used to launch agents: an inferred result is worth surfacing, and
/// callers cannot tell the difference from the name alone. Use
/// [`resolve_detailed`] when the user is about to be told *why*.
pub fn resolve_with_source(cwd: &Path) -> Result<(String, ResolutionSource), ResolveError> {
    resolve_detailed(cwd).map(|resolution| (resolution.binary, resolution.source))
}

/// A `launcher_context.json` the walk-up found but could not use.
///
/// Issue #1525: an empty or malformed file used to be dropped without a word,
/// and the walk then carried on into ancestors, so a parent directory's file
/// could answer instead. Nothing the user saw named either file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnusableContext {
    /// The file, as the walk-up found it.
    pub path: PathBuf,
    /// Why it could not be used, e.g. "is empty". Never echoes its contents.
    pub reason: String,
}

/// Everything [`resolve_detailed`] learned on the way to its answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolution {
    /// The allowlisted binary name.
    pub binary: String,
    /// The layer that supplied it.
    pub source: ResolutionSource,
    /// The `launcher_context.json` that supplied it. `Some` exactly when
    /// `source` is [`ResolutionSource::LauncherContext`]. The walk-up visits
    /// ancestors, so this need not be in the directory resolution started from.
    pub context_file: Option<PathBuf>,
    /// Launcher contexts the walk-up passed over because they could not be
    /// used, nearest first. The fall-through is kept; these say what was
    /// skipped on the way. Stale files are not listed: sessions end, and an
    /// old file is expected, not broken. The last entry may be a file in the
    /// untrusted directory where the walk stopped; that one is listed without
    /// being read, so its age is not known.
    pub unusable_contexts: Vec<UnusableContext>,
    /// The session marker this process's environment holds, recorded whether
    /// or not it decided. When `source` is [`ResolutionSource::Env`] and it
    /// names a different binary, an explicit `AMPLIHACK_AGENT_BINARY` is
    /// overriding it. The override stands -- it is documented as layer 1 --
    /// but a profile export left over from choosing a CLI weeks ago looks
    /// exactly like this, so callers about to launch agents say so (issue
    /// #1335: wrong CLI for hours, nothing said why).
    ///
    /// A marker is evidence about the environment, not proof of the session.
    /// tmux copies the environment of whatever started its server into the
    /// server's global environment, and every later `new-session` starts from
    /// that copy, so a marker inside tmux can name the CLI that started the
    /// server rather than the one running now. The variable is kept so a
    /// caller can check that (`agent_binary_notice` in amplihack-cli).
    ///
    /// When an `AMPLIHACK_AGENT_BINARY` tagged [`session_tag`] answered, the
    /// variable is [`SOURCE_ENV`]: it is the tag, not the value, that makes the
    /// value session evidence, and it is what the tmux check compares.
    pub session_marker: Option<SessionMarker>,
}

/// A [`SESSION_MARKERS`] entry found set in this process's environment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionMarker {
    /// The environment variable, e.g. `COPILOT_CLI`.
    pub variable: &'static str,
    /// The binary it implies, e.g. `copilot`.
    pub binary: &'static str,
}

/// [`resolve_with_source`], plus the evidence a user needs to trust the
/// answer: which file decided and which were skipped when it was inferred,
/// and which session marker an explicit value overrode.
///
/// A fallback is logged at WARN, not DEBUG. Issue #1335: a run whose
/// environment did not survive a `tmux new-session` silently resolved to the
/// vendor default and executed every step under a different CLI, with a
/// different tool-timeout policy, for hours. Nothing in the output said so.
/// WARN is still hidden at the default filter, so a caller about to launch
/// agents on an inferred answer must say so itself (see `recipe run`).
pub fn resolve_detailed(cwd: &Path) -> Result<Resolution, ResolveError> {
    resolve_detailed_with(cwd, None)
}

/// [`resolve_detailed_configured`] with no way to tell a tmux server's copy of
/// a marker from a live one: every live marker counts as live.
pub fn resolve_detailed_with(
    cwd: &Path,
    configured: Option<&str>,
) -> Result<Resolution, ResolveError> {
    let configured = configured.map_or(ConfiguredBinary::NotRead, ConfiguredBinary::Set);
    resolve_detailed_configured(cwd, configured, &|_| false)
}

/// What the caller found for `agent.binary` in the user's config.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ConfiguredBinary<'a> {
    /// No user config could be read: an inherited `user_config:<bin>` value,
    /// the parent's reading, answers in its place.
    #[default]
    NotRead,
    /// The user config was read and does not set `agent.binary` (or no longer
    /// does): an inherited `user_config:<bin>` value is stale and ignored.
    Unset,
    /// The user config sets this value. It beats an inherited one.
    Set(&'a str),
}

/// [`resolve_detailed`], with the user's configured `agent.binary` as a layer
/// below an explicit `AMPLIHACK_AGENT_BINARY` and a live session marker, and
/// above every value a tmux server may have supplied (issue #1606).
///
/// `configured` is passed in, not read here, so this crate stays free of the
/// CLI's config loader. It is validated against the allowlist like every other
/// input; an invalid value is ignored. With `None` the answer is exactly
/// [`resolve_detailed`]'s.
///
/// `marker_is_server_held` says whether the tmux server's global environment
/// holds a marker, so the marker may be a copy of the server starter's rather
/// than this session's own. It is asked only when the answer depends on it.
pub fn resolve_detailed_configured(
    cwd: &Path,
    configured: ConfiguredBinary<'_>,
    marker_is_server_held: &dyn Fn(SessionMarker) -> bool,
) -> Result<Resolution, ResolveError> {
    // Every lookup runs unconditionally so the precedence rule lives in exactly
    // one place, `resolve_layers`. Gating one on another would encode the
    // ordering twice, and the two could then drift without any test noticing.
    let mut layers = Layers::default();
    match inherited_binary() {
        InheritedBinary::Explicit(binary) => layers.env = Some(binary),
        InheritedBinary::UserConfig(binary) => layers.user_config = Some(binary),
        InheritedBinary::Inherited(binary) => layers.inherited = Some(binary),
        InheritedBinary::SessionDescribed(_) => debug!(
            "an inherited AMPLIHACK_AGENT_BINARY describes a session; ranking it with the \
             session markers"
        ),
        InheritedBinary::DefaultGuess => {
            debug!("ignoring an inherited AMPLIHACK_AGENT_BINARY that a parent guessed");
        }
        InheritedBinary::Absent => {}
    }
    // This process's own reading of the config beats an inherited
    // `user_config:<bin>`: a `config set` or `config unset` takes effect even
    // under a tmux server that captured an older value, and
    // `config list --show-origin` shows what runs.
    match configured {
        ConfiguredBinary::NotRead => {}
        ConfiguredBinary::Unset => layers.user_config = None,
        ConfiguredBinary::Set(raw) => {
            layers.user_config = validate_binary_name(raw);
            if layers.user_config.is_none() {
                warn!("ignoring a configured agent.binary that is not on the allowlist");
            }
        }
    }
    let from_marker = session_marker();
    if let Some(marker) = from_marker {
        // Asking costs a tmux round trip, so only when a lower layer could
        // answer instead of this marker.
        let contested = layers.user_config.is_some() || layers.inherited.is_some();
        if contested && marker_is_server_held(marker) {
            layers.server_held_marker = Some(marker.binary.to_string());
        } else {
            layers.marker = Some(marker.binary.to_string());
        }
    }
    let persisted = lookup_persisted_launcher(cwd);
    layers.persisted = persisted.found.as_ref().map(|(name, _)| name.clone());

    let (name, source) = resolve_layers(layers);
    let context_file = match source {
        ResolutionSource::LauncherContext => persisted.found.map(|(_, path)| path),
        _ => None,
    };

    for unusable in &persisted.unusable {
        warn!(
            path = %unusable.path.display(),
            reason = %unusable.reason,
            "ignoring an unusable launcher_context.json"
        );
    }
    match source {
        ResolutionSource::Env | ResolutionSource::UserConfig | ResolutionSource::SessionMarker => {
            debug!(binary = %name, source = source.label(), "agent binary resolved");
        }
        ResolutionSource::LauncherContext => warn!(
            binary = %name,
            source = source.label(),
            "no usable AMPLIHACK_AGENT_BINARY (unset, rejected, or a parent's \
             default guess) and no session marker; using the value recorded in \
             launcher_context.json, which may have been written by a different \
             session"
        ),
        ResolutionSource::Default => warn!(
            binary = %name,
            source = source.label(),
            "no usable AMPLIHACK_AGENT_BINARY (unset, rejected, or a parent's \
             default guess), no session marker and no usable launcher_context.json \
             was found; assuming the built-in default, which may not be the CLI you \
             are running"
        ),
    }
    Ok(Resolution {
        binary: name,
        source,
        context_file,
        unusable_contexts: persisted.unusable,
        session_marker: from_marker,
    })
}

/// `true` when the inherited [`BINARY_ENV`] is tagged as a parent's fallback
/// to the built-in default (see [`SOURCE_ENV`]).
///
/// Such a value must neither outrank a session marker this process can see nor
/// be persisted as though a session had chosen it.
pub fn inherited_binary_is_default_guess() -> bool {
    is_default_guess(
        std::env::var(BINARY_ENV).ok().as_deref(),
        std::env::var(SOURCE_ENV).ok().as_deref(),
    )
}

/// Pure form of [`inherited_binary_is_default_guess`].
///
/// The tag counts only while it describes the binary actually set: a tag with
/// no value, a tag naming a different binary, or an unrecognised tag all mean
/// the current value was chosen by someone, so it is honoured.
pub fn is_default_guess(binary: Option<&str>, tag: Option<&str>) -> bool {
    match (binary.and_then(validate_binary_name), tag) {
        (Some(binary), Some(tag)) => tag.trim() == default_guess_tag(&binary),
        _ => false,
    }
}

/// The candidate answers [`resolve_layers`] chooses between, one per layer.
///
/// Every field is an already validated binary name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Layers {
    /// An explicit `AMPLIHACK_AGENT_BINARY` ([`InheritedBinary::Explicit`]).
    pub env: Option<String>,
    /// The configured `agent.binary`, else an inherited `user_config`-tagged
    /// value.
    pub user_config: Option<String>,
    /// An inherited `tmux_server:*`-tagged value ([`InheritedBinary::Inherited`]).
    /// Labelled [`ResolutionSource::Env`], as before issue #1606.
    pub inherited: Option<String>,
    /// The ranked session marker (see [`rank_session_markers`]), when it is
    /// this session's own.
    pub marker: Option<String>,
    /// The ranked session marker, when the tmux server's global environment
    /// holds it, so it may be the server starter's. Labelled
    /// [`ResolutionSource::SessionMarker`].
    pub server_held_marker: Option<String>,
    /// A usable `launcher_context.json`.
    pub persisted: Option<String>,
}

/// Pure precedence rule, separated from the lookups that feed it.
///
/// Kept free of environment and filesystem access so the ordering can be
/// tested directly, and so it is the single place the precedence is written
/// down.
pub fn resolve_layers(layers: Layers) -> (String, ResolutionSource) {
    let Layers {
        env,
        user_config,
        inherited,
        marker,
        server_held_marker,
        persisted,
    } = layers;
    if let Some(name) = env {
        return (name, ResolutionSource::Env);
    }
    if let Some(name) = marker {
        return (name, ResolutionSource::SessionMarker);
    }
    if let Some(name) = user_config {
        return (name, ResolutionSource::UserConfig);
    }
    if let Some(name) = inherited {
        return (name, ResolutionSource::Env);
    }
    if let Some(name) = server_held_marker {
        return (name, ResolutionSource::SessionMarker);
    }
    if let Some(name) = persisted {
        return (name, ResolutionSource::LauncherContext);
    }
    (DEFAULT_BINARY.to_string(), ResolutionSource::Default)
}

#[derive(Deserialize)]
struct LauncherContextSnippet {
    launcher: String,
    /// RFC3339, written by `write_launcher_context`, which has always written
    /// it. A file without one, or with one in another format, is unusable and
    /// named (issue #1525); see `read_launcher_field`.
    #[serde(default)]
    timestamp: Option<String>,
}

/// Environment variables that identify the CLI hosting this process, paired
/// with the binary each implies.
///
/// Exported so there is exactly one list. A test that needs to observe a lower
/// layer must clear all of these, and a hand-copied list in a fixture is how
/// that silently stops happening the next time a marker is added.
///
/// The one copy that cannot import it is `detect_cli` in the migrate skill's
/// `migrate.sh` (issue #1525). `tests/issue_1525_migrate_detect_cli_parity.sh`
/// fails in CI unless that copy has these entries in this order, so a marker
/// added here must be added there too.
///
/// `amplihack agent-binary --shell` unsets every entry on the far side of a
/// detached launch, so that a tmux server's copy of whatever environment
/// started it cannot outrank the caller's answer (issue #1525).
pub const SESSION_MARKERS: &[(&str, &str)] = &[
    // Claude Code exports CLAUDECODE; the others are older spellings that
    // llm_client already recognised.
    ("CLAUDECODE", "claude"),
    ("CLAUDE_CODE", "claude"),
    ("CLAUDE_CODE_SESSION_ID", "claude"),
    // Issue #3819: the Gemini CLI exports GEMINI_CLI to the commands its shell
    // tool runs, and gives its hook commands GEMINI_PROJECT_DIR together with
    // CLAUDE_PROJECT_DIR as a compatibility alias. Both sit above that alias,
    // so a Gemini hook resolves to gemini, and below CLAUDECODE, so a Claude
    // Code session started from a Gemini shell is still claude.
    // Issue #3827: agy (Google's Antigravity CLI) 1.6.1 gives its hook
    // commands ANTIGRAVITY_CONVERSATION_ID and no GEMINI_* or CLAUDE_*
    // variable (gate evidence on #4014). It ranks above the gemini markers
    // and below CLAUDECODE, as gemini does.
    ("ANTIGRAVITY_CONVERSATION_ID", "agy"),
    ("GEMINI_CLI", "gemini"),
    ("GEMINI_PROJECT_DIR", "gemini"),
    ("CLAUDE_PROJECT_DIR", "claude"),
    // Issue #1481: exported by Claude Code in every mode (cli, sdk, remote).
    // The dev-orchestrator skill used to tell callers to `env -u CLAUDECODE`,
    // and on a host where CLAUDECODE was the only marker in this list that
    // left nothing to say which CLI was running.
    ("CLAUDE_CODE_ENTRYPOINT", "claude"),
    ("COPILOT_CLI", "copilot"),
    ("GITHUB_COPILOT", "copilot"),
    ("GITHUB_COPILOT_AGENT", "copilot"),
    ("COPILOT_AGENT", "copilot"),
];

/// Identify the agent CLI hosting this process from its own environment.
///
/// Each vendor's CLI exports markers that every child inherits, so this
/// answers "which session am I actually inside" without reading any file.
/// It outranks the persisted layer deliberately: a launcher context is
/// per-directory and last-writer-wins, so on a host running both CLIs it can
/// name a different vendor than the session reading it (issue #1342).
///
/// Inside tmux the environment may be the server's copy of whatever started
/// it, not the caller's; see [`Resolution::session_marker`].
///
/// An `AMPLIHACK_AGENT_BINARY` tagged [`session_tag`] is one more marker, of
/// the CLI it names; [`rank_session_markers`] says where it ranks.
///
/// Unlike a process-ancestry walk this needs no `/proc`, so it behaves the
/// same on every platform.
fn session_marker() -> Option<SessionMarker> {
    let live =
        first_live_marker(|variable| std::env::var_os(variable).is_some_and(|v| !v.is_empty()));
    rank_session_markers(live, inherited_session_described())
}

/// The first [`SESSION_MARKERS`] entry, in list order, that `is_set` says is
/// set.
fn first_live_marker(is_set: impl Fn(&str) -> bool) -> Option<SessionMarker> {
    SESSION_MARKERS
        .iter()
        .find(|&&(variable, _)| is_set(variable))
        .map(|&(variable, binary)| SessionMarker { variable, binary })
}

/// Why a launcher context found in `dir` cannot be trusted, or `None` when it
/// can. The reason finishes the notice's "it ..." for a context file in `dir`.
///
/// Three conditions disqualify a directory:
///
/// * **World-writable** (`o+w`, e.g. `/tmp` at `1777`) -- any local user can
///   drop a `.claude/runtime/launcher_context.json` there, and the walk-up
///   would then pick the agent binary for every working directory beneath it.
/// * **Owned by another user** -- the context reflects someone else's session.
///   A container running as root over a checkout the host user owns is the
///   likeliest way to get here with a context the user does expect to answer.
/// * **Unreadable metadata** -- not a licence to trust the directory.
///
/// Group-writable is deliberately *not* disqualifying: a `umask 002` setup
/// makes a user's own directories `0775`, and treating those as hostile would
/// break ordinary installs.
#[cfg(unix)]
fn untrusted_context_dir(dir: &Path) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let dir_display = dir.display();
    match fs::metadata(dir) {
        Ok(meta) if meta.mode() & 0o002 != 0 => Some(format!(
            "is under {dir_display}, which any user can write to, so it was not read"
        )),
        Ok(meta) if meta.uid() != nix_getuid() => Some(format!(
            "is under {dir_display}, which another user owns, so it was not read"
        )),
        Ok(_) => None,
        Err(error) => Some(format!(
            "is under {dir_display}, whose owner and permissions could not be read \
             ({error}), so it was not read"
        )),
    }
}

#[cfg(unix)]
fn nix_getuid() -> u32 {
    // SAFETY: `getuid` is always safe; it takes no arguments, reads process
    // credentials, and cannot fail.
    unsafe { libc::getuid() }
}

#[cfg(not(unix))]
fn untrusted_context_dir(_dir: &Path) -> Option<String> {
    None
}

/// Walk up from `start` looking for `.claude/runtime/launcher_context.json`.
///
/// Stops at any `.git` directory boundary, at the first world-writable or
/// foreign-owned directory, or after [`ANCESTOR_WALK_LIMIT`] hops.
///
/// A context file in the untrusted directory where the walk stops is never
/// read, but it is recorded as unusable with the reason. It may be the very
/// file the user expects to answer -- a checkout made world-writable, or
/// mounted into a container that runs as another user -- and dropping it
/// with only a `debug!` left the default answering with a notice that named
/// no file (crusty review of #1490 at 9b207c7e). Naming it is a `stat`, not
/// a read, so nothing anyone could have written there is echoed.
///
/// The shared-directory boundary matters (issue #1335). Workflow worktrees are
/// created under the system temp directory, which has no `.git` anywhere above
/// it, so the walk used to continue into `/tmp` and `/`. A stale
/// `/tmp/.claude/runtime/launcher_context.json` -- days old, written by an
/// unrelated session -- then decided which agent CLI every step ran under, for
/// any working directory beneath `/tmp`.
fn lookup_persisted_launcher(start: &Path) -> PersistedLookup {
    let mut lookup = PersistedLookup::default();
    let Ok(anchor) = start.canonicalize() else {
        return lookup;
    };
    let mut current: PathBuf = anchor;
    for _ in 0..ANCESTOR_WALK_LIMIT {
        let runtime_file = current
            .join(".claude")
            .join("runtime")
            .join("launcher_context.json");
        if let Some(reason) = untrusted_context_dir(&current) {
            debug!(
                dir = %current.display(),
                "stopping launcher_context walk-up at an untrusted directory"
            );
            if runtime_file.is_file() {
                lookup.unusable.push(UnusableContext {
                    path: runtime_file,
                    reason,
                });
            }
            return lookup;
        }
        // Stop at git boundary (but still inspect this dir on this iteration).
        if runtime_file.is_file() {
            match read_launcher_field(&runtime_file, &current) {
                ContextRead::Usable(name) => {
                    lookup.found = Some((name, runtime_file));
                    return lookup;
                }
                ContextRead::Stale => {}
                // Keep walking, as before, but keep the evidence: this file
                // was meant to answer, and something above it may now do so.
                ContextRead::Unusable(reason) => lookup.unusable.push(UnusableContext {
                    path: runtime_file,
                    reason,
                }),
            }
        }
        // Don't walk past a .git boundary.
        if current.join(".git").exists() {
            return lookup;
        }
        match current.parent() {
            Some(parent) if parent != current => current = parent.to_path_buf(),
            _ => return lookup,
        }
    }
    lookup
}

/// What the walk-up found in the persisted layer.
#[derive(Debug, Default)]
struct PersistedLookup {
    /// The first usable launcher, and the file it came from.
    found: Option<(String, PathBuf)>,
    /// Files passed over on the way, nearest first.
    unusable: Vec<UnusableContext>,
}

/// The outcome of reading one `launcher_context.json`.
#[derive(Debug, PartialEq, Eq)]
enum ContextRead {
    /// Fresh, well-formed, and naming an allowlisted CLI.
    Usable(String),
    /// Well-formed but older than the staleness bound. Expected, not broken.
    Stale,
    /// Cannot be used. The reason never echoes the file's contents.
    Unusable(String),
}

/// Read and validate the `launcher` field. The file is size-capped, parsed as a
/// typed struct (rejects unexpected JSON shapes), and the value is allowlisted.
/// The path is canonicalized and verified to stay within `anchor` to defend
/// against symlink escape.
fn read_launcher_field(path: &Path, anchor: &Path) -> ContextRead {
    let (canonical, canonical_anchor) = match (path.canonicalize(), anchor.canonicalize()) {
        (Ok(canonical), Ok(anchor)) => (canonical, anchor),
        (Err(error), _) | (_, Err(error)) => {
            return ContextRead::Unusable(format!("could not be resolved ({error})"));
        }
    };
    if !canonical.starts_with(&canonical_anchor) {
        debug!(
            path = %canonical.display(),
            anchor = %canonical_anchor.display(),
            "launcher_context path escapes anchor; ignoring"
        );
        return ContextRead::Unusable("is a link to a file outside its directory".to_string());
    }
    let metadata = match fs::metadata(&canonical) {
        Ok(metadata) => metadata,
        Err(error) => return ContextRead::Unusable(format!("could not be read ({error})")),
    };
    if metadata.len() > LAUNCHER_CONTEXT_MAX_BYTES {
        return ContextRead::Unusable(format!(
            "is larger than the {} KiB limit",
            LAUNCHER_CONTEXT_MAX_BYTES / 1024
        ));
    }
    let body = match fs::read_to_string(&canonical) {
        Ok(body) => body,
        Err(error) => return ContextRead::Unusable(format!("could not be read ({error})")),
    };
    if body.trim().is_empty() {
        return ContextRead::Unusable("is empty".to_string());
    }
    // serde_json's own messages can quote a string from the input, so only the
    // category and position are reported.
    let parsed: LauncherContextSnippet = match serde_json::from_str(&body) {
        Ok(parsed) => parsed,
        Err(error) if error.is_data() => {
            return ContextRead::Unusable(format!(
                "is JSON but not a launcher context, which needs a string \
                 \"launcher\" field (line {}, column {})",
                error.line(),
                error.column()
            ));
        }
        Err(error) => {
            return ContextRead::Unusable(format!(
                "is not valid JSON (line {}, column {})",
                error.line(),
                error.column()
            ));
        }
    };
    // A launcher context describes a session, and sessions end. The hooks
    // reader has always applied a staleness bound; this one never did, so a
    // file written days earlier by an unrelated session kept deciding which
    // agent CLI ran (issue #1335).
    //
    // A file whose age cannot be known still fails closed (#1342), but it is
    // named, not passed over as old (#1525). `write_launcher_context` has
    // always written an RFC 3339 timestamp, so a file without one, or with one
    // in another format, was written by hand or by something else. However
    // recent it is, it will never be used, and saying nothing left the user
    // with no way to find out why.
    let Some(timestamp) = parsed.timestamp.as_deref() else {
        return ContextRead::Unusable("has no timestamp, so its age is unknown".to_string());
    };
    let Some(stale) = crate::launcher_context::rfc3339_timestamp_is_stale(timestamp) else {
        return ContextRead::Unusable("has a timestamp that is not RFC 3339".to_string());
    };
    if stale {
        debug!(
            path = %canonical.display(),
            timestamp = ?parsed.timestamp,
            "ignoring launcher context older than the staleness bound"
        );
        return ContextRead::Stale;
    }
    match validate_binary_name(&parsed.launcher) {
        Some(name) => ContextRead::Usable(name),
        None => ContextRead::Unusable(
            "does not name agy, amplifier, claude, codex, copilot or gemini as its launcher"
                .to_string(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_accepts_allowlisted_lowercase() {
        for name in ALLOWED_BINARIES {
            assert_eq!(validate_binary_name(name).as_deref(), Some(*name));
        }
    }

    #[test]
    fn validate_is_case_insensitive_returns_lowercase() {
        assert_eq!(validate_binary_name("CLAUDE").as_deref(), Some("claude"));
        assert_eq!(validate_binary_name("CoPiLoT").as_deref(), Some("copilot"));
    }

    #[test]
    fn validate_trims_whitespace() {
        assert_eq!(
            validate_binary_name("  claude  ").as_deref(),
            Some("claude")
        );
    }

    #[test]
    fn validate_rejects_dangerous_inputs() {
        for bad in &[
            "",
            "x",
            "claudex",
            "/bin/sh",
            "..",
            "../claude",
            "claude\n",
            "claude\t",
            "cla ude",
            "cla\0ude",
            "claude;rm",
            "rm -rf /",
        ] {
            assert!(
                validate_binary_name(bad).is_none(),
                "{bad:?} must be rejected"
            );
        }
    }

    #[test]
    fn validate_rejects_oversized_input() {
        let s = "a".repeat(ENV_VALUE_MAX_LEN + 1);
        assert!(validate_binary_name(&s).is_none());
    }

    #[test]
    fn allowlist_is_exactly_the_six_known_binaries() {
        let mut sorted = ALLOWED_BINARIES.to_vec();
        sorted.sort_unstable();
        assert_eq!(
            sorted,
            vec!["agy", "amplifier", "claude", "codex", "copilot", "gemini"]
        );
    }

    #[test]
    fn default_binary_is_copilot() {
        assert_eq!(DEFAULT_BINARY, "copilot");
    }

    // ---------------------------------------------------------------------
    // Issue #1335: the caller must be able to tell a supplied answer from a
    // guessed one. `resolve` alone cannot -- both return a bare String.
    // ---------------------------------------------------------------------

    #[test]
    fn source_labels_are_stable_and_distinct() {
        let labels = [
            ResolutionSource::Env.label(),
            ResolutionSource::UserConfig.label(),
            ResolutionSource::SessionMarker.label(),
            ResolutionSource::LauncherContext.label(),
            ResolutionSource::Default.label(),
        ];
        let unique: std::collections::HashSet<&&str> = labels.iter().collect();
        assert_eq!(labels.len(), unique.len());
        assert_eq!(ResolutionSource::Env.label(), "env");
    }

    // ---------------------------------------------------------------------
    // Issue #1335 -- precedence, tested through the pure `resolve_layers`
    // seam so the rule is exercised without touching env or filesystem.
    // ---------------------------------------------------------------------

    #[test]
    fn env_wins_over_everything() {
        let (name, source) = resolve_layers(Layers {
            env: Some("claude".into()),
            marker: Some("copilot".into()),
            persisted: Some("codex".into()),
            ..Layers::default()
        });
        assert_eq!(name, "claude");
        assert_eq!(source, ResolutionSource::Env);
        assert!(!source.is_inferred());
    }

    #[test]
    fn persisted_file_is_used_only_when_nothing_better_exists() {
        let (name, source) = resolve_layers(Layers {
            persisted: Some("codex".into()),
            ..Layers::default()
        });
        assert_eq!(name, "codex");
        assert_eq!(source, ResolutionSource::LauncherContext);
        assert!(source.is_inferred());
    }

    #[test]
    fn default_is_the_last_resort_and_is_marked_inferred() {
        let (name, source) = resolve_layers(Layers::default());
        assert_eq!(name, DEFAULT_BINARY);
        assert_eq!(source, ResolutionSource::Default);
        assert!(source.is_inferred());
    }

    // ---------------------------------------------------------------------
    // Trust boundary on the persisted layer.
    // ---------------------------------------------------------------------

    /// A context is only consulted while it is fresh, so the fixture has to
    /// carry a real timestamp. Writing one without it exercises the
    /// no-timestamp-is-stale path, not the walk-up these tests are about.
    fn write_launcher_context(dir: &Path, launcher: &str) {
        let runtime = dir.join(".claude").join("runtime");
        fs::create_dir_all(&runtime).unwrap();
        let now = chrono::Utc::now().to_rfc3339();
        fs::write(
            runtime.join("launcher_context.json"),
            format!(r#"{{"launcher":"{launcher}","timestamp":"{now}"}}"#),
        )
        .unwrap();
    }

    /// The launcher the persisted layer would answer with from `dir`.
    fn found_launcher(dir: &Path) -> Option<String> {
        lookup_persisted_launcher(dir).found.map(|(name, _)| name)
    }

    /// Workflow worktrees live under the system temp directory, which has no
    /// `.git` above it, so the walk-up used to reach `/tmp` -- where a
    /// five-day-old file written by an unrelated session was deciding the
    /// agent binary for every run beneath it.
    #[test]
    #[cfg(unix)]
    fn world_writable_ancestor_context_is_ignored() {
        use std::os::unix::fs::PermissionsExt;
        let shared = tempfile::tempdir().unwrap();
        fs::set_permissions(shared.path(), fs::Permissions::from_mode(0o1777)).unwrap();
        write_launcher_context(shared.path(), "copilot");
        let work = shared.path().join("work");
        fs::create_dir_all(&work).unwrap();
        fs::set_permissions(&work, fs::Permissions::from_mode(0o700)).unwrap();

        let lookup = lookup_persisted_launcher(&work);
        assert_eq!(
            lookup.found, None,
            "a context under a world-writable ancestor must not be consulted"
        );
        // It is still named, so the default's notice can say why it lost.
        let shared = shared.path().canonicalize().unwrap();
        assert_eq!(
            lookup.unusable,
            vec![UnusableContext {
                path: shared.join(".claude/runtime/launcher_context.json"),
                reason: format!(
                    "is under {}, which any user can write to, so it was not read",
                    shared.display()
                ),
            }]
        );
    }

    /// Crusty review of #1490 at 9b207c7e: a fresh, valid context in the very
    /// directory the walk starts from used to be dropped with only a `debug!`
    /// once that directory was world-writable. It is still not read, but it
    /// is named.
    #[test]
    #[cfg(unix)]
    fn a_context_in_a_world_writable_start_dir_is_named_not_read() {
        use std::os::unix::fs::PermissionsExt;
        let repo = tempfile::tempdir().unwrap();
        fs::create_dir_all(repo.path().join(".git")).unwrap();
        write_launcher_context(repo.path(), "claude");
        fs::set_permissions(repo.path(), fs::Permissions::from_mode(0o777)).unwrap();

        let lookup = lookup_persisted_launcher(repo.path());
        assert_eq!(lookup.found, None);
        let repo = repo.path().canonicalize().unwrap();
        assert_eq!(
            lookup.unusable,
            vec![UnusableContext {
                path: repo.join(".claude/runtime/launcher_context.json"),
                reason: format!(
                    "is under {}, which any user can write to, so it was not read",
                    repo.display()
                ),
            }]
        );
    }

    /// An untrusted directory with no context file in it stops the walk and
    /// names nothing: there is nothing the user could have expected to answer.
    #[test]
    #[cfg(unix)]
    fn an_untrusted_dir_without_a_context_names_nothing() {
        use std::os::unix::fs::PermissionsExt;
        let shared = tempfile::tempdir().unwrap();
        fs::set_permissions(shared.path(), fs::Permissions::from_mode(0o1777)).unwrap();
        let work = shared.path().join("work");
        fs::create_dir_all(&work).unwrap();
        fs::set_permissions(&work, fs::Permissions::from_mode(0o700)).unwrap();

        let lookup = lookup_persisted_launcher(&work);
        assert_eq!(lookup.found, None);
        assert!(lookup.unusable.is_empty(), "{:?}", lookup.unusable);
    }

    /// The boundary must not be so strict that ordinary installs break:
    /// `umask 002` leaves a user's own directories group-writable at 0775.
    #[test]
    #[cfg(unix)]
    fn group_writable_owned_ancestor_is_still_trusted() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        fs::set_permissions(root.path(), fs::Permissions::from_mode(0o775)).unwrap();
        write_launcher_context(root.path(), "codex");
        let work = root.path().join("repo");
        fs::create_dir_all(&work).unwrap();

        assert_eq!(found_launcher(&work).as_deref(), Some("codex"));
    }

    /// Issue #1342 / crusty B1. Symmetric writes let the persisted layer say
    /// "claude" for the first time. Without a marker layer above it, a Copilot
    /// session whose environment variable was lost would read a claude-written
    /// file and spawn the wrong binary -- a failure that could not exist while
    /// the file could only ever say copilot.
    #[test]
    fn a_live_session_marker_beats_a_file_written_by_another_vendor() {
        let (name, source) = resolve_layers(Layers {
            marker: Some("copilot".into()),
            persisted: Some("claude".into()),
            ..Layers::default()
        });
        assert_eq!(name, "copilot", "a copilot session must not spawn claude");
        assert_eq!(source, ResolutionSource::SessionMarker);

        let (name, source) = resolve_layers(Layers {
            marker: Some("claude".into()),
            persisted: Some("copilot".into()),
            ..Layers::default()
        });
        assert_eq!(
            name, "claude",
            "and a claude session must not spawn copilot"
        );
        assert_eq!(source, ResolutionSource::SessionMarker);
    }

    /// The requirement in the maintainer's words: "if started with `amplihack
    /// claude` you must stick with claude". With no environment variable and no
    /// file at all, the marker alone must carry it.
    #[test]
    fn a_session_marker_alone_decides_when_nothing_else_speaks() {
        let (name, source) = resolve_layers(Layers {
            marker: Some("claude".into()),
            ..Layers::default()
        });
        assert_eq!(name, "claude");
        assert_eq!(source, ResolutionSource::SessionMarker);
        assert!(!source.is_inferred(), "a live marker is not an inference");
    }

    // ---------------------------------------------------------------------
    // Issue #1481 -- the default-guess tag is bound to the value it describes.
    // ---------------------------------------------------------------------

    #[test]
    fn a_tag_matching_the_value_marks_it_as_a_guess() {
        assert!(is_default_guess(Some("copilot"), Some("default:copilot")));
        assert!(is_default_guess(Some(" Copilot "), Some("default:copilot")));
        // The tag's surrounding whitespace is trimmed too, as migrate.sh's
        // detect_cli does (tests/issue_1481_migrate_detect_cli_default_tag.sh).
        assert!(is_default_guess(Some("copilot"), Some(" default:copilot ")));
        // ...but not its inside, and not its case.
        assert!(!is_default_guess(Some("copilot"), Some("default: copilot")));
        assert!(!is_default_guess(Some("copilot"), Some("DEFAULT:copilot")));
    }

    /// Every step of a default-guess run inherits the tag. A step that then
    /// names a binary on purpose has made a choice the stale tag must not veto.
    #[test]
    fn a_tag_describing_a_different_binary_does_not_veto_an_explicit_choice() {
        assert!(!is_default_guess(Some("codex"), Some("default:copilot")));
    }

    #[test]
    fn a_bare_or_unknown_tag_is_not_a_guess() {
        assert!(!is_default_guess(Some("copilot"), Some("default")));
        assert!(!is_default_guess(Some("copilot"), Some("session_marker")));
        assert!(!is_default_guess(Some("copilot"), None));
        assert!(!is_default_guess(None, Some("default:copilot")));
    }

    const COPILOT_CLI: SessionMarker = SessionMarker {
        variable: "COPILOT_CLI",
        binary: "copilot",
    };

    /// The tag `agent-binary --shell` writes reads back as the marker it
    /// names, and is never taken for a guess: layer 1 still honours the value.
    #[test]
    fn a_tmux_server_tag_names_its_marker_and_is_not_a_guess() {
        let tag = tmux_server_marker_tag(COPILOT_CLI);
        assert_eq!(tag, "tmux_server:COPILOT_CLI");
        assert_eq!(
            tmux_server_marker(Some("copilot"), Some(&tag)),
            Some(COPILOT_CLI)
        );
        assert_eq!(
            tmux_server_marker(Some(" Copilot "), Some(" tmux_server:COPILOT_CLI ")),
            Some(COPILOT_CLI)
        );
        assert!(!is_default_guess(Some("copilot"), Some(&tag)));
        for &(variable, binary) in SESSION_MARKERS {
            let marker = SessionMarker { variable, binary };
            assert_eq!(
                tmux_server_marker(Some(binary), Some(&tmux_server_marker_tag(marker))),
                Some(marker),
                "{variable}"
            );
        }
    }

    /// A tag describes only the value it was handed on with. A binary set
    /// later, a variable that is no marker, or another tag says nothing.
    #[test]
    fn a_tmux_server_tag_for_anything_else_names_no_marker() {
        let tag = tmux_server_marker_tag(COPILOT_CLI);
        assert_eq!(tmux_server_marker(Some("claude"), Some(&tag)), None);
        assert_eq!(tmux_server_marker(None, Some(&tag)), None);
        assert_eq!(tmux_server_marker(Some("copilot"), None), None);
        for other in [
            "tmux_server:PATH",
            "tmux_server:",
            "tmux_server",
            "tmux_serverCOPILOT_CLI",
            "tmux_server: COPILOT_CLI",
            "default:copilot",
            "",
        ] {
            assert_eq!(
                tmux_server_marker(Some("copilot"), Some(other)),
                None,
                "{other:?}"
            );
        }
    }

    /// An explicit override still wins over everything, including the marker.
    #[test]
    fn env_still_beats_the_session_marker() {
        let (name, source) = resolve_layers(Layers {
            env: Some("codex".into()),
            marker: Some("claude".into()),
            persisted: Some("copilot".into()),
            ..Layers::default()
        });
        assert_eq!(name, "codex");
        assert_eq!(source, ResolutionSource::Env);
    }

    // ---------------------------------------------------------------------
    // Issue #1525 -- an unusable launcher context is reported, not dropped.
    // ---------------------------------------------------------------------

    /// Write `body` as the launcher context in `dir`, returning its path.
    fn write_raw_context(dir: &Path, body: &str) -> PathBuf {
        let runtime = dir.join(".claude").join("runtime");
        fs::create_dir_all(&runtime).unwrap();
        let path = runtime.join("launcher_context.json");
        fs::write(&path, body).unwrap();
        path
    }

    fn read_raw(body: &str) -> ContextRead {
        let dir = tempfile::tempdir().unwrap();
        let path = write_raw_context(dir.path(), body);
        read_launcher_field(&path, dir.path())
    }

    #[test]
    fn an_empty_context_is_unusable_and_says_so() {
        assert_eq!(read_raw(""), ContextRead::Unusable("is empty".into()));
        assert_eq!(read_raw(" \n\t"), ContextRead::Unusable("is empty".into()));
    }

    #[test]
    fn a_context_that_is_not_json_is_unusable_with_a_position() {
        let ContextRead::Unusable(reason) = read_raw("{\"launcher\": claude") else {
            panic!("invalid JSON must be unusable");
        };
        assert!(
            reason.starts_with("is not valid JSON (line 1, column"),
            "{reason}"
        );
    }

    /// serde_json would quote the input in its message; the reason must not,
    /// because it ends up on a terminal.
    #[test]
    fn a_json_context_of_the_wrong_shape_is_unusable_and_not_echoed() {
        for body in [
            r#"{"timestamp":"2026-01-01T00:00:00Z"}"#,
            r#"{"launcher":5}"#,
            r#""\u001b[31mclaude""#,
        ] {
            let ContextRead::Unusable(reason) = read_raw(body) else {
                panic!("{body:?} must be unusable");
            };
            assert!(
                reason.starts_with("is JSON but not a launcher context"),
                "{reason}"
            );
            assert!(
                !reason.contains("claude") && !reason.contains('\u{1b}'),
                "{reason}"
            );
        }
    }

    #[test]
    fn a_fresh_context_naming_no_known_cli_is_unusable() {
        let now = chrono::Utc::now().to_rfc3339();
        assert_eq!(
            read_raw(&format!(r#"{{"launcher":"vim","timestamp":"{now}"}}"#)),
            ContextRead::Unusable(
                "does not name agy, amplifier, claude, codex, copilot or gemini as its launcher"
                    .into()
            )
        );
    }

    /// Sessions end; an old file is expected, not broken, and is not reported.
    #[test]
    fn a_stale_context_is_stale_not_unusable() {
        assert_eq!(
            read_raw(r#"{"launcher":"claude","timestamp":"2001-01-01T00:00:00Z"}"#),
            ContextRead::Stale
        );
    }

    /// Issue #1525 review: a file whose age cannot be known is still not used,
    /// but it is named. It used to be passed over as stale, with nothing to
    /// say which file was skipped or why, while migrate.sh's `date -d` read
    /// the same "2026-10-04 13:13:46" as fresh and answered `claude`.
    #[test]
    fn a_context_whose_age_cannot_be_known_is_unusable_not_stale() {
        let no_timestamp = ContextRead::Unusable("has no timestamp, so its age is unknown".into());
        assert_eq!(read_raw(r#"{"launcher":"claude"}"#), no_timestamp);
        assert_eq!(
            read_raw(r#"{"launcher":"claude","timestamp":null}"#),
            no_timestamp
        );

        let not_rfc3339 = ContextRead::Unusable("has a timestamp that is not RFC 3339".into());
        let now = chrono::Utc::now();
        for timestamp in [
            // No offset: the case from the review.
            now.format("%Y-%m-%d %H:%M:%S").to_string(),
            now.format("%Y-%m-%dT%H:%M:%S").to_string(),
            // Offset without a colon.
            now.format("%Y-%m-%dT%H:%M:%S+0000").to_string(),
            now.format("%s").to_string(),
            String::new(),
            "yesterday".to_string(),
            // Out of range.
            "2026-02-30T00:00:00Z".to_string(),
            "2026-10-04T24:00:00Z".to_string(),
            "2026-10-04T13:13:46+24:00".to_string(),
        ] {
            assert_eq!(
                read_raw(&format!(
                    r#"{{"launcher":"claude","timestamp":"{timestamp}"}}"#
                )),
                not_rfc3339,
                "{timestamp:?}"
            );
        }
    }

    /// The forms chrono's RFC 3339 parser accepts. migrate.sh's `detect_cli`
    /// gets this rule by asking `amplihack agent-binary`, not from a copy.
    #[test]
    fn a_fresh_context_in_any_rfc3339_form_is_usable() {
        let now = chrono::Utc::now();
        for timestamp in [
            now.to_rfc3339(),
            now.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
            now.format("%Y-%m-%dt%H:%M:%Sz").to_string(),
            now.format("%Y-%m-%d %H:%M:%S+00:00").to_string(),
            now.format("%Y-%m-%dT%H:%M:%S.%f-00:00").to_string(),
        ] {
            assert_eq!(
                read_raw(&format!(
                    r#"{{"launcher":"claude","timestamp":"{timestamp}"}}"#
                )),
                ContextRead::Usable("claude".into()),
                "{timestamp:?}"
            );
        }
    }

    #[test]
    fn an_oversized_context_is_unusable() {
        let body = format!(
            r#"{{"launcher":"claude","pad":"{}"}}"#,
            "x".repeat(LAUNCHER_CONTEXT_MAX_BYTES as usize)
        );
        assert_eq!(
            read_raw(&body),
            ContextRead::Unusable("is larger than the 64 KiB limit".into())
        );
    }

    /// The fall-through is kept: a bad file nearer the start does not stop the
    /// walk-up. But the bad file is recorded, and the file that did answer is
    /// the one reported -- not a fixed relative path that names neither.
    #[test]
    fn the_walk_up_records_a_bad_file_and_names_the_one_that_answered() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join(".git")).unwrap();
        write_launcher_context(root.path(), "codex");
        let sub = root.path().join("sub");
        let bad = write_raw_context(&sub, "");

        let lookup = lookup_persisted_launcher(&sub);
        let (name, path) = lookup.found.expect("the ancestor still answers");
        assert_eq!(name, "codex");
        assert_eq!(
            path,
            root.path()
                .canonicalize()
                .unwrap()
                .join(".claude/runtime/launcher_context.json")
        );
        assert_eq!(
            lookup.unusable,
            vec![UnusableContext {
                path: sub
                    .canonicalize()
                    .unwrap()
                    .join(".claude/runtime/launcher_context.json"),
                reason: "is empty".into(),
            }]
        );
        assert!(bad.exists());
    }

    // ---------------------------------------------------------------------
    // Crusty review of #1490 at baaafb18 -- a value amplihack exported to
    // describe a session ranks with the session markers, not above them.
    // ---------------------------------------------------------------------

    const CLAUDECODE: SessionMarker = SessionMarker {
        variable: "CLAUDECODE",
        binary: "claude",
    };

    fn described(binary: &'static str) -> SessionMarker {
        SessionMarker {
            variable: SOURCE_ENV,
            binary,
        }
    }

    /// The tag is bound to the value it was exported with, like the guess tag.
    #[test]
    fn a_session_tag_describes_only_its_own_value() {
        assert_eq!(session_tag("copilot"), "session:copilot");
        assert_eq!(
            session_described(Some("copilot"), Some("session:copilot")),
            Some(described("copilot"))
        );
        assert_eq!(
            session_described(Some(" Copilot "), Some(" session:copilot ")),
            Some(described("copilot"))
        );
        // A value set after the tag is an instruction.
        assert_eq!(
            session_described(Some("claude"), Some("session:copilot")),
            None
        );
        for tag in [
            "session",
            "session:",
            "session: copilot",
            "SESSION:copilot",
            "default:copilot",
            "tmux_server:COPILOT_CLI",
            "",
        ] {
            assert_eq!(
                session_described(Some("copilot"), Some(tag)),
                None,
                "{tag:?}"
            );
        }
        assert_eq!(session_described(None, Some("session:copilot")), None);
        assert_eq!(session_described(Some("copilot"), None), None);
        assert_eq!(session_described(Some("vim"), Some("session:vim")), None);
        // Not a guess either: nothing skips it as one.
        assert!(!is_default_guess(Some("copilot"), Some("session:copilot")));
    }

    /// Crusty's reproduction: a Claude Code session in a pane of a server an
    /// `amplihack copilot` agent started holds `CLAUDECODE` and the server's
    /// `session:copilot`. The live Claude marker answers.
    #[test]
    fn a_live_marker_outranks_a_description_of_a_cli_listed_after_it() {
        assert_eq!(
            rank_session_markers(Some(CLAUDECODE), Some(described("copilot"))),
            Some(CLAUDECODE)
        );
        let copilot_cli = SessionMarker {
            variable: "COPILOT_CLI",
            binary: "copilot",
        };
        for binary in ["copilot", "codex", "amplifier"] {
            assert_eq!(
                rank_session_markers(Some(copilot_cli), Some(described(binary))),
                Some(copilot_cli),
                "{binary}"
            );
        }
        assert_eq!(
            rank_session_markers(Some(CLAUDECODE), Some(described("claude"))),
            Some(CLAUDECODE)
        );
    }

    /// `recipe run` unsets `CLAUDECODE` for its steps and hands them
    /// `session:claude`. A Copilot marker the tmux server put in the pane must
    /// not take the steps over.
    #[test]
    fn a_description_outranks_a_marker_of_a_cli_listed_after_it() {
        let copilot_cli = SessionMarker {
            variable: "COPILOT_CLI",
            binary: "copilot",
        };
        assert_eq!(
            rank_session_markers(Some(copilot_cli), Some(described("claude"))),
            Some(described("claude"))
        );
    }

    /// With no live marker, the description answers for any CLI, including
    /// the ones that export no marker of their own.
    #[test]
    fn a_description_alone_answers() {
        for &binary in ALLOWED_BINARIES {
            assert_eq!(
                rank_session_markers(None, Some(described(binary))),
                Some(described(binary))
            );
        }
        assert_eq!(rank_session_markers(None, None), None);
        assert_eq!(
            rank_session_markers(Some(CLAUDECODE), None),
            Some(CLAUDECODE)
        );
    }

    /// Only an instruction is exported untagged.
    #[test]
    fn only_an_explicit_answer_is_exported_untagged() {
        assert_eq!(export_tag("claude", ResolutionSource::Env), None);
        assert_eq!(
            export_tag("claude", ResolutionSource::SessionMarker).as_deref(),
            Some("session:claude")
        );
        assert_eq!(
            export_tag("codex", ResolutionSource::LauncherContext).as_deref(),
            Some("session:codex")
        );
        assert_eq!(
            export_tag("copilot", ResolutionSource::Default).as_deref(),
            Some("default:copilot")
        );
    }

    /// The hand-off names the tag's variable when a server-held description
    /// answered, and the far side reads it back for whatever binary it names.
    #[test]
    fn a_tmux_server_tag_can_name_the_session_tag() {
        let tag = tmux_server_marker_tag(described("codex"));
        assert_eq!(tag, "tmux_server:AMPLIHACK_AGENT_BINARY_SOURCE");
        for &binary in ALLOWED_BINARIES {
            assert_eq!(
                tmux_server_marker(Some(binary), Some(&tag)),
                Some(described(binary))
            );
        }
        assert_eq!(tmux_server_marker(Some("vim"), Some(&tag)), None);
        assert_eq!(
            tmux_server_marker(Some("codex"), Some("tmux_server:AMPLIHACK_AGENT_BINARY")),
            None
        );
    }

    /// A launcher strips every marker of every other CLI, and none of its own.
    #[test]
    fn other_clis_markers_are_every_marker_but_the_launched_clis() {
        let claude: Vec<_> = other_clis_markers("claude").collect();
        assert!(claude.contains(&"COPILOT_CLI"), "{claude:?}");
        assert!(!claude.contains(&"CLAUDECODE"), "{claude:?}");
        let copilot: Vec<_> = other_clis_markers("copilot").collect();
        assert!(copilot.contains(&"CLAUDECODE"), "{copilot:?}");
        assert!(copilot.contains(&"CLAUDE_CODE_ENTRYPOINT"), "{copilot:?}");
        assert!(!copilot.contains(&"COPILOT_CLI"), "{copilot:?}");
        for tool in ["codex", "amplifier"] {
            assert_eq!(
                other_clis_markers(tool).count(),
                SESSION_MARKERS.len(),
                "{tool}"
            );
        }
    }

    /// A stale file is passed over without being listed.
    #[test]
    fn the_walk_up_does_not_list_a_stale_file() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join(".git")).unwrap();
        write_raw_context(
            root.path(),
            r#"{"launcher":"claude","timestamp":"2001-01-01T00:00:00Z"}"#,
        );
        let lookup = lookup_persisted_launcher(root.path());
        assert!(lookup.found.is_none());
        assert!(lookup.unusable.is_empty(), "{:?}", lookup.unusable);
    }

    // ---------------------------------------------------------------------
    // Issue #3819 -- gemini is an agent binary on a par with codex.
    // ---------------------------------------------------------------------

    #[test]
    fn gemini_is_accepted_and_lowercased() {
        assert_eq!(validate_binary_name("gemini").as_deref(), Some("gemini"));
        assert_eq!(validate_binary_name(" Gemini ").as_deref(), Some("gemini"));
        assert!(validate_binary_name("gemini-cli").is_none());
    }

    /// Each layer that can name a binary can name gemini, in the usual order.
    #[test]
    fn every_layer_can_name_gemini() {
        let (name, source) = resolve_layers(Layers {
            env: Some("gemini".into()),
            marker: Some("claude".into()),
            ..Layers::default()
        });
        assert_eq!((name.as_str(), source), ("gemini", ResolutionSource::Env));
        let (name, source) = resolve_layers(Layers {
            marker: Some("gemini".into()),
            user_config: Some("codex".into()),
            ..Layers::default()
        });
        assert_eq!(
            (name.as_str(), source),
            ("gemini", ResolutionSource::SessionMarker)
        );
        let (name, source) = resolve_layers(Layers {
            user_config: Some("gemini".into()),
            persisted: Some("copilot".into()),
            ..Layers::default()
        });
        assert_eq!(
            (name.as_str(), source),
            ("gemini", ResolutionSource::UserConfig)
        );
    }

    /// Gemini gives its shell children `GEMINI_CLI` and its hooks
    /// `GEMINI_PROJECT_DIR` plus `CLAUDE_PROJECT_DIR`. A hook must find a
    /// gemini marker before the Claude alias; a live Claude session still
    /// answers first through `CLAUDECODE`.
    #[test]
    fn gemini_markers_sit_before_the_claude_project_dir_alias() {
        let at = |name: &str| {
            SESSION_MARKERS
                .iter()
                .position(|&(variable, _)| variable == name)
                .unwrap_or_else(|| panic!("{name} is not a session marker"))
        };
        assert!(SESSION_MARKERS.contains(&("GEMINI_CLI", "gemini")));
        assert!(SESSION_MARKERS.contains(&("GEMINI_PROJECT_DIR", "gemini")));
        for gemini in ["GEMINI_CLI", "GEMINI_PROJECT_DIR"] {
            assert!(at(gemini) < at("CLAUDE_PROJECT_DIR"), "{gemini}");
            assert!(at(gemini) > at("CLAUDECODE"), "{gemini}");
        }
        let hook =
            first_live_marker(|name| matches!(name, "GEMINI_PROJECT_DIR" | "CLAUDE_PROJECT_DIR"));
        assert_eq!(hook.map(|m| m.binary), Some("gemini"));
        let nested = first_live_marker(|name| matches!(name, "GEMINI_CLI" | "CLAUDECODE"));
        assert_eq!(nested.map(|m| m.binary), Some("claude"));
    }

    /// A gemini launcher strips every other CLI's markers and keeps its own,
    /// and every other launcher strips the gemini markers.
    #[test]
    fn launchers_strip_gemini_markers_like_any_other() {
        let gemini: Vec<_> = other_clis_markers("gemini").collect();
        assert!(gemini.contains(&"CLAUDECODE"), "{gemini:?}");
        assert!(gemini.contains(&"CLAUDE_PROJECT_DIR"), "{gemini:?}");
        assert!(gemini.contains(&"COPILOT_CLI"), "{gemini:?}");
        assert!(!gemini.contains(&"GEMINI_CLI"), "{gemini:?}");
        assert!(!gemini.contains(&"GEMINI_PROJECT_DIR"), "{gemini:?}");
        for tool in ["claude", "copilot", "codex", "amplifier"] {
            let others: Vec<_> = other_clis_markers(tool).collect();
            assert!(others.contains(&"GEMINI_CLI"), "{tool}");
            assert!(others.contains(&"GEMINI_PROJECT_DIR"), "{tool}");
        }
    }

    /// `session:gemini` ranks with the gemini markers: after Claude's, ahead
    /// of Copilot's.
    #[test]
    fn a_gemini_description_ranks_between_claude_and_copilot() {
        let copilot_cli = SessionMarker {
            variable: "COPILOT_CLI",
            binary: "copilot",
        };
        assert_eq!(
            rank_session_markers(Some(copilot_cli), Some(described("gemini"))),
            Some(described("gemini"))
        );
        assert_eq!(
            rank_session_markers(Some(CLAUDECODE), Some(described("gemini"))),
            Some(CLAUDECODE)
        );
        let entrypoint = SessionMarker {
            variable: "CLAUDE_CODE_ENTRYPOINT",
            binary: "claude",
        };
        assert_eq!(
            rank_session_markers(Some(entrypoint), Some(described("gemini"))),
            Some(entrypoint)
        );
        assert_eq!(
            export_tag("gemini", ResolutionSource::SessionMarker).as_deref(),
            Some("session:gemini")
        );
    }

    // ---------------------------------------------------------------------
    // Issue #3827 -- agy, Google's Antigravity CLI, is an agent binary.
    // ---------------------------------------------------------------------

    #[test]
    fn agy_is_accepted_and_lowercased() {
        assert_eq!(validate_binary_name("agy").as_deref(), Some("agy"));
        assert_eq!(validate_binary_name(" AGY ").as_deref(), Some("agy"));
        assert!(validate_binary_name("antigravity").is_none());
    }

    #[test]
    fn every_layer_can_name_agy() {
        let (name, source) = resolve_layers(Layers {
            env: Some("agy".into()),
            ..Layers::default()
        });
        assert_eq!((name.as_str(), source), ("agy", ResolutionSource::Env));
        let (name, source) = resolve_layers(Layers {
            marker: Some("agy".into()),
            ..Layers::default()
        });
        assert_eq!(
            (name.as_str(), source),
            ("agy", ResolutionSource::SessionMarker)
        );
        let (name, source) = resolve_layers(Layers {
            user_config: Some("agy".into()),
            ..Layers::default()
        });
        assert_eq!(
            (name.as_str(), source),
            ("agy", ResolutionSource::UserConfig)
        );
    }

    /// agy 1.6.1 gives its hook commands ANTIGRAVITY_CONVERSATION_ID and no
    /// GEMINI_* or CLAUDE_* variable (the gate evidence on #4014). The marker
    /// ranks above the gemini markers and below CLAUDECODE.
    #[test]
    fn the_agy_marker_ranks_above_gemini_and_below_claudecode() {
        let at = |name: &str| {
            SESSION_MARKERS
                .iter()
                .position(|&(variable, _)| variable == name)
                .unwrap_or_else(|| panic!("{name} is not a marker"))
        };
        assert!(SESSION_MARKERS.contains(&("ANTIGRAVITY_CONVERSATION_ID", "agy")));
        assert!(at("ANTIGRAVITY_CONVERSATION_ID") < at("GEMINI_CLI"));
        assert!(at("ANTIGRAVITY_CONVERSATION_ID") > at("CLAUDECODE"));
        let live =
            first_live_marker(|name| matches!(name, "ANTIGRAVITY_CONVERSATION_ID" | "GEMINI_CLI"));
        assert_eq!(live.map(|m| m.binary), Some("agy"));
    }

    #[test]
    fn launchers_strip_agy_markers_like_any_other() {
        let agy: Vec<_> = other_clis_markers("agy").collect();
        assert!(agy.contains(&"CLAUDECODE"), "{agy:?}");
        assert!(agy.contains(&"GEMINI_CLI"), "{agy:?}");
        assert!(!agy.contains(&"ANTIGRAVITY_CONVERSATION_ID"), "{agy:?}");
        for tool in ["claude", "copilot", "codex", "gemini", "amplifier"] {
            let others: Vec<_> = other_clis_markers(tool).collect();
            assert!(others.contains(&"ANTIGRAVITY_CONVERSATION_ID"), "{tool}");
        }
    }

    #[test]
    fn an_agy_description_ranks_between_claude_and_gemini() {
        let gemini_cli = SessionMarker {
            variable: "GEMINI_CLI",
            binary: "gemini",
        };
        assert_eq!(
            rank_session_markers(Some(gemini_cli), Some(described("agy"))),
            Some(described("agy"))
        );
        assert_eq!(
            rank_session_markers(Some(CLAUDECODE), Some(described("agy"))),
            Some(CLAUDECODE)
        );
        assert_eq!(
            export_tag("agy", ResolutionSource::SessionMarker).as_deref(),
            Some("session:agy")
        );
    }
}
