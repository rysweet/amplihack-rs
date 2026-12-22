//! R4: Single source-of-truth flag matrix for agent binary nested-flag deltas.
//!
//! Maps per-binary capabilities and flags so that command builders can consult
//! a canonical matrix instead of scattering flag knowledge across modules.

// ---------------------------------------------------------------------------
// Agent binary enum
// ---------------------------------------------------------------------------

/// The supported agent binaries that amplihack can launch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AgentBinary {
    Claude,
    Copilot,
    Codex,
    Amplifier,
    Gemini,
    Agy,
}

impl AgentBinary {
    /// Returns the env var value used for `AMPLIHACK_AGENT_BINARY`.
    pub fn env_value(&self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Copilot => "copilot",
            Self::Codex => "codex",
            Self::Amplifier => "amplifier",
            Self::Gemini => "gemini",
            Self::Agy => "agy",
        }
    }
}

impl std::fmt::Display for AgentBinary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.env_value())
    }
}

// ---------------------------------------------------------------------------
// FlagSet — the canonical flag collection for a binary
// ---------------------------------------------------------------------------

/// Canonical set of flags and capabilities for an agent binary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlagSet {
    /// Binary type this flag set is for.
    pub binary: AgentBinary,
    /// Accepts the operating contract through `--append-system-prompt-file
    /// <path>`, which needs Claude Code 2.1.319 or later.
    ///
    /// amplihack never emits the text form (`--append-system-prompt <text>`):
    /// text in argv is visible in `/proc/<pid>/cmdline`, and one
    /// `pkill -f` matching a phrase in it ended 34 sessions (issue #2030).
    /// The launch path in `amplihack-cli` writes the contract to a 0600 file
    /// under the amplihack home and passes its path; an older CLI fails the
    /// launch with the required version instead of falling back to argv.
    pub supports_append_prompt: bool,
    /// Supports `--add-dir <path>`.
    pub supports_add_dir: bool,
    /// Supports `--model <name>`.
    pub supports_model: bool,
    /// Supports `--dangerously-skip-permissions`.
    pub supports_skip_permissions: bool,
    /// Supports `--resume` / `--continue`.
    pub supports_resume: bool,
    /// Supports `--print` (non-interactive mode).
    pub supports_print: bool,
    /// Supports `--allow-all-tools` (Copilot-specific).
    pub supports_allow_all_tools: bool,
    /// Accepts a `--remote` launch flag. False for every binary, Copilot
    /// included: Copilot CLI 1.0.105 removed `--remote` and `--no-remote` and
    /// refuses to start when given either, so a remote session is turned on
    /// inside Copilot with `/remote on` and off with `/remote off` (issue
    /// #1744). Gating a launch flag on this field must never add `--remote`.
    pub supports_remote: bool,
    /// Supports structured argv task-prompt delivery.
    pub supports_prompt_argv: bool,
    /// Supports task-prompt tempfile delivery through a verified CLI contract.
    pub supports_prompt_tempfile: bool,
    /// Supports task-prompt stdin delivery through a verified CLI contract.
    pub supports_prompt_stdin: bool,
    /// Accepts one short argument telling the agent to read its task prompt
    /// from a file (issue #1570). Used for agents with no stdin contract.
    pub supports_prompt_file_reference: bool,
    /// Verified task-prompt tempfile flag, when supported.
    pub prompt_tempfile_flag: Option<&'static str>,
    /// The env var name set to identify the agent binary in nested sessions.
    pub agent_binary_env: &'static str,
}

// ---------------------------------------------------------------------------
// Matrix lookup
// ---------------------------------------------------------------------------

