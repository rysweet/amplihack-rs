//! Red-phase prompt-delivery integration contracts for launcher command builders.
//!
//! These tests intentionally name the public API expected from the green phase:
//! static capability metadata plus delivery-aware command builders that preserve
//! the selected mode, warnings, and RAII handle alongside the `Command`.

use std::ffi::OsStr;
use std::io::ErrorKind;
use std::path::Path;

use amplihack_launcher::flag_matrix::{
    ALL_BINARIES, AgentBinary, delivery_mode_name, prompt_delivery_caps_for,
    prompt_delivery_report_for,
};
use amplihack_launcher::prompt_delivery::{
    DeliveryWarning, build_command_with_prompt_delivery, build_tool_command_with_prompt_delivery,
};
use amplihack_utils::prompt_delivery::{DeliveryMode, FILE_REFERENCE_PREFIX, PromptDelivery};

const PAYLOAD_SIZE: usize = 64 * 1024;

fn synthetic_prompt() -> String {
    let pattern = "issue 652: don't shell-quote `$PATH`; keep \"bytes\" intact\n";
    let mut prompt = String::with_capacity(PAYLOAD_SIZE);
    while prompt.len() < PAYLOAD_SIZE {
        prompt.push_str(pattern);
    }
    prompt.truncate(PAYLOAD_SIZE);
    prompt
}

fn argv(command: &std::process::Command) -> Vec<String> {
    command
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect()
}

#[test]
fn capability_matrix_covers_all_prompt_binaries_without_speculation() {
    assert!(
        ALL_BINARIES.contains(&AgentBinary::Amplifier),
        "Amplifier must be represented in launcher prompt-delivery metadata"
    );

    for binary in [
        AgentBinary::Claude,
        AgentBinary::Copilot,
        AgentBinary::Codex,
        AgentBinary::Amplifier,
    ] {
        let caps = prompt_delivery_caps_for(binary);
        assert!(
            caps.supports_argv,
            "{binary} must support structured argv prompt delivery"
        );
    }

    // Issue #1570: docs/reference/large-payload-delivery.md#per-tool-channels.
    let claude = prompt_delivery_caps_for(AgentBinary::Claude);
    assert!(
        !claude.supports_tempfile,
        "Claude has no task-prompt file flag; --append-system-prompt is a different prompt role"
    );
    assert!(
        claude.supports_stdin,
        "Claude reads the task prompt from stdin with -p"
    );
    assert!(!claude.supports_file_reference);

    let copilot = prompt_delivery_caps_for(AgentBinary::Copilot);
    assert!(
        !copilot.supports_tempfile && !copilot.supports_stdin,
        "Copilot has no prompt-file or stdin contract"
    );
    assert!(
        copilot.supports_file_reference,
        "Copilot receives large prompts as a file reference"
    );

    // Issue #2030: `codex exec -` reads stdin; interactive Codex clears stdin
    // at the call site and takes the pointer.
    let codex = prompt_delivery_caps_for(AgentBinary::Codex);
    assert!(!codex.supports_tempfile);
    assert!(codex.supports_stdin && codex.supports_file_reference);

    let amplifier = prompt_delivery_caps_for(AgentBinary::Amplifier);
    assert!(
        !amplifier.supports_tempfile && !amplifier.supports_stdin,
        "Amplifier has no prompt-file or stdin contract"
    );
    assert!(
        amplifier.supports_file_reference,
        "Amplifier receives large prompts as a file reference"
    );
}

