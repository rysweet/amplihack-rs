//! Command dispatch for all CLI subcommands.

pub mod agent;
pub mod agent_binary;
pub mod append;
pub mod auto_mode;
pub mod builder;
pub mod cleanup;
pub mod completions;
pub mod config;
pub mod cs_validate;
pub mod directory;
pub mod doctor;
pub mod fleet;
pub mod governor;
pub mod hive_haymaker;
pub mod hygiene;
pub mod install;
pub mod launch;
pub mod litellm;
pub mod lock;
pub mod mcp_eval;
pub mod memory;
pub mod mode;
pub mod multitask;
pub mod new_agent;
pub mod node;
pub mod orch;
pub mod plugin;
pub mod pr;
pub mod profile;
pub mod query_code;
pub mod recipe;
pub mod reflect;
pub mod remote;
pub mod rustyclawd;
pub mod session_tree;
#[cfg(unix)]
pub mod sessions;
pub mod signal;
pub mod turned_away;
pub mod usage;
pub mod uvx_help;
pub mod wait;
pub mod workflow;

use crate::{
    BuilderCommands, Commands, HygieneCommands, LiteLlmCommands, MemoryCommands, ModeCommands,
    MultitaskCommands, PluginCommands, RecipeCommands, ReflectCommands, RemoteCommands,
};
use amplihack_utils::launch_target::OverrideOrigin;
use anyhow::{Context, Result};
use governor::{AdmitRequest, Denied};

fn reject_gateway_append() -> Result<()> {
    if amplihack_utils::litellm_proxy::validate_environment()
        .context("invalid external LiteLLM proxy configuration")?
    {
        anyhow::bail!(
            "instructions cannot be appended to an existing session while LiteLLM routing is enabled because that session's routing cannot be verified"
        );
    }
    Ok(())
}

fn validate_gateway_auto_mode(tool: auto_mode::AutoModeTool, args: &[String]) -> Result<()> {
    if !amplihack_utils::litellm_proxy::validate_environment()
        .context("invalid external LiteLLM proxy configuration")?
    {
        return Ok(());
    }
    let target = match tool {
        auto_mode::AutoModeTool::Claude => amplihack_utils::litellm_proxy::CliTarget::Claude,
        auto_mode::AutoModeTool::Copilot => amplihack_utils::litellm_proxy::CliTarget::CopilotCli,
        auto_mode::AutoModeTool::RustyClawd => {
            amplihack_utils::litellm_proxy::CliTarget::RustyClawd
        }
        auto_mode::AutoModeTool::Codex
        | auto_mode::AutoModeTool::Amplifier
        | auto_mode::AutoModeTool::Gemini
        | auto_mode::AutoModeTool::Agy => {
            anyhow::bail!(
                "the external LiteLLM gateway supports auto mode only for Claude, GitHub Copilot CLI, and rustyclawd"
            );
        }
    };
    amplihack_utils::litellm_proxy::validate_launch_args(target, args)
        .context("invalid external LiteLLM proxy launch arguments")?;
    match target {
        amplihack_utils::litellm_proxy::CliTarget::Claude => {
            launch::preflight_claude_proxy_binary("claude", OverrideOrigin::User)?;
        }
        amplihack_utils::litellm_proxy::CliTarget::CopilotCli => {
            launch::preflight_copilot_proxy_binary("copilot", OverrideOrigin::User)?;
        }
        amplihack_utils::litellm_proxy::CliTarget::RustyClawd => {}
    }
    Ok(())
}

/// Issues #1569 and #1618: runs a nested `-p` step under the usage-limit
/// supervisor (auto-switch reruns, then the usage-limit wait). `true` when the
/// step has already run; a non-zero exit code ends the process with that code.
fn run_supervised(
    profile: Option<&str>,
    docker: bool,
    auto: bool,
    claude_args: &[String],
) -> Result<bool> {
    match profile::maybe_supervise(profile, docker, auto, claude_args)? {
        Some(0) => Ok(true),
        Some(code) => std::process::exit(code),
        None => Ok(false),
    }
}