/// Return the canonical `FlagSet` for a given agent binary.
pub fn flags_for(binary: AgentBinary) -> FlagSet {
    match binary {
        AgentBinary::Claude => FlagSet {
            binary: AgentBinary::Claude,
            supports_append_prompt: true,
            supports_add_dir: true,
            supports_model: true,
            supports_skip_permissions: true,
            supports_resume: true,
            supports_print: true,
            supports_allow_all_tools: false,
            supports_remote: false,
            supports_prompt_argv: true,
            supports_prompt_tempfile: false,
            supports_prompt_stdin: true,
            supports_prompt_file_reference: false,
            prompt_tempfile_flag: None,
            agent_binary_env: "AMPLIHACK_AGENT_BINARY",
        },
        AgentBinary::Copilot => FlagSet {
            binary: AgentBinary::Copilot,
            supports_append_prompt: false,
            supports_add_dir: false,
            supports_model: true,
            supports_skip_permissions: false,
            supports_resume: false,
            supports_print: false,
            supports_allow_all_tools: true,
            supports_remote: false,
            supports_prompt_argv: true,
            supports_prompt_tempfile: false,
            supports_prompt_stdin: false,
            supports_prompt_file_reference: true,
            prompt_tempfile_flag: None,
            agent_binary_env: "AMPLIHACK_AGENT_BINARY",
        },
        AgentBinary::Codex => FlagSet {
            binary: AgentBinary::Codex,
            supports_append_prompt: false,
            supports_add_dir: true,
            supports_model: true,
            supports_skip_permissions: false,
            supports_resume: true,
            supports_print: false,
            supports_allow_all_tools: false,
            supports_remote: false,
            supports_prompt_argv: true,
            supports_prompt_tempfile: false,
            // `codex exec -` reads the prompt from stdin; interactive Codex
            // clears stdin at the call site and takes the pointer (#2030).
            supports_prompt_stdin: true,
            supports_prompt_file_reference: true,
            prompt_tempfile_flag: None,
            agent_binary_env: "AMPLIHACK_AGENT_BINARY",
        },
        AgentBinary::Amplifier => FlagSet {
            binary: AgentBinary::Amplifier,
            supports_append_prompt: false,
            supports_add_dir: false,
            supports_model: false,
            supports_skip_permissions: false,
            supports_resume: false,
            supports_print: false,
            supports_allow_all_tools: false,
            supports_remote: false,
            supports_prompt_argv: true,
            supports_prompt_tempfile: false,
            supports_prompt_stdin: false,
            supports_prompt_file_reference: true,
            prompt_tempfile_flag: None,
            agent_binary_env: "AMPLIHACK_AGENT_BINARY",
        },
        // Gemini CLI 0.74.0 (`gemini --help`, frozen in the launch fixtures):
        // `--include-directories` stands in for `--add-dir`, `-m/--model`,
        // `-r/--resume`, `-y`/`--approval-mode yolo` and `-p` for a headless
        // run. amplihack sends the task prompt as a short pointer to a 0600
        // file, as for Copilot, so no prompt text reaches argv (#2030).
        AgentBinary::Gemini => FlagSet {
            binary: AgentBinary::Gemini,
            supports_append_prompt: false,
            supports_add_dir: true,
            supports_model: true,
            supports_skip_permissions: false,
            supports_resume: true,
            supports_print: false,
            supports_allow_all_tools: false,
            supports_remote: false,
            supports_prompt_argv: true,
            supports_prompt_tempfile: false,
            supports_prompt_stdin: false,
            supports_prompt_file_reference: true,
            prompt_tempfile_flag: None,
            agent_binary_env: "AMPLIHACK_AGENT_BINARY",
        },
        // agy 1.6.1 (`agy --help`, frozen in the launch fixtures): `--add-dir`,
        // `--model`, `--conversation`/`--continue`, `-p`/`--print` for a
        // headless run and `--dangerously-skip-permissions`. amplihack sends
        // the task prompt as a short pointer to a 0600 file, as for Gemini,
        // so no prompt text reaches argv (#2030).
        AgentBinary::Agy => FlagSet {
            binary: AgentBinary::Agy,
            supports_append_prompt: false,
            supports_add_dir: true,
            supports_model: true,
            supports_skip_permissions: true,
            supports_resume: true,
            supports_print: true,
            supports_allow_all_tools: false,
            supports_remote: false,
            supports_prompt_argv: true,
            supports_prompt_tempfile: false,
            supports_prompt_stdin: false,
            supports_prompt_file_reference: true,
            prompt_tempfile_flag: None,
            agent_binary_env: "AMPLIHACK_AGENT_BINARY",
        },
    }
}