#[test]
fn auto_never_puts_a_short_prompt_in_argv() {
    // Issue #2030: the 4 KiB threshold is gone; no binary keeps a short
    // prompt on argv under Auto.
    let prompt = synthetic_prompt()[..4096].to_string();

    for (binary, expected) in [
        (AgentBinary::Claude, DeliveryMode::Stdin),
        (AgentBinary::Copilot, DeliveryMode::FileReference),
        (AgentBinary::Codex, DeliveryMode::FileReference),
        (AgentBinary::Amplifier, DeliveryMode::FileReference),
    ] {
        let delivered = build_tool_command_with_prompt_delivery(
            binary,
            Path::new("/tmp"),
            &[],
            &prompt,
            PromptDelivery::Auto,
        )
        .expect("delivery-aware launcher command should build");

        assert_eq!(delivered.selected_mode, expected, "{binary}");
        let args = argv(&delivered.command);
        assert!(
            !args.iter().any(|arg| arg == &prompt),
            "{binary} must not pass the prompt in argv. Args: {args:?}"
        );
    }
}

#[test]
fn unsupported_tempfile_request_degrades_to_file_reference_with_warning() {
    let prompt = synthetic_prompt();

    let delivered = build_tool_command_with_prompt_delivery(
        AgentBinary::Copilot,
        Path::new("/tmp"),
        &[],
        &prompt,
        PromptDelivery::Tempfile,
    )
    .expect("unsupported explicit mode should degrade, not fail");

    assert_eq!(delivered.selected_mode, DeliveryMode::FileReference);
    assert!(
        delivered.warnings.iter().any(|warning| {
            matches!(
                warning,
                DeliveryWarning::UnsupportedMode {
                    requested: PromptDelivery::Tempfile,
                    effective: DeliveryMode::FileReference,
                    ..
                }
            ) && warning.message().contains("file-reference")
        }),
        "explicit tempfile on Copilot must degrade to file-reference with a deterministic warning; got {:?}",
        delivered.warnings
    );
}

#[test]
fn amplifier_argv_request_gets_the_pointer_not_the_prompt() {
    // Issue #2030 R1.2: an explicit `Argv` request is treated as `Auto`, which
    // gives Amplifier the pointer sentence in the documented positional slot
    // of `amplifier run [OPTIONS] [PROMPT]`.
    let prompt = "issue #709: keep `$PATH`, quotes, and\nnewlines as one argv element";
    let extra_args = vec![
        "--dry-run".to_string(),
        "--model".to_string(),
        "amp-test".to_string(),
    ];

    let delivered = build_tool_command_with_prompt_delivery(
        AgentBinary::Amplifier,
        Path::new("/tmp"),
        &extra_args,
        prompt,
        PromptDelivery::Argv,
    )
    .expect("Amplifier pointer delivery should build");

    assert_eq!(delivered.selected_mode, DeliveryMode::FileReference);
    let args = argv(&delivered.command);
    assert_eq!(
        &args[..4],
        &["run", "--dry-run", "--model", "amp-test"],
        "no synthetic --prompt flag: {args:?}"
    );
    assert_eq!(args.len(), 5, "{args:?}");
    assert!(args[4].starts_with(FILE_REFERENCE_PREFIX), "{args:?}");
    assert!(
        args.iter().all(|a| !a.contains("issue #709")),
        "prompt text must not appear in argv: {args:?}"
    );
}

#[test]
fn amplifier_rejects_explicit_tempfile_and_stdin_before_launch() {
    let prompt = synthetic_prompt();

    for (requested, mode_name) in [
        (PromptDelivery::Tempfile, "tempfile"),
        (PromptDelivery::Stdin, "stdin"),
    ] {
        let err = build_tool_command_with_prompt_delivery(
            AgentBinary::Amplifier,
            Path::new("/tmp"),
            &[],
            &prompt,
            requested,
        )
        .expect_err("Amplifier must reject unsupported explicit long-form delivery modes");

        assert_eq!(
            err.kind(),
            ErrorKind::InvalidInput,
            "unsupported Amplifier prompt delivery should be a deterministic caller error"
        );
        let message = err.to_string();
        assert!(
            message.contains("Amplifier")
                && message.contains("unsupported")
                && message.contains(mode_name),
            "error should name the unsupported Amplifier mode without leaking the prompt body; got: {message}"
        );
        assert!(
            !message.contains(&prompt[..256]),
            "unsupported-mode error must not leak prompt content"
        );
    }
}