/// Dispatch a parsed CLI command to the appropriate handler.
pub fn dispatch(command: Commands) -> Result<()> {
    match command {
        Commands::Install {
            local,
            interactive,
            verbose: _,
            force_refresh,
        } => crate::rust_toolchain::with_bootstrap_permitted(|| {
            install::run_install(local, interactive, force_refresh)
        }),
        Commands::Internal { command } => crate::runner_validation::run(command),
        Commands::Uninstall => install::run_uninstall(),
        Commands::Profile(cmd) => profile::run_profile(cmd),
        #[cfg(unix)]
        Commands::Sessions(cmd) => sessions::run_sessions(cmd),
        Commands::Usage(cmd) => usage::run(cmd),
        Commands::Cleanup(args) => cleanup::run(args),
        Commands::Governor(cmd) => governor::run(cmd),
        Commands::Directory(cmd) => directory::run(cmd),
        Commands::Agent(cmd) => agent::run_agent(cmd),
        Commands::Launch {
            resume,
            continue_session,
            skip_permissions: _skip_permissions, // always true for Python launcher parity
            skip_update_check,
            no_reflection,
            subprocess_safe,
            checkout_repo,
            docker,
            append,
            auto,
            max_turns,
            ui,
            profile,
            governor,
            claude_args,
        } => {
            if let Some(instruction) = append {
                reject_gateway_append()?;
                return append::run_append(&instruction);
            }
            if run_supervised(profile.as_deref(), docker, auto, &claude_args)? {
                return Ok(());
            }
            let claude_config_dir = profile::launch_profile_dir(profile.as_deref(), docker, auto)?;
            profile::autostart_on_launch(docker);
            profile::capacity_launch_warning(&claude_args);
            // Issue #1811: after supervision, whose rerun child is the process
            // that asks; held until the launch returns.
            let _slot = governor::admit(AdmitRequest::launch(&governor, &claude_args))
                .map_err(Denied::report)?;
            if auto {
                validate_gateway_auto_mode(auto_mode::AutoModeTool::Claude, &claude_args)?;
                let working_dir = launch::resolve_checkout_repo(checkout_repo.as_deref())?;
                return auto_mode::run_auto_mode(
                    auto_mode::AutoModeTool::Claude,
                    max_turns,
                    ui,
                    claude_args,
                    checkout_repo,
                    working_dir,
                    None,
                );
            }
            launch::run_launch_profiled(
                "claude",
                "launch",
                docker,
                resume,
                continue_session,
                true, // always inject --dangerously-skip-permissions (matches Python launcher)
                skip_update_check,
                no_reflection,
                subprocess_safe,
                checkout_repo,
                claude_args,
                // Issue #1276: not the rustyclawd path — nothing has set an override
                // on amplihack's behalf, so any override in the environment is the
                // user's instruction.
                OverrideOrigin::User,
                Some(amplihack_utils::litellm_proxy::CliTarget::Claude),
                claude_config_dir,
            )
        }
        Commands::Claude {
            no_reflection,
            subprocess_safe,
            checkout_repo,
            docker,
            append,
            auto,
            max_turns,
            ui,
            profile,
            prompt_file,
            supervise,
            standing,
            no_standing,
            governor,
            claude_args,
        } => {
            if let Some(instruction) = append {
                reject_gateway_append()?;
                return append::run_append(&instruction);
            }
            // Issue #1760: `--supervise NAME` wraps the unchanged launch path
            // below, so these are copied before the closure takes them.
            let profile_copy = profile.clone();
            let args_copy = claude_args.clone();
            // Issue #2912: the wrapper may call this more than once, with
            // the arguments of a relaunch rather than the user's own, so
            // the closure takes them instead of holding one copy. Every
            // call is the same launch otherwise, so a relaunch is started
            // exactly as the run it continues was.
            let launch = move |claude_args: &[String]| -> Result<()> {
                if run_supervised(profile.as_deref(), docker, auto, claude_args)? {
                    return Ok(());
                }
                let claude_config_dir =
                    profile::launch_profile_dir(profile.as_deref(), docker, auto)?;
                profile::autostart_on_launch(docker);
                profile::capacity_launch_warning(claude_args);
                // Issue #1811: after supervision, whose rerun child is the
                // process that asks; held until the launch returns.
                let _slot = governor::admit(AdmitRequest::launch(&governor, claude_args))
                    .map_err(Denied::report)?;
                if auto {
                    validate_gateway_auto_mode(auto_mode::AutoModeTool::Claude, claude_args)?;
                    let working_dir = launch::resolve_checkout_repo(checkout_repo.as_deref())?;
                    return auto_mode::run_auto_mode(
                        auto_mode::AutoModeTool::Claude,
                        max_turns,
                        ui,
                        claude_args.to_vec(),
                        checkout_repo.clone(),
                        working_dir,
                        prompt_file.clone(),
                    );
                }
                launch::run_launch_profiled(
                    "claude",
                    "claude",
                    docker,
                    false,
                    false,
                    // Always inject --dangerously-skip-permissions to match
                    // Python launcher parity.
                    true,
                    false,
                    no_reflection,
                    subprocess_safe,
                    checkout_repo.clone(),
                    claude_args.to_vec(),
                    // Issue #1276: not the rustyclawd path — nothing has set an override
                    // on amplihack's behalf, so any override in the environment is the
                    // user's instruction.
                    OverrideOrigin::User,
                    Some(amplihack_utils::litellm_proxy::CliTarget::Claude),
                    claude_config_dir,
                )
            };
            match supervise {
                Some(name) => agent::run_wrapped(
                    &agent::WrapRequest {
                        name: &name,
                        profile: profile_copy.as_deref(),
                        subprocess_safe,
                        no_reflection,
                        claude_args: &args_copy,
                        // Issue #2912: `None` defers to `agent.standing`.
                        // Clap refuses both flags together; `--no-standing`
                        // would win if it did not.
                        standing: (standing || no_standing).then_some(!no_standing),
                    },
                    launch,
                ),
                None => launch(&args_copy),
            }
        }
        Commands::Copilot {
            no_reflection,
            reflection,
            subprocess_safe,
            docker,
            append,
            auto,
            max_turns,
            ui,
            prompt_file,
            args,
        } => {
            if let Some(instruction) = append {
                reject_gateway_append()?;
                return append::run_append(&instruction);
            }
            if auto {
                validate_gateway_auto_mode(auto_mode::AutoModeTool::Copilot, &args)?;
                return auto_mode::run_auto_mode(
                    auto_mode::AutoModeTool::Copilot,
                    max_turns,
                    ui,
                    args,
                    None,
                    None,
                    prompt_file,
                );
            }
            // Issue #621: resolve subprocess-safe context once at dispatch
            // time, then propagate the resolved decision to all downstream
            // code (launch, docker launcher, env builder). Auto-detection
            // signals: explicit --subprocess-safe flag,
            // AMPLIHACK_NONINTERACTIVE=1, or any of stdio not being a TTY.
            // Issue #1525: AMPLIHACK_AGENT_BINARY is not one of them; it
            // names a CLI, not a non-interactive caller. See
            // `resolve_subprocess_safe` and
            // bins/amplihack/tests/issue_1525_agent_binary_is_not_subprocess_safe.rs.
            let env_amplihack_noninteractive =
                std::env::var("AMPLIHACK_NONINTERACTIVE").as_deref() == Ok("1");
            let any_stream_non_tty = crate::util::any_stream_is_non_tty();
            let subprocess_safe_resolved = launch::resolve_subprocess_safe(
                subprocess_safe,
                env_amplihack_noninteractive,
                any_stream_non_tty,
            );
            let no_reflection_effective =
                launch::resolve_no_reflection(reflection, no_reflection, subprocess_safe_resolved);
            tracing::debug!(
                target: "amplihack_cli::commands::copilot",
                explicit_subprocess_safe = subprocess_safe,
                env_amplihack_noninteractive = env_amplihack_noninteractive,
                any_stream_non_tty = any_stream_non_tty,
                subprocess_safe_resolved = subprocess_safe_resolved,
                explicit_reflection = reflection,
                explicit_no_reflection = no_reflection,
                no_reflection_effective = no_reflection_effective,
                "copilot dispatch decision"
            );
            launch::run_launch(
                "copilot",
                "copilot",
                docker,
                false,
                false,
                true,
                false,
                no_reflection_effective,
                subprocess_safe_resolved,
                None,
                args,
                // Issue #1276: not the rustyclawd path — nothing has set an override
                // on amplihack's behalf, so any override in the environment is the
                // user's instruction.
                OverrideOrigin::User,
                Some(amplihack_utils::litellm_proxy::CliTarget::CopilotCli),
            )
        }
        Commands::Codex {
            reset_recovery: _, // Consumed by startup before client resolution/self-heal.
            no_reflection,
            subprocess_safe,
            docker,
            append,
            auto,
            max_turns,
            ui,
            prompt_file,
            local_model,
            args,
        } => {
            if let Some(instruction) = append {
                reject_gateway_append()?;
                return append::run_append(&instruction);
            }
            // A local-model launch (`--local-model` or
            // AMPLIHACK_CODEX_LOCAL_MODEL) is selected, checked and has its
            // inputs read here, before anything is created; `None` for an
            // ordinary launch, which this leaves unchanged.
            let local = launch::codex_local_model::prepare_launch(
                local_model.as_deref(),
                launch::codex_local_model::Conflicts {
                    docker: launch::codex_local_model::docker_request(docker),
                    auto,
                },
            )?;
            if auto {
                validate_gateway_auto_mode(auto_mode::AutoModeTool::Codex, &args)?;
                return auto_mode::run_auto_mode(
                    auto_mode::AutoModeTool::Codex,
                    max_turns,
                    ui,
                    args,
                    None,
                    None,
                    prompt_file,
                );
            }
            // Issue #2005: a recipe step moves to another account at a limit.
            #[cfg(unix)]
            if local.is_none()
                && launch::codex_local_model::docker_request(docker).is_none()
                && let Some(code) = profile::codex_swap::run_step(&args)?
            {
                if code != 0 {
                    std::process::exit(code);
                }
                return Ok(());
            }
            launch::codex_local_model::scoped(local, || {
                launch::run_launch(
                    "codex",
                    "codex",
                    docker,
                    false,
                    false,
                    true,
                    false,
                    no_reflection,
                    subprocess_safe,
                    None,
                    args,
                    // Issue #1276: not the rustyclawd path — nothing has set an override
                    // on amplihack's behalf, so any override in the environment is the
                    // user's instruction.
                    OverrideOrigin::User,
                    None,
                )
            })
        }
        Commands::Amplifier {
            no_reflection,
            subprocess_safe,
            docker,
            append,
            auto,
            max_turns,
            ui,
            prompt_file,
            args,
        } => {
            if let Some(instruction) = append {
                reject_gateway_append()?;
                return append::run_append(&instruction);
            }
            if auto {
                validate_gateway_auto_mode(auto_mode::AutoModeTool::Amplifier, &args)?;
                return auto_mode::run_auto_mode(
                    auto_mode::AutoModeTool::Amplifier,
                    max_turns,
                    ui,
                    args,
                    None,
                    None,
                    prompt_file,
                );
            }
            launch::run_launch(
                "amplifier",
                "amplifier",
                docker,
                false,
                false,
                true,
                false,
                no_reflection,
                subprocess_safe,
                None,
                args,
                // Issue #1276: not the rustyclawd path — nothing has set an override
                // on amplihack's behalf, so any override in the environment is the
                // user's instruction.
                OverrideOrigin::User,
                None,
            )
        }
        Commands::Gemini {
            no_reflection,
            subprocess_safe,
            docker,
            append,
            auto,
            max_turns,
            ui,
            prompt_file,
            args,
        } => {
            if let Some(instruction) = append {
                reject_gateway_append()?;
                return append::run_append(&instruction);
            }
            if auto {
                validate_gateway_auto_mode(auto_mode::AutoModeTool::Gemini, &args)?;
                return auto_mode::run_auto_mode(
                    auto_mode::AutoModeTool::Gemini,
                    max_turns,
                    ui,
                    args,
                    None,
                    None,
                    prompt_file,
                );
            }
            launch::gemini_relaunch::run_gemini_launch(docker, no_reflection, subprocess_safe, args)
        }
        Commands::Agy {
            no_reflection,
            subprocess_safe,
            docker,
            append,
            auto,
            max_turns,
            ui,
            prompt_file,
            args,
        } => {
            if let Some(instruction) = append {
                reject_gateway_append()?;
                return append::run_append(&instruction);
            }
            if auto {
                validate_gateway_auto_mode(auto_mode::AutoModeTool::Agy, &args)?;
                return auto_mode::run_auto_mode(
                    auto_mode::AutoModeTool::Agy,
                    max_turns,
                    ui,
                    args,
                    None,
                    None,
                    prompt_file,
                );
            }
            launch::run_launch(
                "agy",
                "agy",
                docker,
                false,
                false,
                true,
                false,
                no_reflection,
                subprocess_safe,
                None,
                args,
                // Issue #1276: not the rustyclawd path, so any override in the
                // environment is the user's instruction.
                OverrideOrigin::User,
                None,
            )
        }
        Commands::Plugin { command } => dispatch_plugin(command),
        Commands::Memory { command } => dispatch_memory(command),
        Commands::Remote { command } => dispatch_remote(command),
        Commands::IndexCode {
            input,
            db_path,
            legacy_kuzu_path,
        } => memory::run_index_code(
            &input,
            db_path.as_deref().or(legacy_kuzu_path.as_deref()),
            legacy_kuzu_path.is_some(),
        ),

        Commands::IndexScip {
            project_path,
            languages,
        } => memory::run_index_scip(project_path.as_deref(), &languages),
        Commands::QueryCode {
            db_path,
            legacy_kuzu_path,
            json,
            limit,
            command,
        } => query_code::run_query_code(
            command,
            db_path.as_deref().or(legacy_kuzu_path.as_deref()),
            legacy_kuzu_path.is_some(),
            json,
            limit,
        ),
        Commands::Recipe { command } => dispatch_recipe(command),
        Commands::Workflow { command } => workflow::dispatch(command),
        Commands::Mode { command } => dispatch_mode(command),
        Commands::Lock { message } => lock::run_lock(message.as_deref()),
        Commands::Unlock => lock::run_unlock(),
        Commands::LockStatus => lock::run_check(),
        Commands::Version => {
            println!("amplihack-rs {}", crate::VERSION);
            Ok(())
        }
        Commands::Config { command } => config::run_config(command),
        Commands::AgentBinary { shell, working_dir } => {
            agent_binary::run_agent_binary(shell, working_dir)
        }
        Commands::Wait { seconds } => wait::run_wait(seconds),
        Commands::Update { skip_install } => crate::update::run_update(skip_install),
        Commands::Fleet { args } => fleet::run_fleet(args),
        Commands::New {
            file,
            output,
            name,
            skills_dir,
            verbose,
            enable_memory,
            sdk,
            multi_agent,
            enable_spawning,
        } => new_agent::run_new(
            &file,
            output.as_deref(),
            name.as_deref(),
            skills_dir.as_deref(),
            verbose,
            enable_memory,
            &sdk,
            multi_agent,
            enable_spawning,
        ),
        #[allow(non_snake_case)]
        Commands::RustyClawd {
            append,
            no_reflection,
            subprocess_safe,
            auto,
            max_turns,
            ui,
            args,
        } => {
            if let Some(instruction) = append {
                reject_gateway_append()?;
                return append::run_append(&instruction);
            }
            if auto {
                validate_gateway_auto_mode(auto_mode::AutoModeTool::RustyClawd, &args)?;
                return auto_mode::run_auto_mode(
                    auto_mode::AutoModeTool::RustyClawd,
                    max_turns,
                    ui,
                    args,
                    None,
                    None,
                    None,
                );
            }
            rustyclawd::run_rustyclawd(args, no_reflection, subprocess_safe)
        }
        Commands::LiteLlm { command } => match command {
            LiteLlmCommands::VerifyLive(args) => litellm::run_verify_live(args),
        },
        Commands::UvxHelp { find_path, info } => uvx_help::run_uvx_help(find_path, info),
        Commands::Completions { shell } => completions::run_completions(shell),
        Commands::Doctor { args } => doctor::run_doctor(args),
        Commands::ResolveBundleAsset { asset } => {
            let code = crate::resolve_bundle_asset::run_cli(&asset);
            std::process::exit(code);
        }
        Commands::Multitask { command } => dispatch_multitask(command),
        Commands::Orch { command } => orch::dispatch(command),
        Commands::Pr { command } => pr::run(command),
        Commands::SessionTree { command } => session_tree::run(command),
        Commands::Reflect { command } => dispatch_reflect(command),
        Commands::Builder { command } => dispatch_builder(command),
        Commands::Hygiene { command } => dispatch_hygiene(command),
        Commands::CsValidate {
            path,
            level,
            config,
            format,
        } => cs_validate::dispatch(path, level, config, format),
        Commands::McpEval {
            adapter,
            scenario,
            mock,
            output,
            config,
        } => mcp_eval::dispatch(adapter, scenario, mock, output, config),
        Commands::Signal { command } => signal::dispatch(command),
    }
}