/// Return prompt-delivery capabilities for a binary.
pub fn prompt_delivery_caps_for(
    binary: AgentBinary,
) -> amplihack_utils::prompt_delivery::DeliveryCaps {
    let flags = flags_for(binary);
    amplihack_utils::prompt_delivery::DeliveryCaps {
        supports_argv: flags.supports_prompt_argv,
        supports_tempfile: flags.supports_prompt_tempfile,
        supports_stdin: flags.supports_prompt_stdin,
        supports_file_reference: flags.supports_prompt_file_reference,
        tempfile_flag: flags.prompt_tempfile_flag,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromptDeliveryReport {
    pub requested: amplihack_utils::prompt_delivery::PromptDelivery,
    pub entries: Vec<PromptDeliveryReportEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromptDeliveryReportEntry {
    pub binary: AgentBinary,
    pub caps: amplihack_utils::prompt_delivery::DeliveryCaps,
    /// `None` when no channel keeps the prompt out of argv: a spawn fails
    /// with `NoSafeChannel`, and doctor shows "unavailable" (#2030).
    pub effective_mode: Option<amplihack_utils::prompt_delivery::DeliveryMode>,
    pub warning: String,
    pub note: String,
}

/// Build deterministic prompt-delivery diagnostics for doctor output.
///
/// Uses the same [`amplihack_utils::prompt_delivery::try_select_mode`] as
/// spawn sites, so the report never shows a channel a spawn would refuse.
pub fn prompt_delivery_report_for(
    requested: amplihack_utils::prompt_delivery::PromptDelivery,
) -> PromptDeliveryReport {
    let entries = ALL_BINARIES
        .iter()
        .copied()
        .map(|binary| {
            let caps = prompt_delivery_caps_for(binary);
            let effective_mode =
                amplihack_utils::prompt_delivery::try_select_mode(requested, &caps).ok();
            PromptDeliveryReportEntry {
                binary,
                caps,
                effective_mode,
                warning: warning_for(requested, effective_mode, &caps),
                note: note_for(binary),
            }
        })
        .collect();
    PromptDeliveryReport { requested, entries }
}

fn warning_for(
    requested: amplihack_utils::prompt_delivery::PromptDelivery,
    effective: Option<amplihack_utils::prompt_delivery::DeliveryMode>,
    caps: &amplihack_utils::prompt_delivery::DeliveryCaps,
) -> String {
    use amplihack_utils::prompt_delivery::PromptDelivery;
    let unsupported = match requested {
        // #2030 R1.2: an `Argv` request is treated as `Auto`, not degraded.
        PromptDelivery::Auto | PromptDelivery::Argv => false,
        PromptDelivery::Tempfile => !caps.supports_tempfile,
        PromptDelivery::Stdin => !caps.supports_stdin,
    };
    if !unsupported {
        return String::new();
    }
    format!(
        "requested {} is unsupported; degrading to {}",
        prompt_delivery_name(requested),
        effective_mode_name(effective)
    )
}

fn note_for(binary: AgentBinary) -> String {
    match binary {
        AgentBinary::Claude => {
            "task prompts go to `claude -p` on stdin; the contract goes through --append-system-prompt-file (2.1.319+)".to_string()
        }
        AgentBinary::Copilot => {
            "no prompt-file or stdin contract; task prompts are passed as a file reference"
                .to_string()
        }
        AgentBinary::Codex => {
            "interactive: file reference, terminal stdin; exec: complete stdin via -, resume subcommand".to_string()
        }
        AgentBinary::Amplifier => {
            "Amplifier has no prompt-file or stdin contract; task prompts are passed as a positional file reference".to_string()
        }
        AgentBinary::Gemini => {
            "task prompts go to `gemini -p` as a pointer to a 0600 file; no prompt text in argv".to_string()
        }
        AgentBinary::Agy => {
            "task prompts go to `agy -p` as a pointer to a 0600 file; no prompt text in argv".to_string()
        }
    }
}

pub fn prompt_delivery_name(
    mode: amplihack_utils::prompt_delivery::PromptDelivery,
) -> &'static str {
    match mode {
        amplihack_utils::prompt_delivery::PromptDelivery::Auto => "auto",
        amplihack_utils::prompt_delivery::PromptDelivery::Argv => "argv",
        amplihack_utils::prompt_delivery::PromptDelivery::Tempfile => "tempfile",
        amplihack_utils::prompt_delivery::PromptDelivery::Stdin => "stdin",
    }
}

pub fn delivery_mode_name(mode: amplihack_utils::prompt_delivery::DeliveryMode) -> &'static str {
    match mode {
        amplihack_utils::prompt_delivery::DeliveryMode::Argv => "argv",
        amplihack_utils::prompt_delivery::DeliveryMode::Tempfile => "tempfile",
        amplihack_utils::prompt_delivery::DeliveryMode::Stdin => "stdin",
        amplihack_utils::prompt_delivery::DeliveryMode::FileReference => "file-reference",
    }
}

/// Name of a report's effective mode; `None` (no safe channel) is
/// "unavailable", never "argv" (#2030).
pub fn effective_mode_name(
    mode: Option<amplihack_utils::prompt_delivery::DeliveryMode>,
) -> &'static str {
    mode.map_or("unavailable", delivery_mode_name)
}