#[test]
fn generic_long_form_builder_keeps_large_prompt_out_of_argv_when_caps_support_tempfile() {
    let prompt = synthetic_prompt();

    let delivered = build_command_with_prompt_delivery(
        OsStr::new("cat"),
        std::iter::empty::<&str>(),
        &prompt,
        PromptDelivery::Tempfile,
        amplihack_utils::prompt_delivery::DeliveryCaps::argv_and_tempfile(""),
    )
    .expect("generic delivery-aware command should build");

    assert_eq!(delivered.selected_mode, DeliveryMode::Tempfile);
    assert!(
        delivered.delivery_handle.tempfile_path().is_some(),
        "tempfile mode must return a live RAII handle"
    );
    assert!(
        !argv(&delivered.command)
            .iter()
            .any(|arg| arg.contains(&prompt[..256])),
        "large prompt must not appear in argv when tempfile is selected"
    );
}

#[test]
fn prompt_delivery_report_matches_doctor_order_and_effective_modes() {
    let report = prompt_delivery_report_for(PromptDelivery::Tempfile);

    let binaries: Vec<_> = report.entries.iter().map(|entry| entry.binary).collect();
    assert_eq!(
        binaries,
        vec![
            AgentBinary::Claude,
            AgentBinary::Copilot,
            AgentBinary::Codex,
            AgentBinary::Amplifier,
            AgentBinary::Gemini,
            AgentBinary::Agy,
        ],
        "doctor and launcher reports must use a stable binary order"
    );
    let modes: Vec<_> = report
        .entries
        .iter()
        .map(|entry| entry.effective_mode)
        .collect();
    assert_eq!(
        modes,
        vec![
            Some(DeliveryMode::Stdin),
            Some(DeliveryMode::FileReference),
            Some(DeliveryMode::Stdin),
            Some(DeliveryMode::FileReference),
            Some(DeliveryMode::FileReference),
            Some(DeliveryMode::FileReference),
        ],
        "an unsupported tempfile request degrades through stdin, then file-reference, per binary"
    );
    assert!(
        report.entries.iter().all(|entry| !entry.warning.is_empty()),
        "no binary supports tempfile, so every entry should explain the degradation"
    );
}

/// Issue #1482: a Claude command carries `IS_SANDBOX=1` exactly when the
/// root-sandbox decision asks for it, and fails before spawning when Claude
/// Code would refuse `--dangerously-skip-permissions`. Asserted against the
/// live decision so it holds as root in a container and as a normal user.
#[test]
fn claude_command_follows_the_root_sandbox_decision() {
    use amplihack_utils::root_sandbox::{self, IS_SANDBOX_ENV, SkipPermissionsEnv};

    let decision = root_sandbox::detect();
    let result = build_tool_command_with_prompt_delivery(
        AgentBinary::Claude,
        Path::new("."),
        &[],
        "hello",
        PromptDelivery::Argv,
    );
    match decision {
        SkipPermissionsEnv::RootOutsideSandbox
        | SkipPermissionsEnv::UntrustedMarker(_)
        | SkipPermissionsEnv::ExplicitlyNotSandboxed { .. } => {
            let err = result.expect_err("root outside a sandbox must fail before spawning");
            assert_eq!(err.kind(), ErrorKind::PermissionDenied);
            assert!(err.to_string().contains("IS_SANDBOX=1"), "{err}");
        }
        SkipPermissionsEnv::SetSandbox { .. } | SkipPermissionsEnv::NormalizeExplicit { .. } => {
            let delivered = result.expect("root in a sandbox builds");
            let is_sandbox = delivered
                .command
                .get_envs()
                .find(|(key, _)| *key == IS_SANDBOX_ENV)
                .and_then(|(_, value)| value);
            assert_eq!(is_sandbox, Some(OsStr::new("1")));
        }
        SkipPermissionsEnv::NotRoot | SkipPermissionsEnv::AlreadySandboxed => {
            let delivered = result.expect("builds");
            assert!(
                delivered
                    .command
                    .get_envs()
                    .all(|(key, _)| key != IS_SANDBOX_ENV),
                "IS_SANDBOX must not be set when it is not needed"
            );
        }
    }
}