fn dispatch_hygiene(command: HygieneCommands) -> Result<()> {
    match command {
        HygieneCommands::Cleanup(args) => hygiene::cleanup::run(args),
        HygieneCommands::ArtifactGuard(args) => hygiene::artifact_guard::run(args),
    }
}

fn dispatch_reflect(command: ReflectCommands) -> Result<()> {
    match command {
        ReflectCommands::Analyze {
            session,
            messages,
            error,
            runtime_dir,
            format,
        } => reflect::run_analyze(&session, &messages, error.as_deref(), runtime_dir, &format),
        ReflectCommands::State {
            session,
            runtime_dir,
            format,
        } => reflect::run_state(&session, runtime_dir, &format),
        ReflectCommands::Clear {
            session,
            runtime_dir,
            format,
        } => reflect::run_clear(&session, runtime_dir, &format),
    }
}

fn dispatch_builder(command: BuilderCommands) -> Result<()> {
    match command {
        BuilderCommands::Claude {
            session,
            messages,
            working_dir,
            out,
            format,
        } => builder::run_claude(&session, &messages, working_dir, out, &format),
        BuilderCommands::Codex {
            input_dir,
            focus,
            out,
            format,
        } => builder::run_codex(&input_dir, focus.as_deref(), out, &format),
        BuilderCommands::ExportOnCompact {
            input,
            root_dir,
            format,
        } => builder::run_export_on_compact(&input, &root_dir, &format),
    }
}