/// All known agent binaries.
pub const ALL_BINARIES: &[AgentBinary] = &[
    AgentBinary::Claude,
    AgentBinary::Copilot,
    AgentBinary::Codex,
    AgentBinary::Amplifier,
    AgentBinary::Gemini,
    AgentBinary::Agy,
];

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    // -----------------------------------------------------------------------
    // Basic matrix correctness
    // -----------------------------------------------------------------------

    #[test]
    fn claude_supports_append_prompt() {
        let flags = flags_for(AgentBinary::Claude);
        assert!(flags.supports_append_prompt);
    }

    #[test]
    fn claude_supports_add_dir() {
        let flags = flags_for(AgentBinary::Claude);
        assert!(flags.supports_add_dir);
    }

    #[test]
    fn claude_supports_print() {
        let flags = flags_for(AgentBinary::Claude);
        assert!(flags.supports_print);
    }

    #[test]
    fn claude_does_not_support_allow_all_tools() {
        let flags = flags_for(AgentBinary::Claude);
        assert!(!flags.supports_allow_all_tools);
    }

    #[test]
    fn copilot_supports_allow_all_tools() {
        let flags = flags_for(AgentBinary::Copilot);
        assert!(flags.supports_allow_all_tools);
    }

    /// Issue #1744: Copilot CLI 1.0.105 removed `--remote`; a matrix entry of
    /// `true` would let a future flag gate add it back to every launch.
    #[test]
    fn copilot_does_not_support_remote() {
        let flags = flags_for(AgentBinary::Copilot);
        assert!(!flags.supports_remote);
    }

    #[test]
    fn claude_does_not_support_remote() {
        let flags = flags_for(AgentBinary::Claude);
        assert!(!flags.supports_remote);
    }

    /// Issue #1570: the per-tool channel table in
    /// docs/reference/large-payload-delivery.md#per-tool-channels.
    #[test]
    fn prompt_delivery_caps_match_verified_cli_contracts() {
        use amplihack_utils::prompt_delivery::DeliveryCaps;

        let expected = [
            (
                AgentBinary::Claude,
                DeliveryCaps {
                    supports_argv: true,
                    supports_tempfile: false,
                    supports_stdin: true,
                    supports_file_reference: false,
                    tempfile_flag: None,
                },
            ),
            (
                AgentBinary::Copilot,
                DeliveryCaps {
                    supports_argv: true,
                    supports_tempfile: false,
                    supports_stdin: false,
                    supports_file_reference: true,
                    tempfile_flag: None,
                },
            ),
            (
                AgentBinary::Codex,
                DeliveryCaps {
                    supports_argv: true,
                    supports_tempfile: false,
                    supports_stdin: true,
                    supports_file_reference: true,
                    tempfile_flag: None,
                },
            ),
            (
                AgentBinary::Amplifier,
                DeliveryCaps {
                    supports_argv: true,
                    supports_tempfile: false,
                    supports_stdin: false,
                    supports_file_reference: true,
                    tempfile_flag: None,
                },
            ),
            (
                AgentBinary::Gemini,
                DeliveryCaps {
                    supports_argv: true,
                    supports_tempfile: false,
                    supports_stdin: false,
                    supports_file_reference: true,
                    tempfile_flag: None,
                },
            ),
            (
                AgentBinary::Agy,
                DeliveryCaps {
                    supports_argv: true,
                    supports_tempfile: false,
                    supports_stdin: false,
                    supports_file_reference: true,
                    tempfile_flag: None,
                },
            ),
        ];
        assert_eq!(expected.len(), ALL_BINARIES.len());
        for (binary, caps) in expected {
            assert_eq!(prompt_delivery_caps_for(binary), caps, "{binary} caps");
        }
    }

    #[test]
    fn file_reference_mode_is_named_file_reference() {
        use amplihack_utils::prompt_delivery::DeliveryMode;
        assert_eq!(
            delivery_mode_name(DeliveryMode::FileReference),
            "file-reference"
        );
        assert_eq!(delivery_mode_name(DeliveryMode::Stdin), "stdin");
    }

    #[test]
    fn no_safe_channel_is_reported_unavailable_never_argv() {
        // #2030: the report uses the spawn selector, so an argv-only binary
        // shows "unavailable" (a spawn fails) rather than "argv".
        use amplihack_utils::prompt_delivery::{DeliveryCaps, PromptDelivery, try_select_mode};
        let effective = try_select_mode(PromptDelivery::Auto, &DeliveryCaps::argv_only()).ok();
        assert_eq!(effective, None);
        assert_eq!(effective_mode_name(effective), "unavailable");
        assert_eq!(
            effective_mode_name(Some(amplihack_utils::prompt_delivery::DeliveryMode::Stdin)),
            "stdin"
        );
    }

    /// Issue #3827: agy takes `-p`, `--add-dir`, `--model` and its
    /// permission flag, and never a `--remote` launch flag.
    #[test]
    fn agy_flags_match_its_help() {
        let flags = flags_for(AgentBinary::Agy);
        assert!(flags.supports_print);
        assert!(flags.supports_add_dir);
        assert!(flags.supports_model);
        assert!(flags.supports_skip_permissions);
        assert!(!flags.supports_remote);
        assert!(!flags.supports_append_prompt);
        assert_eq!(AgentBinary::Agy.env_value(), "agy");
    }

    #[test]
    fn codex_does_not_support_remote() {
        let flags = flags_for(AgentBinary::Codex);
        assert!(!flags.supports_remote);
    }

    #[test]
    fn copilot_does_not_support_append_prompt() {
        let flags = flags_for(AgentBinary::Copilot);
        assert!(!flags.supports_append_prompt);
    }

    #[test]
    fn copilot_does_not_support_print() {
        let flags = flags_for(AgentBinary::Copilot);
        assert!(!flags.supports_print);
    }

    #[test]
    fn codex_native_capabilities_are_mode_specific() {
        let flags = flags_for(AgentBinary::Codex);
        assert!(!flags.supports_append_prompt);
        assert!(flags.supports_add_dir);
        assert!(flags.supports_model);
        assert!(!flags.supports_skip_permissions);
        assert!(flags.supports_resume);
        assert!(!flags.supports_print);
        assert!(!flags.supports_allow_all_tools);
        assert!(!flags.supports_remote);
    }

    #[test]
    fn amplifier_has_explicit_prompt_delivery_row() {
        let flags = flags_for(AgentBinary::Amplifier);
        assert!(flags.supports_prompt_argv);
        assert!(!flags.supports_prompt_tempfile);
        assert!(!flags.supports_prompt_stdin);
    }

    // -----------------------------------------------------------------------
    // Agent binary env value
    // -----------------------------------------------------------------------

    #[test]
    fn all_binaries_share_same_env_var_name() {
        for binary in ALL_BINARIES {
            let flags = flags_for(*binary);
            assert_eq!(flags.agent_binary_env, "AMPLIHACK_AGENT_BINARY");
        }
    }

    #[test]
    fn agent_binary_env_values_are_distinct() {
        let values: Vec<&str> = ALL_BINARIES.iter().map(|b| b.env_value()).collect();
        let unique: std::collections::HashSet<&&str> = values.iter().collect();
        assert_eq!(values.len(), unique.len(), "env values must be unique");
    }

    #[test]
    fn claude_env_value_is_claude() {
        assert_eq!(AgentBinary::Claude.env_value(), "claude");
    }

    #[test]
    fn copilot_env_value_is_copilot() {
        assert_eq!(AgentBinary::Copilot.env_value(), "copilot");
    }

    #[test]
    fn codex_env_value_is_codex() {
        assert_eq!(AgentBinary::Codex.env_value(), "codex");
    }

    // -----------------------------------------------------------------------
    // Matrix consistency — every binary returns the correct binary field
    // -----------------------------------------------------------------------

    #[test]
    fn flagset_binary_field_matches_input() {
        for binary in ALL_BINARIES {
            let flags = flags_for(*binary);
            assert_eq!(flags.binary, *binary);
        }
    }

    // -----------------------------------------------------------------------
    // Nested flag propagation assertions
    // -----------------------------------------------------------------------

    #[test]
    fn claude_nested_flags_include_resume() {
        let flags = flags_for(AgentBinary::Claude);
        assert!(
            flags.supports_resume,
            "Claude must support --resume for session continuation"
        );
    }

    #[test]
    fn claude_nested_flags_include_model() {
        let flags = flags_for(AgentBinary::Claude);
        assert!(
            flags.supports_model,
            "Claude must support --model for model selection"
        );
    }

    #[test]
    fn copilot_nested_flags_include_model() {
        let flags = flags_for(AgentBinary::Copilot);
        assert!(flags.supports_model, "Copilot must support --model");
    }

    #[test]
    fn claude_nested_flags_include_skip_permissions() {
        let flags = flags_for(AgentBinary::Claude);
        assert!(flags.supports_skip_permissions);
    }

    // -----------------------------------------------------------------------
    // Display / formatting
    // -----------------------------------------------------------------------

    #[test]
    fn agent_binary_display() {
        assert_eq!(format!("{}", AgentBinary::Claude), "claude");
        assert_eq!(format!("{}", AgentBinary::Copilot), "copilot");
        assert_eq!(format!("{}", AgentBinary::Codex), "codex");
    }

    // -----------------------------------------------------------------------
    // ALL_BINARIES completeness
    // -----------------------------------------------------------------------

    #[test]
    fn all_binaries_contains_every_variant() {
        assert_eq!(ALL_BINARIES.len(), 6);
    }
}