// Finding 9: command positions must be parsed after consuming root option values.
#[test]
fn codex_exec_prompt_tokens_do_not_reopen_resume_option_parsing() {
    for tail in [
        vec!["task", "resume", "--last"],
        vec!["--", "resume", "--last"],
    ] {
        let mut args = vec!["--model".to_owned(), "exec".to_owned(), "exec".to_owned()];
        args.extend(tail.into_iter().map(String::from));
        let error = build_tool_command_with_prompt_delivery(
            AgentBinary::Codex,
            Path::new("."),
            &args,
            "full envelope",
            PromptDelivery::Stdin,
        )
        .expect_err("competing positional prompts must fail before spawning");
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
        assert!(error.to_string().contains("positional prompt conflicts"));
    }
}

#[test]
fn codex_interactive_prompt_after_command_like_option_value_uses_the_pointer() {
    // Issue #2030: the 96 KiB interactive cap existed only because the prompt
    // was in argv; the pointer has no size limit.
    let args = ["--model".into(), "exec".into()];
    let prompt = "é".repeat(48 * 1024) + "x";
    let delivered = build_tool_command_with_prompt_delivery(
        AgentBinary::Codex,
        Path::new("."),
        &args,
        &prompt,
        PromptDelivery::Auto,
    )
    .expect("interactive Codex takes the pointer at any size");
    assert_eq!(delivered.selected_mode, DeliveryMode::FileReference);
    assert!(delivered.stdin_payload.is_none());
}

#[test]
fn codex_root_options_before_exec_preserve_full_stdin_and_argument_bytes() {
    let prompt = "é\n".repeat(40_000);
    for args in [
        vec!["--model", "resume", "exec"],
        vec!["--config", "exec", "--profile", "resume", "e"],
        vec!["--model=resume", "--cd=exec", "exec"],
        vec!["-mresume", "-Cexec", "exec"],
    ] {
        let args: Vec<String> = args.into_iter().map(String::from).collect();
        for mode in [PromptDelivery::Auto, PromptDelivery::Stdin] {
            let delivered = build_tool_command_with_prompt_delivery(
                AgentBinary::Codex,
                Path::new("."),
                &args,
                &prompt,
                mode,
            )
            .expect("root options do not turn exec into interactive mode");
            let mut expected = args.clone();
            expected.push("-".into());
            assert_eq!(argv(&delivered.command), expected);
            assert_eq!(delivered.stdin_payload.as_deref(), Some(prompt.as_bytes()));
            assert_eq!(delivered.selected_mode, DeliveryMode::Stdin);
        }
    }
}

#[test]
fn codex_root_options_before_resume_still_validate_conflicting_session_selection() {
    for args in [
        vec!["--model", "exec", "resume", "--last", "session-id"],
        vec!["--profile=resume", "exec", "resume", "--last", "session-id"],
        vec![
            "--model",
            "resume",
            "exec",
            "resume",
            "--add-dir",
            "workspace",
        ],
    ] {
        let args: Vec<String> = args.into_iter().map(String::from).collect();
        let error = build_tool_command_with_prompt_delivery(
            AgentBinary::Codex,
            Path::new("."),
            &args,
            "task",
            PromptDelivery::Auto,
        )
        .expect_err("resume constraints apply after root options");
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
    }
}