fn dispatch_remote(command: RemoteCommands) -> Result<()> {
    remote::run(command)
}

fn dispatch_plugin(command: PluginCommands) -> Result<()> {
    match command {
        PluginCommands::Install { source, force } => plugin::run_install(&source, force),
        PluginCommands::Uninstall { plugin_name } => plugin::run_uninstall(&plugin_name),
        PluginCommands::Link { plugin_name } => plugin::run_link(&plugin_name),
        PluginCommands::Verify { plugin_name } => plugin::run_verify(&plugin_name),
    }
}

fn dispatch_memory(command: MemoryCommands) -> Result<()> {
    match command {
        MemoryCommands::Tree {
            session,
            memory_type,
            depth,
            backend,
        } => memory::run_tree(session.as_deref(), memory_type.as_deref(), depth, &backend),
        MemoryCommands::Export {
            agent,
            output,
            format,
            storage_path,
        } => memory::run_export(&agent, &output, &format, storage_path.as_deref()),
        MemoryCommands::Import {
            agent,
            input,
            format,
            merge,
            storage_path,
        } => memory::run_import(&agent, &input, &format, merge, storage_path.as_deref()),
        MemoryCommands::Clean {
            pattern,
            backend,
            no_dry_run,
            confirm,
        } => memory::run_clean(&pattern, &backend, !no_dry_run, confirm),
        MemoryCommands::Status => memory::run_status(),
        MemoryCommands::Compact => memory::run_compact(),
        MemoryCommands::Get {
            agent,
            session,
            key,
            db_path,
            format,
        } => memory::agent_kv::run_get(&agent, session, &key, db_path, &format),
        MemoryCommands::Store {
            agent,
            session,
            key,
            value,
            db_path,
            memory_type,
            format,
        } => memory::agent_kv::run_store(
            &agent,
            session,
            &key,
            &value,
            db_path,
            &memory_type,
            &format,
        ),
        MemoryCommands::List {
            agent,
            session,
            db_path,
            format,
        } => memory::agent_kv::run_list(&agent, session, db_path, &format),
        MemoryCommands::Delete {
            agent,
            session,
            key,
            db_path,
            format,
        } => memory::agent_kv::run_delete(&agent, session, &key, db_path, &format),
    }
}