#[test]
fn codex_command_like_values_and_delimited_tokens_stay_interactive() {
    for args in [
        vec!["--model", "exec"],
        vec!["--profile", "resume"],
        vec!["--"],
    ] {
        let args: Vec<String> = args.into_iter().map(String::from).collect();
        let delivered = build_tool_command_with_prompt_delivery(
            AgentBinary::Codex,
            Path::new("."),
            &args,
            "task",
            PromptDelivery::Auto,
        )
        .unwrap();
        assert_eq!(delivered.selected_mode, DeliveryMode::FileReference);
        assert!(delivered.stdin_payload.is_none());
        // An explicit stdin request never pipes interactive stdin: it degrades
        // to the pointer.
        let delivered = build_tool_command_with_prompt_delivery(
            AgentBinary::Codex,
            Path::new("."),
            &args,
            "task",
            PromptDelivery::Stdin,
        )
        .unwrap();
        assert_eq!(delivered.selected_mode, DeliveryMode::FileReference);
        assert!(delivered.stdin_payload.is_none());
    }
}

#[cfg(unix)]
#[test]
fn codex_root_option_exec_subprocess_receives_complete_large_stdin() {
    use std::{fs, io::Write, os::unix::fs::PermissionsExt, process::Stdio};
    let dir = tempfile::tempdir().unwrap();
    let binary = dir.path().join("codex");
    let captured = dir.path().join("stdin");
    fs::write(
        &binary,
        "#!/bin/sh\n/bin/cat > \"$CAPTURE\"\nprintf '%s\\n' \"$@\"\n",
    )
    .unwrap();
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
    let prompt = format!("SYSTEM\nPERSONA\n{}\nTASK-END", "日本語\n".repeat(30_000));
    let args = ["--model", "resume", "--config=exec", "exec"].map(str::to_owned);
    let mut delivered = build_tool_command_with_prompt_delivery(
        AgentBinary::Codex,
        dir.path(),
        &args,
        &prompt,
        PromptDelivery::Stdin,
    )
    .unwrap();
    delivered
        .command
        .env("PATH", dir.path())
        .env("CAPTURE", &captured)
        .stdout(Stdio::piped());
    let mut child = delivered.command.spawn().unwrap();
    let mut input = child.stdin.take().unwrap();
    input
        .write_all(delivered.stdin_payload.as_ref().unwrap())
        .unwrap();
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    assert_eq!(fs::read(captured).unwrap(), prompt.as_bytes());
    assert_eq!(output.stdout, b"--model\nresume\n--config=exec\nexec\n-\n");
}

// Issue #1538 red phase: NUL bytes cannot cross an argv boundary and must be
// rejected up front rather than truncated by the OS.
#[test]
fn codex_rejects_nul_byte_in_prompt_for_every_delivery_mode() {
    for requested in [
        PromptDelivery::Auto,
        PromptDelivery::Argv,
        PromptDelivery::Stdin,
    ] {
        let error = build_tool_command_with_prompt_delivery(
            AgentBinary::Codex,
            Path::new("."),
            &[],
            "before\0after",
            requested,
        )
        .expect_err("NUL in a Codex prompt must fail before spawning");
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
        assert!(error.to_string().to_lowercase().contains("nul"));
    }
}

#[test]
fn codex_rejects_nul_byte_in_native_arguments() {
    let args = ["--model".to_owned(), "gpt\0-5".to_owned()];
    let error = build_tool_command_with_prompt_delivery(
        AgentBinary::Codex,
        Path::new("."),
        &args,
        "prompt",
        PromptDelivery::Auto,
    )
    .expect_err("NUL in a Codex argument must fail before spawning");
    assert_eq!(error.kind(), ErrorKind::InvalidInput);
    assert!(error.to_string().to_lowercase().contains("nul"));
}

#[test]
fn codex_rejects_empty_prompt_for_every_delivery_mode() {
    for requested in [
        PromptDelivery::Auto,
        PromptDelivery::Argv,
        PromptDelivery::Stdin,
    ] {
        let error = build_tool_command_with_prompt_delivery(
            AgentBinary::Codex,
            Path::new("."),
            &[],
            "",
            requested,
        )
        .expect_err("an empty Codex prompt must fail before spawning");
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
    }
}

#[test]
fn codex_leading_dash_prompt_is_passed_after_delimiter_without_nul_regression() {
    let delivered = build_tool_command_with_prompt_delivery(
        AgentBinary::Codex,
        Path::new("."),
        &[],
        "--not-a-flag",
        PromptDelivery::Argv,
    )
    .expect("a leading-dash prompt is valid input");
    // Issue #2030: interactive Codex gets the pointer sentence after `--`;
    // the prompt itself is in the 0600 file, never in argv.
    assert_eq!(delivered.selected_mode, DeliveryMode::FileReference);
    let args = argv(&delivered.command);
    let pos = args.iter().position(|a| a == "--").expect("`--` separator");
    assert!(
        args.get(pos + 1)
            .is_some_and(|a| a.starts_with(FILE_REFERENCE_PREFIX)),
        "{args:?}"
    );
    assert!(args.iter().all(|a| a != "--not-a-flag"), "{args:?}");
}

#[test]
fn claude_and_copilot_still_accept_ordinary_prompts_unchanged() {
    for binary in [AgentBinary::Claude, AgentBinary::Copilot] {
        let delivered = build_tool_command_with_prompt_delivery(
            binary,
            Path::new("."),
            &[],
            "ordinary prompt",
            PromptDelivery::Argv,
        )
        .expect("non-Codex binaries are unaffected by Codex NUL validation");
        // Issue #2030 R1.2: the Argv request never puts the prompt in argv.
        assert_ne!(delivered.selected_mode, DeliveryMode::Argv, "{binary}");
        assert!(
            argv(&delivered.command)
                .iter()
                .all(|a| !a.contains("ordinary prompt")),
            "{binary}: prompt text must not appear in argv"
        );
    }
}

// ---------------------------------------------------------------------------
// Issue #1570: large prompts per tool, and the stdin_payload invariant.
// ---------------------------------------------------------------------------

/// Linux `MAX_ARG_STRLEN`.
const MAX_ARG_STRLEN: usize = 131_072;

fn prompt_over_max_arg_strlen() -> String {
    let pattern = "issue 1570: 'quoted' \"double\" $HOME é € 中 𝄞\n";
    let mut prompt = String::new();
    while prompt.len() < 200 * 1024 {
        prompt.push_str(pattern);
    }
    prompt
}

#[test]
fn delivery_mode_name_for_file_reference_is_file_reference() {
    assert_eq!(
        delivery_mode_name(DeliveryMode::FileReference),
        "file-reference"
    );
}

#[test]
fn large_prompts_use_each_tools_verified_channel() {
    let prompt = prompt_over_max_arg_strlen();
    let expected = [
        (AgentBinary::Claude, DeliveryMode::Stdin),
        (AgentBinary::Copilot, DeliveryMode::FileReference),
        (AgentBinary::Amplifier, DeliveryMode::FileReference),
    ];
    for (binary, mode) in expected {
        let delivered = build_tool_command_with_prompt_delivery(
            binary,
            Path::new("/tmp"),
            &[],
            &prompt,
            PromptDelivery::Auto,
        )
        .unwrap_or_else(|e| panic!("{binary} large-prompt command should build: {e}"));
        assert_eq!(delivered.selected_mode, mode, "{binary}");
        let args = argv(&delivered.command);
        assert!(
            args.iter().all(|a| a.len() <= MAX_ARG_STRLEN),
            "{binary}: no argv element may exceed MAX_ARG_STRLEN"
        );
        assert!(
            !args.iter().any(|a| a.contains("issue 1570: 'quoted'")),
            "{binary}: prompt text must not appear in argv"
        );
    }
}