fn dispatch_recipe(command: RecipeCommands) -> Result<()> {
    match command {
        RecipeCommands::Run {
            fresh,
            recipe_path,
            context,
            context_file,
            context_from_file,
            dry_run,
            verbose,
            progress,
            format,
            working_dir,
            step_timeout,
            detach,
            no_detach,
            governor,
        } => {
            if progress {
                anyhow::bail!(
                    "--progress is no longer supported; recipe progress is streamed to stderr by default"
                );
            }
            // Issue #1570: file sources are merged under `-c` here, so
            // `run_recipe` keeps taking `KEY=VALUE` pairs.
            let resolved = recipe::resolve_context_args(
                context_file.as_deref(),
                &context_from_file,
                context.clone(),
            )?;
            // Issue #1976: a removed context key fails closed here, before
            // the --detach branch and before any worktree, tmux or git work.
            recipe::reject_removed_context_keys(&resolved, &mut std::io::stderr())?;
            // Issue #3869: the runner limit variable has no effect. One line
            // says so, here, for attached runs and the --detach parent alike.
            recipe::warn_if_runner_limit_set(&mut std::io::stderr());
            // Issue #3869: nor do the step-timeout flag, variable and key.
            recipe::warn_if_step_timeout_set(
                step_timeout,
                recipe::validate_path(working_dir.as_deref().unwrap_or("."), false)
                    .ok()
                    .as_deref(),
                &mut std::io::stderr(),
            );
            // Issue #1606: --detach / --no-detach, else `recipe.detach` for
            // the directory the steps run in.
            let detach = detach
                || (!no_detach
                    && recipe::validate_path(working_dir.as_deref().unwrap_or("."), false)
                        .is_ok_and(|working| crate::user_config::recipe_detach(&working)));
            if detach && !dry_run {
                let working = recipe::validate_path(working_dir.as_deref().unwrap_or("."), false)?;
                let agent_binary = crate::env_builder::resolve_agent_binary_in(&working);
                let mut args = recipe::detach::pane_args(
                    &recipe_path,
                    dry_run,
                    verbose,
                    &format,
                    working_dir.as_deref(),
                    step_timeout,
                );
                // Issue #1811: the pane's run asks the governor, so it needs
                // the same workstream, class and wait.
                args.extend(governor.to_args());
                if fresh {
                    args.push("--fresh".into());
                }
                return recipe::detach::launch(recipe::detach::Launch {
                    args,
                    context: &resolved,
                    recipe_path: &recipe_path,
                    working_dir: &working,
                    agent_binary: &agent_binary,
                })
                .map_err(|error| {
                    // Issue #3869: a launch stopped by a signal exits as a
                    // stopped foreground run does (130 for SIGINT).
                    match error.downcast_ref::<recipe::run::stop_signal::StoppedBySignal>() {
                        Some(stopped) => {
                            eprintln!("Error: {error:#}");
                            crate::command_error::exit_error(stopped.exit_code())
                        }
                        None => error,
                    }
                });
            }
            let context = resolved;
            recipe::run_recipe_fresh(
                &recipe_path,
                &context,
                dry_run,
                verbose,
                &format,
                working_dir.as_deref(),
                step_timeout,
                &governor,
                fresh,
            )
        }
        RecipeCommands::Guide {
            target,
            text,
            file,
            from_step,
        } => recipe::guide::run_guide(&target, &text, file.as_deref(), from_step),
        RecipeCommands::Guidance { command } => recipe::guidance::run_guidance(command),
        RecipeCommands::Stop { target } => recipe::stop::run_stop(&target),
        RecipeCommands::Waiting { json } => recipe::waiting::run_waiting(json),
        RecipeCommands::Await(args) => recipe::await_answer::run_await(args),
        RecipeCommands::Resume { target, json } => {
            recipe::await_answer::resume::run_resume(&target, json)
        }
        RecipeCommands::CloseRun {
            run_id,
            outcome,
            pr,
            repo,
            json,
        } => recipe::await_answer::close::run_close_run(
            &run_id,
            &outcome,
            pr.as_deref(),
            repo.as_deref(),
            json,
        ),
        RecipeCommands::DetachedChild { log, spec } => {
            let code = recipe::detach::run_detached_child(&spec, &log)?;
            if code == 0 {
                Ok(())
            } else {
                Err(crate::command_error::exit_error(code))
            }
        }
        RecipeCommands::List {
            recipe_dir,
            format,
            tags,
            verbose,
        } => recipe::run_list(recipe_dir.as_deref(), &format, &tags, verbose),
        RecipeCommands::Validate {
            file,
            verbose,
            format,
        } => recipe::run_validate(&file, verbose, &format),
        RecipeCommands::Show {
            name,
            format,
            no_steps,
            no_context,
        } => recipe::run_show(&name, &format, !no_steps, !no_context),
    }
}

fn dispatch_mode(command: ModeCommands) -> Result<()> {
    match command {
        ModeCommands::Detect => mode::run_detect(),
        ModeCommands::ToPlugin => mode::run_to_plugin(),
        ModeCommands::ToLocal => mode::run_to_local(),
    }
}

fn dispatch_multitask(command: MultitaskCommands) -> Result<()> {
    match command {
        MultitaskCommands::Run {
            config,
            mode,
            recipe,
            max_runtime,
            timeout_policy,
            dry_run,
        } => multitask::run_multitask(
            &config,
            &mode,
            &recipe,
            max_runtime,
            timeout_policy.as_deref(),
            dry_run,
        ),
        MultitaskCommands::Cleanup { config, dry_run } => multitask::run_cleanup(&config, dry_run),
        MultitaskCommands::Status { base_dir } => multitask::run_status(base_dir.as_deref()),
    }
}

#[cfg(test)]
mod gateway_dispatch_tests {
    use super::*;
    use crate::test_support::{EnvGuard, HomeGuard};

    #[test]
    fn gateway_rejects_append_and_uncontrolled_auto_mode_before_dispatch() {
        let _guard = crate::test_support::home_env_lock()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let _gateway_env = EnvGuard::set([
            (
                amplihack_utils::litellm_proxy::ENDPOINT_ENV,
                "https://gateway.example.com",
            ),
            (amplihack_utils::litellm_proxy::API_KEY_ENV, "gateway-key"),
            (amplihack_utils::litellm_proxy::MODEL_ENV, "gateway-model"),
        ]);

        assert!(reject_gateway_append().is_err());
        assert!(
            validate_gateway_auto_mode(
                auto_mode::AutoModeTool::Copilot,
                &["--agent".to_string(), "uncontrolled".to_string()]
            )
            .is_err()
        );
        assert!(validate_gateway_auto_mode(auto_mode::AutoModeTool::Codex, &[]).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn auto_mode_rejects_unverified_claude_before_staging_or_session_tracking() {
        use std::fs;
        use std::os::unix::fs::PermissionsExt;

        let _guard = crate::test_support::home_env_lock()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let home = tempfile::tempdir().unwrap();
        let binary = home.path().join("claude");
        fs::write(
            &binary,
            "#!/bin/sh\n\
             if [ \"$1\" = --version ]; then printf '2.1.248\\n'; exit 0; fi\n\
             touch \"$HOME/auto-child-launched\"\n",
        )
        .unwrap();
        let mut permissions = fs::metadata(&binary).unwrap().permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&binary, permissions).unwrap();
        let binary = binary.to_string_lossy().into_owned();
        let _home = HomeGuard::set(home.path());
        let _gateway_env = EnvGuard::set([
            (
                amplihack_utils::litellm_proxy::ENDPOINT_ENV,
                "https://gateway.example.com",
            ),
            (amplihack_utils::litellm_proxy::API_KEY_ENV, "gateway-key"),
            (amplihack_utils::litellm_proxy::MODEL_ENV, "gateway-model"),
            ("AMPLIHACK_CLAUDE_BINARY_PATH", binary.as_str()),
        ]);

        let error = validate_gateway_auto_mode(
            auto_mode::AutoModeTool::Claude,
            &["-p".to_string(), "ship safely".to_string()],
        )
        .expect_err("an unverified future Claude release must fail closed");

        assert!(format!("{error:#}").contains("2.1.247"));
        assert!(!home.path().join("auto-child-launched").exists());
        assert!(
            !home.path().join(".amplihack").exists(),
            "capability rejection must precede auto-mode staging and tracking"
        );
    }
}