#[test]
fn stdin_payload_is_some_if_and_only_if_selected_mode_is_stdin() {
    let large = prompt_over_max_arg_strlen();
    let cases = [
        (AgentBinary::Claude, "short prompt", PromptDelivery::Auto),
        (AgentBinary::Claude, large.as_str(), PromptDelivery::Auto),
        (AgentBinary::Claude, "short prompt", PromptDelivery::Stdin),
        (AgentBinary::Claude, large.as_str(), PromptDelivery::Argv),
        (
            AgentBinary::Claude,
            large.as_str(),
            PromptDelivery::Tempfile,
        ),
        (AgentBinary::Copilot, "short prompt", PromptDelivery::Auto),
        (AgentBinary::Copilot, large.as_str(), PromptDelivery::Auto),
        (AgentBinary::Copilot, large.as_str(), PromptDelivery::Stdin),
        (AgentBinary::Amplifier, large.as_str(), PromptDelivery::Auto),
        (AgentBinary::Amplifier, "short prompt", PromptDelivery::Auto),
    ];
    let mut saw_stdin = false;
    let mut saw_file_reference = false;
    for (binary, prompt, requested) in cases {
        let delivered = build_tool_command_with_prompt_delivery(
            binary,
            Path::new("/tmp"),
            &[],
            prompt,
            requested,
        )
        .unwrap_or_else(|e| panic!("{binary} {requested:?} should build: {e}"));
        let is_stdin = delivered.selected_mode == DeliveryMode::Stdin;
        saw_stdin |= is_stdin;
        saw_file_reference |= delivered.selected_mode == DeliveryMode::FileReference;
        assert_eq!(
            delivered.stdin_payload.is_some(),
            is_stdin,
            "{binary} {requested:?}: stdin_payload must be Some iff the mode is Stdin (mode {:?})",
            delivered.selected_mode
        );
        if let Some(payload) = &delivered.stdin_payload {
            assert!(
                payload.as_slice() == prompt.as_bytes(),
                "{binary}: stdin payload must be byte-exact"
            );
        }
    }
    assert!(saw_stdin, "the table must exercise Stdin (Claude)");
    assert!(
        saw_file_reference,
        "the table must exercise FileReference (Copilot, Amplifier)"
    );
}

#[test]
fn copilot_file_reference_argument_names_an_exact_prompt_file() {
    let prompt = prompt_over_max_arg_strlen();
    let delivered = build_tool_command_with_prompt_delivery(
        AgentBinary::Copilot,
        Path::new("/tmp"),
        &[],
        &prompt,
        PromptDelivery::Auto,
    )
    .expect("Copilot large-prompt command should build");
    assert_eq!(delivered.selected_mode, DeliveryMode::FileReference);
    assert!(delivered.stdin_payload.is_none());

    let path = delivered
        .delivery_handle
        .tempfile_path()
        .expect("file-reference must expose the prompt file")
        .to_path_buf();
    let path_str = path.to_str().expect("UTF-8 temp path");
    let args = argv(&delivered.command);
    let references: Vec<_> = args
        .iter()
        .filter(|a| a.starts_with(FILE_REFERENCE_PREFIX))
        .collect();
    assert_eq!(
        references.len(),
        1,
        "exactly one file-reference argument: {args:?}"
    );
    assert!(references[0].len() < 512);
    assert!(references[0].contains(path_str));
    assert_eq!(
        std::fs::read(&path).expect("prompt file readable"),
        prompt.as_bytes()
    );

    drop(delivered);
    assert!(
        !path.exists(),
        "prompt file must be removed with the handle"
    );
}

#[test]
fn amplifier_large_prompt_is_a_positional_file_reference() {
    let prompt = prompt_over_max_arg_strlen();
    let delivered = build_tool_command_with_prompt_delivery(
        AgentBinary::Amplifier,
        Path::new("/tmp"),
        &[],
        &prompt,
        PromptDelivery::Auto,
    )
    .expect("Amplifier large-prompt command should build");
    assert_eq!(delivered.selected_mode, DeliveryMode::FileReference);
    let args = argv(&delivered.command);
    assert_eq!(args.first().map(String::as_str), Some("run"));
    let last = args.last().expect("prompt argument");
    assert!(
        last.starts_with(FILE_REFERENCE_PREFIX),
        "Amplifier takes the reference as its positional [PROMPT]: {args:?}"
    );
}
