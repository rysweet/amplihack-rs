# amplihack

**Agentic coding framework for Claude Code, Microsoft Amplifier, GitHub Copilot CLI, and Codex that uses specialized AI agents to accelerate software development through intelligent automation and collaborative problem-solving.**

## What is amplihack?

amplihack is a development framework for popular coding agent systems (Claude Code, Microsoft Amplifier, GitHub Copilot CLI, and Codex) that leverages multiple specialized AI agents working together to handle complex software development tasks. It combines ruthless simplicity with powerful capabilities to make AI-assisted development more effective and maintainable.

## Quick Navigation

**New to amplihack?** Start here:

- [Get Started](#-get-started) - Installation and first steps
- [Core Concepts](#-core-concepts) - Philosophy and principles
- [Amplihack Tutorial](tutorials/amplihack-tutorial.md) - Comprehensive 60-90 minute tutorial

**Looking for something specific?**

- [Repair a Codex installation](howto/repair-codex-installation.md) - Resolve incomplete packages and missing helpers
- [Codex installation validation](reference/codex-installation-validation.md) - Startup checks, overrides, and recovery policy
- [Code Atlas](atlas/index.md) - Architecture diagrams, dependency maps, and bug hunt results
- [Test binary isolation](reference/test-binary-isolation.md) - How test builds link large executables into fake homes instead of copying them
- [Commands & Operations](#%EF%B8%8F-commands--operations) - Execute complex tasks
- [Workflows](#-workflows) - Structured development processes
- [Agents & Tools](#-agents--tools) - Specialized AI capabilities
- [Troubleshooting](#-troubleshooting--discoveries) - Fix common issues

---

## 🚀 Get Started

Everything you need to install and configure amplihack.

### Prerequisites

- Rust 1.88+ / cargo
- Node.js 18+ / npm
- git
- cmake and a C/C++ toolchain for LadybugDB

### Choose Your Tool

amplihack works with multiple agentic coding tools. Choose the one that fits your workflow:

```sh
# Install, then launch with Claude Code (default)
npx --yes --package=git+https://github.com/rysweet/amplihack-rs.git -- amplihack install
amplihack claude

# Or launch with Microsoft Amplifier
amplihack amplifier

# Or launch with GitHub Copilot CLI
amplihack copilot
```

**Tool Compatibility Matrix:**

| Feature             | Claude Code | Amplifier | Copilot CLI | Codex      |
| ------------------- | ----------- | --------- | ----------- | ---------- |
| Plugin Architecture | ✅ Yes      | ❌ No     | ❌ No       | ❌ No      |
| Per-Project Staging | ✅ Yes      | ✅ Yes    | ✅ Yes      | ✅ Yes     |
| All Agents (42)     | ✅ Yes      | ✅ Yes    | ✅ Yes      | ⚠️ Limited |
| All Skills (120)    | ✅ Yes      | ✅ Yes    | ✅ Yes      | ⚠️ Limited |
| All Commands (31)   | ✅ Yes      | ✅ Yes    | ✅ Yes      | ⚠️ Limited |
| Workflows           | ✅ All      | ✅ All    | ✅ All      | ⚠️ Limited |
| Auto Mode           | ✅ Yes      | ✅ Yes    | ✅ Yes      | ⚠️ Limited |

See [amplihack-rs parity](amplihack-rs-parity.md) for subprocess
prompt delivery support across Claude Code, Amplifier, Copilot CLI, and Codex.

**New to amplihack?** After launching, try the interactive tutorial:

```
Task(subagent_type='guide', prompt='I am new to amplihack. Teach me the basics.')
```

The guide agent will walk you through workflows, prompting strategies, and hands-on exercises (60-90 minutes).

### Plugin Architecture ⭐ NEW

Centralized plugin system that works across all your projects:

- [Plugin Installation Guide](plugin/INSTALLATION.md) - Install amplihack as a global plugin (Claude Code only)
- [Plugin Architecture Overview](plugin/ARCHITECTURE.md) - How the plugin system works
- [Migration Guide](plugin/MIGRATION.md) - Migrate from per-project to plugin mode
- [CLI Reference](plugin/CLI_REFERENCE.md) - Complete command-line reference

**Note**: The plugin guides above describe Claude Code. Codex uses its native local marketplace package and command hooks; Microsoft Amplifier and GitHub Copilot CLI use framework staging.

### Installation

- [Prerequisites](PREREQUISITES.md) - System requirements and dependencies
- [Interactive Installation](INTERACTIVE_INSTALLATION.md) - Step-by-step setup wizard
- [Quick Start](../README.md) - Basic usage and first commands
- [Stale Wrapper Repair Tutorial](tutorials/repair-install-update-path-conflicts.md) - Learn how install/update keeps the Rust binary first and refreshes stale assets
- [Repair Stale Wrappers and PATH Conflicts](howto/repair-install-update-path-conflicts.md) - Quarantine stale Python/uvx wrappers and make `~/.local/bin/amplihack` resolve first
- [Update amplihack with gh's login](howto/update-with-gh-login.md) - Use gh's existing login for release lookup and download, and read a GitHub rate-limit refusal
- [Repair a Stale Framework Bundle](howto/repair-stale-framework-bundle.md) - Replace stale installed `amplifier-bundle` assets, and what to do when install refuses a source
- [Find Installed Skills and Agents](howto/find-installed-skills-and-agents.md) - Search the index of every skill and agent amplihack installs with `amplihack directory find`, and use an entry you find ([reference](reference/directory-command.md))
- [Choose Listed Skills and Agents](howto/choose-listed-skills-and-agents.md) - Extend the default set, remove an extension or restore the full lists for installed tools
- [Use the frontend-design Skill](howto/use-the-frontend-design-skill.md) - Load Anthropic's frontend-design skill for user-interface work, show the agent screenshots before and after, and choose its model tier
- [Switch Off Routing and Preferences Text](howto/switch-off-routing-and-preferences-text.md) - Leave out the routing text or the repeated preferences table, for one launch or for good
- [Manage Claude Login Profiles](howto/claude-profiles.md) - Keep multiple Claude Code logins in separate `CLAUDE_CONFIG_DIR` profiles that share one session store ([reference](reference/profile-command.md), [ccswitch review](reviews/ccswitch-review.md))
- [Usage-Limit Waits and Limit Records](reference/usage-limit-waits.md) - A step that meets a usage, spend or credit limit records it for its login, waits for room and continues; what ends a step, the record format, the `waiting_for_capacity` line
- [Wait for a Usage-Limit Reset](howto/claude-profiles.md#waiting-for-a-usage-limit-reset) - Let a recipe step that hits a Claude usage limit wait for the reset, for another stored login to show capacity, or for the rotator to move a new login into `~/.claude`, and run once more ([reference](reference/profile-command.md#usage-limit-wait))

### Configuration

#### Tool-Specific Setup

**Claude Code (Default)**

- Requires: `$ANTHROPIC_API_KEY` environment variable for Anthropic models
- Plugin mode: Install globally with [Plugin Installation Guide](plugin/INSTALLATION.md)
- [Claude Code native plugin installation](howto/install-claude-code-plugin.md) - Marketplace setup and shared immutable runner delivery
- Per-project mode: Copy `~/.amplihack/.claude/` directory to your project
- Azure OpenAI: Configure via environment variables

**Microsoft Amplifier**

```sh
amplihack amplifier
```

Amplifier walks you through model configuration on first startup. Supports all Amplifier-compatible models including Claude, GPT-4, and local models.

**GitHub Copilot CLI**

```sh
amplihack copilot
```

- Uses GitHub Copilot models (switch with `/model` command)
- Adaptive hooks enable preference injection and context loading
- All 37 bundled agents available via `--agent <name>` flag
- See [GitHub Copilot CLI](COPILOT_CLI.md) for complete guide
- See [How to Use amplihack with a Non-Claude Agent](howto/use-non-claude-agent.md) for `AMPLIHACK_AGENT_BINARY` propagation and nested Copilot compatibility details
- Follow the [Copilot parity control-plane tutorial](tutorials/copilot-parity-control-plane.md) for step-by-step setup and validation
- Use [How to Configure the Copilot Parity Control Plane](howto/configure-copilot-parity-control-plane.md) to pin the runner, pick the hook engine, and verify XPIA behavior
- Read [Understanding the Copilot Parity Control Plane](concepts/copilot-parity-control-plane.md) for the architecture and trade-offs
- Use the [Copilot Parity Control Plane Reference](reference/copilot-parity-control-plane.md) for precedence, hook contracts, and environment variables

**Codex**

- [Use Amplihack with Codex](howto/install-codex-plugin.md) - Install native skills and hooks, launch sessions, and run recipes
- [Recover an interrupted Codex installation](howto/install-codex-plugin.md#recover-an-interrupted-installation) - Retry safely or preserve a pending journal with `--reset-recovery`
- [Codex agent-step launch flags](reference/launch-flag-injection.md#codex-agent-step-flags) - Sandbox, hook trust, and the directory-check bypass for validated review launch directories
- [Run amplihack codex with a Local Model](howto/run-codex-with-a-local-model.md) - Interactive sessions, single tasks and recipe agent steps on a model served from your own machine, with a small prompt
- [Codex Local-Model Launches](reference/codex-local-model-launch.md) - Selection, the generated Codex home, its `config.toml` and `hooks.json`, refresh, nested launches and errors
- [Runner validation reference](reference/recipe-runner-validation.md) - Capability schema, provider compatibility, managed provenance, installer downgrade guard, and diagnostics
- [Recipe Context Transport Reference](reference/recipe-context-transport.md) - How `recipe run` hands context to the runner without argv
- [Workflow context transport](reference/workflow-context-transport.md) - File-first authority, structured verifier objects, legacy compatibility, and consumer verdict policies
- [Native plugin probe](reference/codex-native-plugin-probe.md) - Probe time limits, failure classification and error messages
- [Native installer ownership](concepts/codex-installation-ownership.md) - Packaging, hook ownership, locking, and recovery
- [Codex ownership ledger migration](CODEX_OWNERSHIP_MIGRATION.md) - Safe upgrade of legacy schema 1 ownership proofs

#### General Configuration

- [User Configuration](reference/user-config.md) - Persistent defaults in `~/.amplihack/config.toml` and `.amplihack/config.toml`, and the `amplihack config` command
- [Dangerous Command Policy](reference/dangerous-command-policy.md) - The single list of dangerous commands amplihack ships, the Claude `permissions.deny` entries, Codex execpolicy rules file and Copilot CLI launch flags written from it, and the `policy.deny_commands` key that adds to it
- [Config Write Durability](concepts/config-write-durability.md) - Why the first-launch save of `node.heap_consent` skips `fsync` while `config set` and `config unset` keep it
- [AMPLIHACK_* Environment Variable Audit](reference/amplihack-env-vars.md) - Every `AMPLIHACK_*` name classified as user preference, internal or test-only, with its config key
- [Model Tiers](reference/model-tiers.md) - How a recipe step's `fast`, `standard` or `strong` tier becomes a model and, on Codex, a reasoning effort: the per-harness mapping, precedence, the fall-back to a harness default, instance and per-step overrides, and the run-summary section that names what each step ran on
- [Put Recipe Steps on Model Tiers](howto/set-model-tiers.md) - Change one cell of the mapping, fill in a harness column, move one step, force one model everywhere, run small-change reviews as one pass, and read back what a run spent
- [Profile Management](PROFILE_MANAGEMENT.md) - Multiple environment configurations
- [Hook Configuration](HOOK_CONFIGURATION_GUIDE.md) - Customize framework behavior
- [Artifact Guard](artifact-guard.md) - Guard for broad staging, pre-commit, and workflow publication artifacts
- [Configure Workflow Runtime Isolation](howto/configure-workflow-runtime-isolation.md) - Keep generated workflow runtime output outside commit worktrees
- [Clean Up After Recipe Runs](howto/clean-up-after-recipe-runs.md) - Where runs write, end-of-run cleanup, folders kept because they hold unsaved Git work, when a checkout's build target is removed, linked targets, and `amplihack cleanup` for worktrees, targets, temporary folders and old logs
- [Memory Configuration Consent](features/memory-consent-prompt.md) - Intelligent memory settings with timeout protection
- [Verify .claude/ Staging](howto/verify-claude-staging.md) - Check that framework files are properly staged
- [Verify Runtime Asset Resolution](howto/verify-runtime-asset-resolution.md) - Check helper, session, hooks, and multitask asset parity
- [Verify Framework Injection](howto/verify-framework-injection.md) - Check that AMPLIHACK.md injection is working
- [Enable Blarify Code Indexing](howto/enable-blarify.md) - Opt-in code graph indexing with env var, non-interactive mode, and staleness detection

### Deployment

- [Release Installation](howto/first-install.md) - Install from published binaries or source
- [Install Manifest](reference/install-manifest.md) - Understand installed files and uninstall state
- [Claude Profiles How-To](howto/claude-profiles.md) - Separate Claude logins per profile, shared sessions, and what a new profile inherits
- [Rotate Claude Logins](howto/claude-profile-rotation.md) - Keep `~/.claude` on the account with the most capacity with `amplihack profile rotate`, and resume sessions stopped by a usage limit
- [Passed Resets and Session Evidence in the Rotator](bugfixes/issue-3601-reset-recovery.md) - When the rotator reads a login whose stored reset has passed, which processes do not make a profile `session running`, and the lines for a credit login with a running session
- [Keep a Session Running After Its Process Exits](howto/keep-sessions-running.md) - Mark a supervised session as standing so it is relaunched with `claude --continue` in its own pane when its process exits
- [Bring Agent Sessions Back After a Terminal Loss](howto/supervise-agent-sessions.md) - Register long-lived Claude sessions with `amplihack agent` and let a supervisor service resume them from their saved conversation
- [Keep Tests from Leaking Rotator Daemons](howto/keep-tests-from-leaking-rotator-daemons.md) - How tests avoid starting a real `rotate watch --spawned` daemon, and the CI leak check that catches one
- [How a Test's Rotator Ends with Its Test](concepts/test-rotator-lifetime.md) - Why a rotator started by a killed test used to leak, and the lifetime pipe that now stops it
- [Keep Tests off the Host Process Table](howto/keep-tests-off-the-host-process-table.md) - How `amplihack profile` tests read a fake `/proc` through `AMPLIHACK_TEST_PROC_ROOT` or, in lib tests, a per-thread scope and a shared empty default, the `FakeProc` builder, and the guard that fails a test reading host processes
- [Keep Tests out of the Real Profile Root](howto/keep-tests-out-of-the-real-profile-root.md) - How tests avoid writing real profiles' `settings.json`, and the guard that fails the run when one changes
- [Keep Tests from Writing to an Inherited Claude Profile](howto/keep-tests-from-writing-to-an-inherited-claude-profile.md) - The shared helper that clears `CLAUDE_CONFIG_DIR`, `AMPLIHACK_CLAUDE_PROFILE`, `AMPLIHACK_CLAUDE_PROFILE_ROOT`, `AMPLIHACK_CLAUDE_AUTO_SWITCH` and `AMPLIHACK_HOME` wherever a test sets `HOME`, `with_config_dir` for tests that need one set, and the behaviour test that leaves a stand-in profile byte-identical (#2922)
- [Give Test Logins a Fake Account Identity](howto/give-test-logins-a-fake-account-identity.md) - How profile tests give fake logins a server identity, seed logins in rotate unit tests, re-issue a credential when its account changes, and test the no-record case
- [Keep Tests from Changing PATH and HOME](howto/keep-tests-from-changing-path-and-home.md) - How tests give a child process its `PATH` and `HOME` without changing the test process, and how to test a timeout so that host load cannot fail it
- [Keep Tests from Prompting for Git Credentials](howto/keep-tests-from-prompting-for-git.md) - Why git under plain `timeout` stops on `SIGTTIN`, the settings that stop test and amplihack git from prompting, and how to run long commands safely
- [Keep Shell Test Stubs from Blocking on stdin](howto/keep-test-stubs-from-blocking-on-stdin.md) - Why a multi-mode shell stub dispatches before it reads stdin, which `orch helper` modes take a blob, the null stdin the bundled-tool helper gives every call, and the FIFO check that proves a stub never opens stdin (#2582)
- [Run recipe::run Tests Inside a Recipe Session](howto/run-recipe-tests-inside-a-recipe-session.md) - How `recipe::run` tests clear the outer run's `AMPLIHACK_*` variables with `clear_outer_run_env()` and `OUTER_RUN_IDENTITY_VARS`, so they pass inside a recipe run (#1984)
- [Keep Recipe Shell Tests out of the Shared Work Root](howto/keep-recipe-shell-tests-out-of-the-shared-work-root.md) - How the recipe shell suites source `recipe-test-env.sh` to clear an inherited `AMPLIHACK_WORK_ROOT`, how a Rust test starts a suite through `isolated()`, and the behaviour test that checks the outside work root stays empty (#2712)
- [Run Tests Against the Pinned Recipe Runner](howto/run-tests-against-the-pinned-recipe-runner.md) - How runner-backed tests build `recipe-runner-rs` at the pinned revision into a test-private cache, the `RECIPE_RUNNER_RS_PATH` and `RECIPE_RUNNER_QA_BINARY` overrides and their receipt check, and how to prove a test does not use the host runner (#2658)
- [Keep Tests Passing Under Host Load](howto/keep-tests-passing-under-host-load.md) - Wait on events and conditions under two hang guards, inject a clock, write stubs without `ETXTBSY`, use the debug-only knobs including the probe wait, review event waits, and validate timing policy with an injected clock
- [Wait Without Leaving Orphan Processes](howto/wait-without-orphan-processes.md) - Wait with `amplihack wait --seconds N` or `wait $pid`, use uutils `timeout` safely, and what the tail-follow guard in the `pre-tool-use` hook denies
- [`amplihack profile` Reference](reference/profile-command.md) - Seeding allowlists, the `profile usage` command, auto-switch, `profile rotate`, security rules, and errors
- [Claude Profiles: the Rotator After an Install](reference/claude-profiles.md) - How a running login rotator switches to the binary `amplihack install` or `update` publishes, and the `binary:` line of `rotate status`
- [Profile Organisation Affinity](reference/profile-organisation-affinity.md) - Same-organisation selection, crossing restrictions and session warnings
- [Capacity Governor](reference/capacity-governor.md) - How recipe runs and agent launches are admitted, made to wait or refused (exit 80) from session and weekly budgets, and `amplihack governor status`
- [`amplihack sessions` Reference](reference/sessions-command.md) - Archive old Claude Code session logs out of `~/.claude/projects`, restore one, and the rotator's daily run
- [`amplihack agent` Reference](reference/agent-command.md) - Register flags, `amplihack claude --supervise`, the supervisor pass, result texts, status formats, the registry and the systemd unit
- [Install/Update PATH Conflict Reference](reference/install-update-path-conflicts.md) - Rust binary precedence, stale wrapper neutralization, and PATH profile persistence
- [Update Release Lookup Reference](reference/update-release-lookup.md) - When update uses gh, the commands it runs, the download checks and the 403 and 429 message
- [Framework Bundle Compatibility](reference/framework-bundle-compatibility.md) - Atomic bundle refresh and active `orch_helper.py` rejection
- [Framework Source Selection](reference/framework-source-selection.md) - Which source install, update and self-heal stage the bundle from, the release tag fetch, the manifest check and file modes
- [Versioned Install Layout](concepts/versioned-install-layout.md) - Releases under `~/.amplihack/releases`, atomic link switch, in-use cleanup and why an install leaves running recipe runs alone
- [Azure Integration](AZURE_INTEGRATION.md) - Deploy to Azure cloud
- [External LiteLLM Gateway](features/README.md#external-litellm-gateway) - Route supported local agents through an operator-managed gateway
- [External LiteLLM Gateway Tutorial](tutorials/external-litellm-gateway.md) - Configure a protected route to an existing gateway
- [Operate an External LiteLLM Route](howto/operate-external-litellm-route.md) - Rotate, disable, and troubleshoot routing
- [Verify Real LiteLLM Clients](howto/verify-live-litellm-clients.md) - Attest Claude Code, Copilot CLI, and RustyClawd on a trusted host
- [External LiteLLM Boundary](concepts/external-litellm-boundary.md) - Understand the external-only trust and data boundaries
- [External LiteLLM Environment Reference](reference/environment-variables.md#external-litellm-gateway-variables) - Look up the gateway configuration contract
- [LiteLLM Live Verification Contract](reference/litellm-live-verification.md) - Review host controls, evidence, diagnostics, and exit codes

---

## 💡 Core Concepts

Understand the philosophy and architecture behind amplihack.

### Philosophy & Principles

- [Development Philosophy](PHILOSOPHY.md) - Ruthless simplicity and modular design
- [This Is The Way](THIS_IS_THE_WAY.md) - Best practices and patterns
- [Workspace Pattern](WORKSPACE_PATTERN.md) - Organize your development environment
- [Trust & Anti-Sycophancy](claude/context/TRUST.md) - Honest agent behavior

### Architecture

- [Project Overview](claude/context/PROJECT.md) - System architecture
- [Development Patterns](claude/context/PATTERNS.md) - Proven implementation patterns
- [Unified Staging Architecture](concepts/unified-staging-architecture.md) - How .claude/ staging works across all commands
- [Framework Injection Architecture](concepts/framework-injection-architecture.md) - How AMPLIHACK.md injection works
- [Unified Distributed Cognitive Memory](concepts/unified-distributed-cognitive-memory.md) - Planned architecture for deterministic cluster-wide memory retrieval
- [Goal-Seeking Agents](GOAL_SEEKING_AGENTS.md) - Overview of generated agents and the shared LearningAgent engine
- [LearningAgent Module Architecture](concepts/learning-agent-module-architecture.md) - How the refactored LearningAgent is split into focused modules
- [LearningAgent Refactor Tutorial](tutorials/learning-agent-refactor-tutorial.md) - Walk through learning, retrieval, and temporal answering in the split module design
- [Maintain the Refactored LearningAgent](howto/maintain-learning-agent-modules.md) - Contributor workflow for changing ingestion, retrieval, temporal logic, and synthesis
- [LearningAgent Module Reference](reference/learning-agent-module-reference.md) - Public API, configuration knobs, ownership map, and validation commands
- [How to Use Blarify Code Graph](howto/blarify-code-graph.md) - Enable, query, and configure
- [Enable Blarify Code Indexing](howto/enable-blarify.md) - `AMPLIHACK_ENABLE_BLARIFY`, non-interactive skip, staleness detection
- [Blarify Architecture](blarify_architecture.md) - Understanding the Blarify integration
- [Documentation Knowledge Graph](documentation_knowledge_graph.md) - How docs connect
- [amplihack-rs Parity Reference](amplihack-rs-parity.md) - Subprocess prompt delivery capabilities, configuration, diagnostics, and Rust API
- [Large Payload Delivery to Child Processes](concepts/large-payload-delivery.md) - Why large prompts, recipe context and GitHub bodies stay out of argv and environment values (`E2BIG`, `MAX_ARG_STRLEN`)
- [Why Prompt Text Stays Out of argv](concepts/prompt-text-out-of-argv.md) - Why no contract, prompt or brief text appears in an agent's `/proc/<pid>/cmdline` (#2030)
- [Recipe Context Transport Reference](reference/recipe-context-transport.md) - `context_file_v1`, the 0600 context file in the runtime folder, the `--set` path for a runner older than the pin, cleanup and errors (#2582)
- [Stop Background Jobs by PID](howto/stop-background-jobs-by-pid.md) - Stop your own job by `$!` or process group, never by pattern, and time-box tests with the runner's options (#2582)
- [Agent Prompt Channels Reference](reference/agent-prompt-channels.md) - Per-launch-path channels, the contract file, the Claude Code 2.1.319 version gate, the `amplihack claude` passthrough rewrite and errors
- [Gemini Agent Binary Reference](reference/gemini-agent-binary.md) - `amplihack gemini`: resolution, launch flags, the private prompt copy, the per-launch hooks settings file, and the hooks Gemini has no equivalent for (#3819)
- [agy Agent Binary Reference](reference/agy-agent-binary.md) - `amplihack agy`, Google's Antigravity CLI: resolution, launch flags, hooks, skills and agents, limit stops, and where agy differs from its documentation (#3827)
- [Launcher Output Streams Reference](reference/launcher-output-streams.md) - Launcher notices go to stderr, so stdout of `amplihack <agent> -p` is only the agent's output (#2585)
- [Check Agent Processes for Prompt Text](howto/check-agent-argv-for-prompt-text.md) - Run the `/proc` check and fix version-gate failures
- [Large Payload Delivery Reference](reference/large-payload-delivery.md) - `file-reference` mode, sync and async stdin writers, runner value spill, UTF-8 truncation, reasoner bounds, `--prompt-file`, and `workflow_body_file.sh`
- [`amplihack-turn` Turn Driver Reference](reference/amplihack-turn-api.md) - Agent-generic turn model: `AgentSession` / `Channel` / `NextPrompt`, the `run_session_loop` driver (run-to-completion, no wall-clock cap), and the relocated `SerialTurnDriver` / `CopilotTurnRunner` / `build_turn_argv` / `ToolAllowlist` primitives
- [`amplihack-supply-chain-audit` Supply Chain Audit Reference](reference/supply-chain-audit-api.md) - Native Rust `supply-chain-audit` skill: the `amplihack-supply-chain-audit` CLI, 12 audit dimensions, finding/report schemas, `run_audit` / `AuditConfig` / `Finding` / `Severity` library API, accepted-risks configuration, and the seven enforced security invariants
- [Idle Watchdog Concept](concepts/idle-watchdog.md) - Why agentic child processes use idle detection instead of wall-clock timeouts
- [Idle Watchdog Reference](reference/idle-watchdog.md) - `amplihack-utils::idle_watchdog` API, configuration, and per-site behavior
- [Use the Idle Watchdog](howto/use-idle-watchdog.md) - Wrap a subprocess call site with idle detection and write the required tests

### Key Features

- [Modular Design](#-modular-design-philosophy) - Self-contained modules (bricks & studs)
- [Zero-BS Implementation](#-zero-bs-implementation) - No stubs or placeholders
- [Specialized AI Agents](#-specialized-ai-agents) - Purpose-built for each task
- [Structured Workflows](#-structured-workflows) - Proven methodologies

---

## 📋 Workflows

Proven methodologies for consistent, high-quality results.

- [Workflow checkpoints and commits](workflows.md) - Implementation checkpoint
  staging and formatting, plus commit identity configuration

### Automatic Workflow Classification ⭐ NEW

**Mandatory at Session Start** (Issue #2353) - amplihack now automatically classifies your request and executes the appropriate workflow when you start a session:

- **4-Way Classification**: Q&A, Operations, Investigation, or Development
- **Recipe Runner Execution**: Code-enforced workflow steps with fail-fast behavior
- **Graceful Fallback**: Recipe Runner → Workflow Skills → Markdown
- **Explicit Command Bypass**: Commands like `/fix`, `/analyze` skip auto-classification

**Quick Reference**:
| Your Request | Classified As | Workflow | Steps |
|--------------|---------------|----------|-------|
| "What is..." | Q&A | Direct answer | 3 |
| "Clean up..." | Operations | Direct execution | 1 |
| "How does X work?" | Investigation | Deep exploration | 6 |
| "Add feature X" | Development | Full workflow | 23 |

**Implementation**: `crates/amplihack-workflows/` - classifier, execution_tier_cascade, session_start modules

### Core Workflows

- [Default Workflow](claude/skills/default-workflow/SKILL.md) - Standard multi-step development process
- [Investigation Workflow](claude/workflow/INVESTIGATION_WORKFLOW.md) - Deep codebase analysis and understanding
- [PR Recovery Readiness](PR_RECOVERY_READINESS.md) - Entry point for existing-PR recovery docs and the canonical readiness contract
- [Publish Workflow Versioning](WORKFLOW_PUBLISH_VERSIONING.md) - Classification-driven commit prefix and version bump (bugfix branches stay on `fix:` and do not bump the workspace version)
- [GitHub API Rate-Limit Tolerance](WORKFLOW_GH_RATE_LIMIT_TOLERANCE.md) - Shared `gh` retry library: classify auth/rate-limit/transient errors, wait for the authoritative reset or fall back to REST, with credential redaction
- [GitHub Repo Identity Parser](reference/workflow-github-repo-identity.md) - The one shared `parse_github_repo_identity` used by every workflow helper and the terminal-state recipe: accepted origin forms, hostile-userinfo rejection, helper lookup, the self-hosting reinstall requirement, and the Rust parsers (issue #1642)
- [Document-Driven Development (DDD)](document_driven_development/README.md) - Documentation-first approach for large features

### DDD Deep Dive

Document-Driven Development is a systematic methodology where documentation comes first and acts as the specification.

- **Core Concepts**
  - [Overview](document_driven_development/README.md) - What is DDD and when to use it
  - [Core Concepts](document_driven_development/core_concepts/README.md) - File crawling, context poisoning, retcon writing
  - [File Crawling](document_driven_development/core_concepts/file_crawling.md) - Systematic file processing
  - [Context Poisoning](document_driven_development/core_concepts/context_poisoning.md) - Preventing inconsistencies
  - [Retcon Writing](document_driven_development/core_concepts/retcon_writing.md) - Present-tense documentation

- **Implementation Phases**
  - [Phase 0: Planning](document_driven_development/phases/00_planning_and_alignment.md) - Define scope and objectives
  - [Phase 1: Documentation](document_driven_development/phases/01_documentation_retcon.md) - Write the spec
  - [Phase 2: Approval](document_driven_development/phases/02_approval_gate.md) - Review and validate
  - [Phase 3: Code Planning](document_driven_development/phases/03_implementation_planning.md) - Implementation strategy
  - [Phase 4: Implementation](document_driven_development/phases/04_code_implementation.md) - Build it
  - [Phase 5: Testing](document_driven_development/phases/05_testing_and_verification.md) - Verify behavior
  - [Phase 6: Cleanup](document_driven_development/phases/06_cleanup_and_push.md) - Final touches

- **Reference**
  - [Reference Materials](document_driven_development/reference/README.md) - Practical resources
  - [Checklists](document_driven_development/reference/checklists.md) - Phase verification
  - [Tips for Success](document_driven_development/reference/tips_for_success.md) - Best practices
  - [Common Pitfalls](document_driven_development/reference/common_pitfalls.md) - What to avoid
  - [FAQ](document_driven_development/reference/faq.md) - Common questions

### Recipe Runner

Code-enforced workflow execution engine with declarative YAML recipes.

- [Resume After a Usage Limit](howto/resume-recipe-after-usage-limit.md) - **Planned:** relaunch the same issue, inspect the restart step, or use `--fresh`
- [Recovery after a Recipe Usage Limit](concepts/recipe-usage-limit-recovery.md) - **Planned:** latest-attempt eligibility, nested replay, and compatibility
- [Recipe Recovery Reference](reference/recipe-recovery.md) - **Planned:** persistence policies, resources, durable storage, and runner contracts
- [Recipe Runner Architecture](concepts/recipe-runner-architecture.md) - Execution and recovery ownership across the CLI and runner
- [Why a Recipe Run Does Not Trace Git Commands](concepts/no-git-command-tracing.md) - Why the ptrace observer and Git-command journal were removed, how named-checkout execution works, and what a tamper-resistant record would require (#2738)
- [Recipe Command Reference](reference/recipe-command.md) - Launch flags, detached execution, and recovery decisions

- [Recipe Runner Overview](recipes/README.md) - Architecture, YAML format, and creating custom recipes
- [UltraThink Recipe Runner Integration](recipes/RECIPE_RUNNER_ULTRATHINK_INTEGRATION.md) - How ultrathink uses Recipe Runner for code-enforced workflow execution
- [Recipe CLI Commands How-To](howto/recipe-cli-commands.md) - Task-oriented guide for using recipe commands
- [Dev-Orchestrator Routing Contract](reference/dev-orchestrator-routing.md) - Issue #749 target rules for Development and hybrid workstream routing
- [Verify Dev-Orchestrator Routing](howto/verify-dev-orchestrator-routing.md) - Check deterministic Development-to-default-workflow routing from the CLI
- [Quick-Change Recipe](reference/quick-change-recipe.md) - Single-session recipe for small changes: diff limits, hand-over to default-workflow, routing precedence and the `Workflow:` log line, `-c workflow=`
- [Auto-Drive-Light Recipe](reference/auto-drive-light.md) - Smaller drive-to-merge recipe for small PRs: eligibility rules, escalation to auto-drive-to-merge, the task id its follow-up issues name, and the per-finding follow-up model it shares with auto-drive-to-merge
- [Correlate Recipe Runs with Logs](howto/correlate-recipe-runs.md) - Match terminal output, final JSON, child process IDs, and runner log paths by run ID
- [Model Tiers](reference/model-tiers.md) - The tier a recipe agent step declares, the per-harness model and effort it maps to, and the combined review pass for small diffs
- [Recipe Executor Environment](reference/recipe-executor-environment.md) - Step-level variables plus subprocess environment contract for forced non-interactive recipe execution
- [Recipe Commit Hook Repair](reference/recipe-commit-hook-repair.md) - How checkpoint and publish steps hand a rejected git `pre-commit` or `pre-push` hook to a fixing agent, retry under loop-health evaluation, and refuse changes to hook configuration
- [Recipe Push Failure Recovery](reference/recipe-push-failure-recovery.md) - How a failed step-15 or step-18c push is judged as a change or environment fault, merged with the remote branch when it is ahead, retried once from a clean environment, and checked by a gate (including a fast-forward check) before the run continues
- [Step Failure Recovery](reference/step-failure-recovery.md) - How an opted-in recipe step sends its failure to a recovery agent that retries after a repair, runs a declared alternative, continues with a record, or hands off to a named owner; record format, recurrence rule and exit 81 (issue #2539)
- [Auto-drive Round Push Before Review](reference/auto-drive-round-push.md) - A Crusty round's fix commits reach the pull request head before the next review, a refused push is recovered by the agent, and step recovery pushes an unpushed commit the run made (issue #2923)
- [Recipe Check Exit Status](reference/recipe-check-exit-status.md) - How test, hook and CI check steps report the real exit status, keep stderr in the step log, and route failures to fix or diagnosis steps (issue #2190)
- [Structured Verdict & Intent Parsing Reference](reference/structured-verdict-parsing.md) - `normalise-verdict` helper, `session-tree register --json`, and the `verdict`/`no_merge`/`goal_status`/`status` fields that replace brittle agent-prose scraping
- [Auto-drive Goal Loop](reference/autodrive-goal-loop.md) - The shared goal-driven agent loop: turns, readings, actions, guidance, turn records, endings, goal contract v1 and known limits (#3129)
- [Auto Drive To Merge Reference](reference/auto-drive-to-merge.md) - Inputs, merge authority, what the agent decides, and how a run ends
- [Auto-drive Evidence and Outcomes](reference/auto-drive-evidence.md) - The 13 criteria, auto-drive's crusty convergence substitution, the PR write-up and reported outcomes
- [Merge-ready Round, Merge and Hand-off](reference/autodrive-merge-ready-round.md) - The agentic merge-ready write-up, the one-word outcome, GitHub-only merge conditions, the hand-off recipe, the run report, which invocations the "success means merged" rule judges, and the loop driver's output kept in the state folder for an `UNREADABLE` hand-off (#2575, #2769, #2849)
- [Auto-drive QA (Criterion 1)](reference/auto-drive-qa.md) - Criterion 1 as a recorded judgement: the measured QA record, the declared QA command from merge-base `qa.toml`, the named recoverable blockers, and how the merge round reads the judgement (#2569)
- [Auto-drive State Permissions](reference/auto-drive-state-permissions.md) - State folders 0700 and files 0600 under any umask; when the evidence check repairs an entry this user owns (slug folders directly under the auto-drive state root), when it refuses, and the `INFO`/`WARNING` repair log line (#2546)
- [Verify a PR Without Merging](howto/verify-pr-with-auto-drive.md) - Planned guide; current no_merge=true does not protect final merging
- [Loop-Health Evaluator Reference](reference/loop-health-evaluator.md) - the reusable `CONTINUE`/`DONE`/`STUCK` agentic loop-health contract, `normalise-loop-verdict`, and why the loop terminator is absence of progress rather than an iteration cap
- [Crusty Completion Contract](reference/autodrive-crusty-completion.md) - Completion-first dispatch for CLEAN and MINOR_ONLY, decision integrity, and follow-up recording before phase completion; preflight skip reasons and recoverable assess and round faults
- [Expected Checks at the Head](reference/autodrive-expected-checks.md) - `autodrive_expected_checks.sh`: CI green means every expected check (required checks and every pull_request workflow job) exists at the head SHA and passed; MISSING, PENDING, RED and UNREADABLE block, and the limits of the expected set (#2186)
- [Build Preflight Decision](reference/autodrive-build-preflight.md) - `autodrive-build` step-01 reports PR facts (`pr_found`, `pr_state`, `blockers`) and the step-02 condition decides build or reuse: no PR builds, an OPEN or MERGED PR is reused, an incomplete search stops with blockers (#2552)
- [Git Repository Environment Helper](reference/git-repo-env-helper.md) - `git-repo-env.sh`: the one shell list of `GIT_*` repository selectors and outer-run `AMPLIHACK_*` names, which auto-drive QA steps and the cargo hook clear before running tests, the `git_env_cleared` and `run_env_cleared` evidence fields, and the drift guard (#2033)
- [Session-Tree Recursion Control](reference/session-tree-recursion-control.md) - where tree state lives, how the depth ceiling is sealed, the `BLOCKED_TERMINAL` exit-79 contract, `session-tree gc` retention, and mixed-version fleets
- [Read Agent Verdicts with orch helper](howto/parse-agent-verdicts-with-orch-helper.md) - Migrate grep/awk/jq gates to `orch helper extract-json | extract-field | normalise-verdict` and structured `parse_json` conditions
- [Pass Large Recipe Context and Agent Text](howto/pass-large-recipe-context.md) - `--context-file`, `--context-from-file`, `--body-file` and `git commit -F` for values that would exceed the argument limit
- [Recipe Context Environment Export](reference/recipe-context-environment.md) - Export recipe context variables to bash steps (`$TASK_DESCRIPTION`, `$REPO_PATH`), uppercasing, reserved-name denylist, and precedence
- [Tutorial: Propagate Recipe Context to Bash Steps](tutorials/recipe-context-env-propagation.md) - Read context from the environment under `set -u`, including nested sub-recipes and skipped keys
- [Workflow Provider Abstraction](features/workflow-provider-abstraction.md) - Provider-neutral tracking, change-request publication, terminal state, and stale cleanup through typed helpers and adapters
- [Configure Provider-Neutral Workflows](howto/configure-provider-neutral-workflows.md) - Configure GitHub, Azure DevOps, local, and unsupported workflow provider paths
- [Provider-Neutral Workflow API](reference/workflow-provider-contract.md) - Rust domain models, helper JSON schemas, manual/blocked states, and validation contracts
- [Recipe Simulation Reference](reference/workflow-simulation.md) - Deterministic fake-provider, fake-tool, and fake-agent workflow simulation contract
- [Tutorial: Simulate Provider-Neutral Workflows](tutorials/provider-neutral-workflow-simulation.md) - Run and inspect a provider-neutral recipe simulation
- [Clean Up Stale Workflow Change Requests](howto/cleanup-stale-workflow-prs.md) - Dry-run and apply stale/superseded cleanup through the provider abstraction
- [CI Resource Discipline Reference](reference/ci-resource-discipline.md) - Concurrency, timeout, matrix, cache, and coverage boundaries for CI
- [CI Pipeline Reference](reference/ci-pipeline.md) - Pinned toolchain, cargo-nextest test job, disk freeing, caching, recipe runner pin ancestry, and required checks
- [CI Wall-Clock Parallelization Reference](reference/ci-wallclock-parallelization.md) - Parallel fan-out job graph (no `needs: check`) and tag-conditional release optimization keeping shipped artifacts fully optimized
- [Merge Flow Reference](reference/merge-flow.md) - Why a GitHub merge queue is unavailable on a user-owned repo, and the earlier serial up-to-date squash-merge flow (strict up-to-date merges were turned off on 9 Nov 2026; see [Branch protection on main](contributing/branch-protection.md))
- [Branch Protection Guard Reference](reference/branch-protection-guard.md) - In-repo check written for the earlier strict up-to-date policy; strict is now off on purpose, and retiring or inverting the guard is tracked in [#2203](https://github.com/rysweet/amplihack-rs/issues/2203)
- [Validate Recipe Subprocess and Hook Input Contracts](howto/validate-recipe-subprocess-hook-contract.md) - Validate recipe child env handling and hook JSON compatibility
- [Workflow Execution Guardrails](features/workflow-execution-guardrails.md) - Canonical execution roots, exact GitHub identity checks, and observer-only stall detection
- [How to Configure Workflow Execution Guardrails](howto/configure-workflow-execution-guardrails.md) - Supply `expected_gh_account`, inspect `execution_root`, and troubleshoot failures
- [Tutorial: Workflow Execution Guardrails](tutorials/workflow-execution-guardrails.md) - End-to-end walkthrough of the guarded workflow contract
- [Workflow Execution Guardrails Reference](reference/workflow-execution-guardrails.md) - Input fields, output schema, signals, and failure semantics
- [Workflow Runtime Isolation](features/workflow-runtime-isolation.md) - Runtime-root isolation and narrow cleanup for generated workflow artifacts
- [How to Configure Workflow Runtime Isolation](howto/configure-workflow-runtime-isolation.md) - Set `AMPLIHACK_RUNTIME_ROOT`, inspect runtime files, and troubleshoot guard failures
- [Tutorial: Workflow Runtime Isolation](tutorials/workflow-runtime-isolation.md) - Practice the runtime isolation and strict Artifact Guard contract
- [Workflow Runtime Artifacts Reference](reference/workflow-runtime-artifacts.md) - Environment variables, shell helper API, lifecycle hooks, the single excluded-runtime-paths list (including `/index.scip`) and the dirty-worktree message, and regression contract
- [Workflow Commit Identity Reference](reference/workflow-commit-identity.md) - Explicit author/committer identity contract for workflow-created commits
- [Workflow Identity Preflight Reference](reference/identity-preflight.md) - One-call check, before any step does real work, that the acting `gh` account can write to the target repository (issue #1290)
- [How to Configure Workflow Commit Identity](howto/configure-workflow-commit-identity.md) - Setup for `AMPLIHACK_GIT_*`, repo-local Git identity, and provider-safe fallbacks
- [Tutorial: Verify Workflow Commit Identity](tutorials/workflow-commit-identity.md) - Disposable-repository walkthrough for explicit, repo-local, GitHub, and Azure DevOps commit attribution
- [Default Workflow Step 13 Validation Reference](reference/default-workflow-step-13-validation.md) - Toolchain-aware outside-in local validation contract for Step 13
- [Workflow Publish Lockfile Sync Reference](reference/workflow-publish-lockfile-sync.md) - Offline `Cargo.lock` sync after the version bump so `--locked` pre-commit gates pass (issue #915)
- [Workflow Publish package.json Version Sync Reference](reference/workflow-publish-package-json-sync.md) - Offline sync of root `package.json` version to `[workspace.package].version` so the version-contract test and CI Test job pass (issue #925)
- [Best-Effort PR Labeling Reference](reference/workflow-pr-labels.md) - `WORKFLOW_PR_LABELS` contract and the `apply_pr_labels_best_effort` helper that stamps labels onto the published PR via a single `gh pr edit --add-label` call
- [Workflow Terminal-State Reference](reference/workflow-terminal-state.md) - Target contract for development completion evidence, no-op states, failure semantics, shell helper API, and the branch PR lookup for agent-opened PRs
- [Default Workflow Agentic Finalization](reference/default-workflow-agentic-finalization.md) - Structured finalizer schema, terminal-state vocabulary, configuration, and examples for robust workflow closure
- [How to Diagnose Workflow Terminal-State Failures](howto/diagnose-workflow-terminal-state.md) - Investigate missing evidence after planning, analysis, design, or worktree-only runs
- [Tutorial: Workflow Terminal-State Closure](tutorials/workflow-terminal-state-closure.md) - Walk through completion evidence, planning-only failure, and rerun semantics
- [Workflow-Owned PR Recovery Readiness](features/pr-recovery-readiness.md) - Recover an existing PR through `default-workflow` with branch reuse, hook readiness, additive-copy readiness, and workflow-owned finalization
- [Existing Branch Finalization Runbook](features/post-v0977-finalization.md) - Finish an already-implemented branch through preservation, validation, PR publication, CI gating, and policy-ready merge
- [How to Recover an Existing PR with `default-workflow`](howto/recover-existing-pr-with-default-workflow.md) - Supply `pr_number`, `existing_branch`, and issue requirements without manually merging
- [Tutorial: Recover PR 579 Readiness](tutorials/pr-recovery-readiness.md) - Walk through hook and additive-copy readiness evidence for an interrupted PR recovery
- [PR Recovery Readiness Reference](reference/pr-recovery-readiness.md) - Context fields, readiness evidence schema, publish contract, and finalization states
- [PR-Ownership Lease Concepts](concepts/pr-ownership-lease.md) - Why a TTL-based cooperative lease prevents two sessions from concurrently driving one PR to merge
- [How to Coordinate Concurrent PR Sessions with the Ownership Lease](howto/coordinate-concurrent-pr-sessions.md) - Acquire before force-push/rebase/merge, stand down when contended, auto-expire on crash, release on merge/close/session end
- [PR-Ownership Lease Reference](reference/pr-ownership-lease.md) - `PrLease`, `LeaseStore`, `Clock`, `LeaseError`, on-disk format, configuration, and the behavior contract locked by `pr_lease_behavior.rs`
- [Step 03 Host-Aware Tracking Idempotency](reference/recipe-step-03-idempotency.md) - GitHub issue, Azure Boards work-item, and local tracking reuse/create behavior
- [Tracking Issue Selection Reference](reference/workflow-tracking-issue-selection.md) - How step 03 honours `issue_number` on GitHub, reuses only open issues referenced in the task text (#1595), defaults to local tracking unless `create_issue=true`, reuses exact-title matches, and bounds rate-limit retries with jittered backoff (#1881)
- [Workflow Delivery Inputs Reference](reference/workflow-delivery-inputs.md) - `base_branch` (the pull request's base everywhere it is used) and the opt-in `strict_delivery` contract for a caller that has already assigned the issue and the branch
- [Workflow Issue Extraction Reference](reference/workflow-issue-extraction.md) - Three-tier issue-number resolution (direct URL → PR closing-refs → `#N` verify) in step 03b
- [Multi-Provider Workflow Reference](reference/multi-provider-workflow.md) - Provider-neutral helper routing for GitHub, Azure DevOps, local, and unsupported repositories
- [How to Use the Workflow with Azure DevOps](howto/use-workflow-with-azure-devops.md) - Run default-workflow against an AzDO repository
- [Provider-Neutral Workflow Architecture](concepts/multi-provider-workflow-architecture.md) - Domain models, CLI-owned adapters, typed helpers, and agentic validation contracts
- [Run a Quality Audit](howto/run-quality-audit.md) - Invoke quality-audit-cycle recipe, target subdirectories, filter categories
- [CLI Reference](reference/cli.md) - Top-level `amplihack` command, `--version` flag, global environment variables
- [Recipe CLI Reference](reference/recipe-cli-reference.md) - Complete command-line documentation
- [Quality Audit Cycle Recipe](reference/quality-audit-cycle-recipe.md) - Context variables, step reference, bash step safety patterns
- [Token Sanitizer](reference/token-sanitizer.md) - Pattern ordering, audit labels, and custom patterns for secret redaction
- [RecipeResult](reference/recipe-result.md) - `RecipeResult` and `StepResult` dataclasses, `str()` format, JSON serialisation
- [AppendHandler](reference/append-handler.md) - `AppendResult` class, timestamp filename format, atomic file writes
- [Rust Runner Execution Reference](reference/rust-runner-execution.md) - Wrapper contract, stderr/stdout streams, JSONL events, environment variables, and security model
- [Rust Runner Execution Architecture](concepts/rust-runner-execution-architecture.md) - CLI/runner responsibility split, stream ownership, progress events, and additive JSON preservation
- [Recipe Execution in Named Checkouts](reference/recipe-checkout-isolation.md) - Execution locations, PR-worktree review, agentic assessment, and retained work
- [Run a Recipe in a Selected Worktree](tutorials/recipe-checkout-isolation.md) - Observe staged, unstaged, and untracked content and writes in a real linked worktree
- [Recipe Runner Logging Reference](reference/recipe-runner-logging.md) - stderr progress, heartbeats, bounded snippets, JSONL events, and additive result fields
- [Recipe Run Correlation Reference](reference/recipe-run-correlation.md) - Stable run IDs, `AMPLIHACK_RECIPE_RUN_ID`, pointer event schema, and final result fields
- [Observe Recipe Progress Tutorial](tutorials/recipe-progress-transparency.md) - Watch live workflow progress, capture JSON, and debug failed steps
- [Trace Recipe Run Correlation Tutorial](tutorials/recipe-run-correlation.md) - Follow one run across stderr pointers, final JSON, child PID, and JSONL logs
- [Scoped Workflow Closure](concepts/scoped-workflow-closure.md) - Explicit persisted PR and process ownership model for default-workflow closure
- [How to Configure Scoped Workflow Closure](howto/configure-scoped-workflow-closure.md) - Pass repository, branch, base, PR, tracking item, run, and start-time scope through workflow closure
- [Tutorial: Scoped Workflow Closure](tutorials/scoped-workflow-closure.md) - Walk through scoped PR validation and stale process rejection
- [Scoped Workflow Closure Reference](reference/scoped-workflow-closure.md) - Helper arguments, JSON schemas, state fields, Rust validation API, and failure semantics

**Quick Start**:

```bash
# List available recipes
amplihack recipe list

# Execute a workflow recipe
amplihack recipe run default-workflow \
  -c task_description="Add user authentication" \
  -c repo_path=.

# Validate recipe YAML
amplihack recipe validate my-workflow.yaml

# Show recipe details
amplihack recipe show default-workflow
```

### Advanced Workflows

- [N-Version Programming](claude/workflow/N_VERSION_WORKFLOW.md) - Multiple solutions for critical code
- [Multi-Agent Debate](claude/workflow/DEBATE_WORKFLOW.md) - Structured decision-making
- [Cascade Workflow](claude/workflow/CASCADE_WORKFLOW.md) - Graceful degradation patterns

### GitHub Actions Workflows

- [Configure Issue Classifier](howto/configure-issue-classifier-workflow.md) - Permissions, timeout, label extension, lock file recompilation, and troubleshooting
- [Investigate Automated Action Failures](howto/investigate-automated-action-failures.md) - Evidence-first workflow for failing scheduled or automated GitHub Actions runs, root-cause classification, fixes, regression coverage, and PR closure
- [Automated Action Failure Investigation Reference](reference/automated-action-failure-investigation.md) - Inputs, configuration, evidence schema, classification values, PR contract, and closure semantics
- [Tutorial: Automated Action Failure Investigation](tutorials/automated-action-failure-investigation.md) - End-to-end example from user report to merge-ready PR

---

## 🤖 Agents & Tools

Specialized AI agents and tools for every development task.

### Core Agents

<!-- - [Agents Overview](claude/agents/README.md) - Complete agent catalog (see individual agent docs below) -->

- [Architect](claude/agents/amplihack/core/architect.md) - System design and specifications
- [Builder](claude/agents/amplihack/core/builder.md) - Code implementation from specs
- [Reviewer](claude/agents/amplihack/core/reviewer.md) - Quality assurance and compliance
- [Tester](claude/agents/amplihack/core/tester.md) - Test generation and validation

### Specialized Agents

- [API Designer](claude/agents/amplihack/core/api-designer.md) - Contract definitions
- [Security Agent](claude/agents/amplihack/specialized/security.md) - Vulnerability assessment
- [Database Agent](claude/agents/amplihack/specialized/database.md) - Schema and query optimization
- [Integration Agent](claude/agents/amplihack/specialized/integration.md) - External service connections
- [Cleanup Agent](claude/agents/amplihack/specialized/cleanup.md) - Code simplification

### Goal-Seeking Agents

**Autonomous agents that learn, remember, teach, and apply knowledge across four SDK backends.**

**📚 Tutorials (Learning-Oriented)**

- **[Goal-Seeking Agent Tutorial](tutorials/GOAL_SEEKING_AGENT_TUTORIAL.md)** - Interactive 10-lesson tutorial covering agent generation, SDK selection, multi-agent architecture, evaluations (L1-L12), and self-improvement loops

**📖 How-To Guides (Problem-Oriented)**

- [Goal Agent Generator Guide](GOAL_AGENT_GENERATOR_GUIDE.md) - Create custom goal-seeking agents with `amplihack new`
- [SDK Adapters Guide](SDK_ADAPTERS_GUIDE.md) - Choose and configure Copilot, Claude, Microsoft, or Mini SDK backends

**📋 Reference (Information-Oriented)**

- **[Quick Reference Card](reference/goal-seeking-agents-quick-reference.md)** - Fast lookup: commands, SDK selection, eval levels, common patterns
- [Eval System Architecture](EVAL_SYSTEM_ARCHITECTURE.md) - Progressive test suite (L1-L12), grading pipeline, domain agents, long-horizon memory eval, self-improvement runner
- [Goal Agent Generator Design](agent-bundle-generator-design.md) - Architecture and design patterns
- [Goal Agent Requirements](agent-bundle-generator-requirements.md) - Technical specifications
- [Bundle Generator Module Reference](reference/bundle-generator-module.md) - `bundle_generator` module layout, public API, and maintenance guide
- [Implementation Summary](goal_agent_generator/IMPLEMENTATION_SUMMARY.md) - Current implementation status

**💡 Explanation (Understanding-Oriented)**

- **[Comprehensive Guide](GOAL_SEEKING_AGENTS.md)** - Complete system overview: capabilities, architecture, memory systems, evaluation framework, and self-improvement
- [Goal Agent Generator Presentation](GOAL_AGENT_GENERATOR_PRESENTATION.md) - High-level concept introduction

**Key Features**:

- **SDK-Agnostic**: Write once, run on Copilot, Claude, Microsoft Agent Framework, or lightweight mini-framework
- **7 Learning Tools**: learn, search, explain, verify, find gaps, store, summary
- **Progressive Eval (L1-L12)**: From simple recall to far transfer across domains
- **3-Run Median Eval**: `--runs 3` for stable benchmarks (reduces LLM stochasticity)
- **Multi-Vote Grading**: `--grader-votes 3` for noise reduction on ambiguous answers
- **Teaching Evaluation**: Multi-turn teacher-student knowledge transfer (Chi 1994, Vygotsky ZPD)
- **Self-Improvement Loop**: EVAL -> ANALYZE -> RESEARCH -> IMPROVE -> RE-EVAL -> DECIDE with automated error analysis
- **5 Domain Agents**: Code Review, Meeting Synthesizer, Data Analysis, Document Creator, Project Planning
- **Long-Horizon Memory Eval**: 1000-turn dialogue stress test
- **Multi-SDK Comparison**: 4-way eval comparison across Copilot, Claude, Microsoft Agent Framework, and mini SDK
- **Current Score**: 97.5% overall median (L1-L7, 3-run median, mini SDK)

### Memory-Enabled Agents ⭐ NEW

**Learning agents that improve through experience and persist knowledge across sessions.**

- [Feature Overview](features/memory-enabled-agents.md) - What are memory-enabled agents and when to use them
- [Getting Started Tutorial](tutorials/memory-enabled-agents-getting-started.md) - Create and run your first learning agent (30 minutes)
- [API Reference](reference/memory-enabled-agents-api.md) - Complete technical documentation for amplihack-memory-lib
- [Architecture Deep-Dive](concepts/memory-enabled-agents-architecture.md) - System design and technical details
- [How-To: Integrate Memory](howto/integrate-memory-into-agents.md) - Add memory to existing agents
- [How-To: Design Learning Metrics](howto/design-custom-learning-metrics.md) - Track domain-specific improvements
- [How-To: Validate Learning](howto/validate-agent-learning.md) - Test learning behavior with gadugi-agentic-test

**Key Features**:

- **Native memory API**: use the bundled memory commands and libraries from the installed `amplihack` CLI
- **Persistent Memory**: SQLite-based storage (no external database required)
- **Pattern Recognition**: Automatically recognize recurring situations after 3 occurrences
- **Learning Metrics**: Track runtime improvement, pattern recognition rate, confidence growth
- **Four Experience Types**: SUCCESS, FAILURE, PATTERN, INSIGHT
- **Validated Learning**: Test-driven validation ensures agents actually learn

**Demonstration Agents**:

1. **Documentation Analyzer** - Learns documentation quality patterns (MS Learn integration)
2. **Code Pattern Recognizer** - Identifies reusable code patterns and abstractions
3. **Bug Predictor** - Predicts likely bug locations based on learned characteristics
4. **Performance Optimizer** - Learns performance anti-patterns and optimization techniques

### Meta-Agentic Task Delegation ⭐ NEW

**Run AI agents in isolated subprocess environments with automatic validation and evidence collection.**

- [Meta-Delegation Overview](meta-delegation/README.md) - What is meta-delegation and when to use it
- [Tutorial](meta-delegation/tutorial.md) - Learn meta-delegation step-by-step (30 minutes)
- [How-To Guide](meta-delegation/howto.md) - Common tasks and recipes
- [API Reference](meta-delegation/reference.md) - Complete technical documentation
- [Concepts](meta-delegation/concepts.md) - Architecture and design principles
- [Troubleshooting](meta-delegation/troubleshooting.md) - Fix common issues

**Key Feature**: Delegate complex tasks to specialized personas (guide, QA engineer, architect, junior developer) running in isolated environments. The system monitors execution, collects evidence, validates success criteria, and provides detailed reports.

### Workflow Agents

- [Ambiguity Handler](claude/agents/amplihack/specialized/ambiguity.md) - Clarify unclear requirements
- [Optimizer](claude/agents/amplihack/core/optimizer.md) - Performance improvements
- [Pattern Recognition](claude/agents/amplihack/specialized/patterns.md) - Identify reusable solutions

### Claude Code Skills

Modular, on-demand capabilities that extend amplihack:

- [Skills Catalog](skills/SKILL_CATALOG.md) - Complete skills catalog
<!-- - [Documentation Writing](claude/skills/documentation-writing/SKILL.md) - Eight Rules compliance (Coming soon) -->
- [Mermaid Diagrams](claude/skills/mermaid-diagram-generator/SKILL.md) - Visual documentation
- [Test Gap Analyzer](claude/skills/test-gap-analyzer/SKILL.md) - Find untested code

### Scenario Tools

Production-ready executable tools following the Progressive Maturity Model:

- [Scenario Tools Overview](claude/scenarios/README.md) - Progressive maturity model
- [Create Your Own Tools](CREATE_YOUR_OWN_TOOLS.md) - Build custom tools
- [Agent Bundle Generator](agent-bundle-generator-guide.md) - Package agents for distribution
- [GitHub Distribution](features/github-distribution.md) - Publish bundles to GitHub via `gh` CLI

#### Available Tools

- **[Platform Bridge](platform-bridge/README.md)** - Multi-platform support for GitHub and Azure DevOps
  - Automatic platform detection from git remotes
  - Unified API for both GitHub and Azure DevOps
  - Zero configuration required
  - Used by DEFAULT_WORKFLOW for cross-platform compatibility

---

## ⚡️ Commands & Operations

Execute complex tasks with simple slash commands.

### Command Reference

- [Command Selection Guide](commands/COMMAND_SELECTION_GUIDE.md) - Choose the right command for your task
- [Amplifier Command](reference/amplifier-command.md) - Launch Amplifier with the amplihack bundle and argv-only prompt delivery
- [resolve-bundle-asset Command](reference/resolve-bundle-asset-command.md) - Resolve native bundle assets and legacy parity aliases

### Operations

- [Operations Index](operations/README.md) - Release canaries, cleanup, workflow resilience, downstream validation, and roadmap docs
- [v0.10.6 Canary Evidence](operations/v0.10.6-canary-evidence.md) - Sanitized install/update/default-workflow evidence contract and current availability limitations
- [Hygiene Cleanup](operations/hygiene-cleanup.md) - Conservative opt-in cleanup for stale worktrees, detached Cargo targets, and session artifacts
- [Clean Up After Recipe Runs](howto/clean-up-after-recipe-runs.md) - Run folders, the work root, `amplihack cleanup`, unsaved work that cleanup keeps, and log archive and restore
- [Workflow Publish and Finalize Resilience](operations/workflow-resilience.md) - Idempotent no-diff, existing-PR, already-merged, and closed-after-merge terminal states
- [Prompt Delivery Downstream Validation](operations/prompt-delivery-downstream-validation.md) - Simard/RabbitHole-style prompt delivery validation scenarios
- [Operational Roadmap](operations/operational-roadmap.md) - Curated backlog for fleet rollout, Azure DevOps E2E, release contracts, and observability

### Core Commands

- `/ultrathink` - Main orchestration command (reads workflow, orchestrates agents)
- `/analyze` - Comprehensive code review for philosophy compliance
- `/improve` - Capture learnings and self-improvement
- `/fix` - Intelligent fix workflow for common error patterns

### Document-Driven Development Commands

- `/ddd:0-help` - Get help and understand DDD
- `/ddd:prime` - Prime context with DDD overview
- `/ddd:1-plan` - Phase 0: Planning & Alignment
- `/ddd:2-docs` - Phase 1: Documentation Retcon
- `/ddd:3-code-plan` - Phase 3: Implementation Planning
- `/ddd:4-code` - Phase 4: Code Implementation
- `/ddd:5-finish` - Phase 5: Testing & Phase 6: Cleanup
- `/ddd:status` - Check current phase and progress

### Advanced Commands

- `/amplihack:customize` - Manage user preferences and settings

### Auto Mode

- [Auto Mode Guide](AUTO_MODE.md) - Autonomous multi-turn execution
- [Auto Mode Safety](AUTOMODE_SAFETY.md) - Safety guardrails and best practices
- [Auto Mode on the Generic Turn Loop](auto-mode-turn-loop.md) - `AutoModeChannel` / `AutoModeRunner` architecture (issue #910 PR-4)

---

## 🧠 Memory & Knowledge

Persistent memory systems and knowledge management.

### 5-Type Memory System ⭐ NEW

Psychological memory model with episodic, semantic, procedural, prospective, and working memory:

- [5-Type Memory Guide](memory/5-TYPE-MEMORY-GUIDE.md) - Complete user guide
- [Developer Reference](memory/5-TYPE-MEMORY-DEVELOPER.md) - Architecture and API
- [Quick Reference](memory/5-TYPE-MEMORY-QUICKREF.md) - One-page cheat sheet
- [Kùzu Memory Schema](memory/KUZU_MEMORY_SCHEMA.md) - Graph database design for 5 memory types
- [Kùzu Code Schema](memory/KUZU_CODE_SCHEMA.md) - Code graph schema for memory-code linking
- [Terminal Visualization](memory/MEMORY_TREE_VISUALIZATION.md) - View graph in terminal
- [Memory System Overview](memory/README.md) - Complete memory documentation

### Memory Systems

- [Agent Memory Integration](AGENT_MEMORY_INTEGRATION.md) - How agents share and persist knowledge
- [Agent Memory Quickstart](AGENT_MEMORY_QUICKSTART.md) - Get started with memory
- [Agent Type Memory Sharing](agent_type_memory_sharing_patterns.md) - Patterns for memory collaboration

### Kuzu Memory System

Embedded graph-based memory using Kuzu (NO Neo4j required):

- [Documentation Graph](doc_graph_quick_reference.md) - Navigate documentation connections
- [Code Context Injection](memory/CODE_CONTEXT_INJECTION.md) - Link code to memories

### Code Graph

Query your codebase structure via the Kuzu graph database:

- **[How to Use Blarify Code Graph](howto/blarify-code-graph.md)** - Enable, query, and configure

```bash
amplihack query-code stats
amplihack query-code search <name>
amplihack query-code functions --file <path>
```

**Current References**:

- [Documentation Knowledge Graph](documentation_knowledge_graph.md) - Documentation graph architecture and workflows
- [Blarify Code Graph Integration](blarify_integration.md) - Kuzu-backed code graph indexing and retrieval

### Memory Testing

- [Memory System Guide](memory/README.md) - Overview of the current Kuzu-backed memory stack
- [Testing Strategy](memory/TESTING_STRATEGY.md) - Validation approach for memory behavior
- [Effectiveness Test Design](memory/EFFECTIVENESS_TEST_DESIGN.md) - How we measure success

### External Knowledge

- [External Knowledge Integration](external_knowledge_integration.md) - Import external data sources

### Distributed Hive Mind ⭐ NEW

Multi-agent distributed memory system enabling agents to share knowledge across a gossip-based graph network.

- [Overview](distributed_hive_mind.md) - Architecture overview and design goals
- [Architecture](hive_mind/ARCHITECTURE.md) - Technical architecture: DHT shards, CRDT gossip, event bus
- [Design](hive_mind/DESIGN.md) - Design decisions, data model, and trade-offs
- [Getting Started](hive_mind/GETTING_STARTED.md) - Deploy a local hive mind in minutes
- [Tutorial](hive_mind/TUTORIAL.md) - Step-by-step guide to building distributed agents
- [Evaluation](hive_mind/EVAL.md) - Benchmarks, eval scenarios, and performance results
- [Presentation](hive_mind_presentation.md) - High-level slides and demo walkthrough
- [Prompt-to-Hive Tutorial](tutorial_prompt_to_distributed_hive.md) - End-to-end walkthrough from prompt to deployed hive
- [Hive Mind Getting Started](tutorials/hive-mind-getting-started.md) - Diataxis tutorial for the Rust hive runtime
- [Hive Mind Tutorial](tutorials/hive-mind-tutorial.md) - Build and operate hive-mind workflows step by step
- [Hive Mind Design](concepts/hive-mind-design.md) - Design concepts for the Rust hive implementation
- [Hive Mind Evaluation](concepts/hive-mind-eval.md) - Evaluation model and criteria for hive-mind behavior

**Key Features**:

- **DHT-based sharding**: Consistent-hash ring distributes facts across agent shards
- **CRDT gossip**: Bloom-filter gossip protocol for eventual consistency without conflicts
- **Azure Service Bus transport**: Cross-process event bus for production deployments
- **NetworkGraphStore**: Pluggable transport layer wrapping any local GraphStore
- **Kuzu-backed shards**: Each shard uses Kuzu embedded graph for POSIX-safe persistent storage

---

### Blarify Code Indexing

Complete code indexing and analysis with multi-language support:

- **[How to Use Blarify Code Graph](howto/blarify-code-graph.md)** - Enable, query, and configure code graph indexing
- [Blarify Integration](blarify_integration.md) - Technical integration details
- [Blarify Quickstart](blarify_quickstart.md) - Get started in 5 minutes

---

## 🔧 Features & Integrations

Specific features and third-party integrations.

### Native Binary Trace Logging ⭐ NEW

Optional request/response logging using Anthropic's native Claude binary:

- **[Native Binary Trace Logging Overview](NATIVE_BINARY_TRACE_LOGGING.md)** - Complete feature documentation hub
- [Trace Logging Feature Guide](features/trace-logging.md) - What it is and when to use it
- [How-To: Trace Logging](howto/trace-logging.md) - Practical recipes
- [API Reference: Trace Logging](reference/trace-logging-api.md) - Technical details
- [Troubleshooting: Trace Logging](troubleshooting/trace-logging.md) - Fix common issues

**Key Features**: Zero overhead when disabled (<0.1ms), automatic security sanitization, session-scoped JSONL logs, no NPM dependencies.

### Power Steering

Intelligent guidance system that prevents common mistakes:

- [Power Steering Overview](features/power-steering/README.md) - What is Power Steering
- [Configuration Guide](features/power-steering/configuration.md) - Complete configuration reference
- [Customization Guide](features/power-steering/customization-guide.md) - Customize considerations
- [Troubleshooting](features/power-steering/troubleshooting.md) - Fix common issues
- [Migration Guide v0.9.1](features/power-steering/migration-v0.9.1.md) - Upgrade guide
- [Changelog v0.9.1](features/power-steering/changelog-v0.9.1.md) - Infinite loop fix release notes

**Compaction Handling** ⭐ NEW

Robust handling of conversation compaction in long sessions:

- [Compaction Overview](power_steering_compaction_overview.md) - What is compaction and how power-steering handles it
- [Compaction API Reference](power_steering_compaction_api.md) - Developer documentation for CompactionValidator and CompactionContext
- [How to Customize Power Steering](../amplifier-bundle/tools/amplihack/HOW_TO_CUSTOMIZE_POWER_STEERING.md#compaction-handling) - Configuration and troubleshooting

### Launching Agent Binaries

How `amplihack claude` launches an agent binary:

- [Launch Target Resolution](LAUNCH_TARGET_RESOLUTION.md) - One resolver decides which binary launches, whether it is healthy, and whether to install
- [System Prompt Append](SYSTEM_PROMPT_APPEND.md) - Deliver amplihack's routing contract on a channel the base system prompt cannot outrank

### Other Features

- [Smart Memory Management](features/smart-memory-management.md) - Automatic Node.js memory optimization for Claude Code
- [Claude.md Preservation](features/claude-md-preservation.md) - Preserve custom instructions
  <!-- Neo4j removed - now using Kuzu embedded database (no session cleanup needed) -->
  <!-- - Shutdown Detection - Graceful exit handling (see stop-hook-exit-hang in Troubleshooting) -->

### Third-Party Integrations

- [MCP Evaluation](mcp_evaluation/README.md) - Model Context Protocol evaluation
- [Signal Onboarding](SIGNAL_ONBOARDING.md) / [Signal Channel](signal-channel.md) / [Signal Release Builds](SIGNAL_RELEASE_BUILD.md) - Per-session Signal notifications with advisory reply-to-agent, configured via `amplihack signal setup`
- [Signal Chat](SIGNAL_CHAT.md) - Drive a whole agent session from a topic-scoped Signal group chat via `amplihack signal chat "<topic>"` (the `/signal` skill)

---

## ⚙️ Configuration & Deployment

Advanced configuration, deployment patterns, and environment management.

### Configuration

- [Profile Management](PROFILE_MANAGEMENT.md) - Multiple environment configurations
- [Hook Configuration](HOOK_CONFIGURATION_GUIDE.md) - Customize framework behavior
- [amplihack Hooks Block](reference/hook-block.md) - The single hooks definition, every writer that keeps it in `settings.json`, the launch `--settings` file and the `doctor` drift report
- [One Source for the Hooks Block](concepts/hook-block-single-source.md) - Why install, launch, profiles and the rotator share one merge, and why launches also pass `--settings`
- [Hook Payload Compatibility](HOOK_PAYLOAD_COMPATIBILITY.md) - Claude Code, Amplifier, and Copilot CLI tool-input payload shapes and normalization
- [Global Hooks at Session Start & Doctor Hook Detection](HOOK_MIGRATION_AND_DOCTOR.md) - Why session start keeps global hooks alongside project-local ones, and how `amplihack doctor` checks installed hooks
- [Shell Command Hook](SHELL_COMMAND_HOOK.md) - Custom shell integrations

### Deployment

- [First-Time Install](howto/first-install.md) - Install from source, npm bootstrap, or release binaries
- [Install Manifest](reference/install-manifest.md) - Understand installed files and uninstall state
- [Azure Integration](AZURE_INTEGRATION.md) - Deploy to Azure cloud

### Build System

- [Install Manifest](reference/install-manifest.md) - Installed-file manifest and uninstall state

### Remote Sessions

- [Remote Sessions Overview](remote-sessions/index.md) - Execute on remote machines
- [Remote Sessions User Guide](remote-sessions/index.md) - Set up and operate remote sessions
- [Remote Sessions Tutorial](remote-sessions/TUTORIAL.md) - Walk through an end-to-end remote workflow

---

## 🧪 Testing & Quality

Testing strategies, quality assurance, and validation patterns.

### Testing

- [Benchmarking](BENCHMARKING.md) - Performance measurement and comparison
- [Test Gap Analyzer](claude/skills/test-gap-analyzer/SKILL.md) - Find untested code
- [CS Validator](cs-validator/README.md) - Code style validation
- [Testing Plan](testing/TEST_PLAN.md) - Testing strategy and execution checklist
- [Skill Frontmatter Type Guard](testing/SKILL_FRONTMATTER_TYPE_GUARD.md) - Regression test catching Copilot CLI frontmatter string-scalar TYPE bugs
- [Load-Independent Deadline Tests for the Direct Usage Read](bugfixes/bugfix-1962-usage-direct-deadline-tests.md) - How the `tests_usage_direct` deadline tests derive their delays from `REFRESH_BUDGET` and `MAX_STEP` so that a loaded host cannot change their outcome
- [Multitask Launcher Tests and the Profile Root Variable](bugfixes/bugfix-2014-multitask-launcher-env-race.md) - How the multitask launcher tests pass `AMPLIHACK_CLAUDE_PROFILE_ROOT` as an argument so that another test's non-UTF-8 value cannot fail them, and the regression test that races them against a mutator thread
- [Merge-Base Diffs and Issue-Derived PR Titles in the Publish Step](bugfixes/bugfix-1968-publish-pr-merge-base-title.md) - How `workflow_publish_pr.sh` lists and counts changed files against the merge base and titles the PR from the issue, with the `Update <scope>` template as the last resort
- [Draft PR Metadata Recovery and Diagnostics](bugfixes/bugfix-2306-publish-metadata-recovery-diagnostics.md) - GitHub title and body recovery, source-backed macOS temp-directory diagnosis, and verified runner-error propagation
- [Honest PR Titles and Honoured No-Merge Directives](bugfixes/bugfix-929-pr-title-and-no-merge.md) - Lockfile-free scope selection for the template title and detection of no-merge directives in the task
- [Keep the Pre-commit Hooks Portable to macOS](howto/keep-pre-commit-hooks-portable-to-macos.md) - POSIX sed, bash 3.2, Linux-only clippy allows, and libc type aliases

### Code Review

- [Code Review Guide](CODE_REVIEW.md) - Review process and standards
- [Memory Code Review](memory/CODE_REVIEW_PR_1077.md) - Example: Memory system review

---

## 🔒 Security

Security guidelines, context preservation, and best practices.

### Security Documentation

- [Security Recommendations](SECURITY_RECOMMENDATIONS.md) - Essential security practices
- [XPIA Configuration Reference](reference/xpia-configuration.md) - XPIA prompt-injection scanning is off by default; opt in with `XPIA_ENABLED=true`, and the CWD, commit-on-main and `--no-verify` guards that stay active either way
- [Dangerous Command Policy](reference/dangerous-command-policy.md) - The single list of dangerous commands amplihack ships, the Claude `permissions.deny` entries, Codex execpolicy rules file and Copilot CLI launch flags written from it, and the `policy.deny_commands` key that adds to it
- [Why Dangerous Commands Are Denied in the Harness](concepts/dangerous-command-policy.md) - Why the policy uses each harness's own allow/deny mechanism rather than a hook, and what a command-prefix matcher is not
- [Add Dangerous-Command Deny Rules](howto/add-dangerous-command-deny-rules.md) - Add your own entries with `policy.deny_commands`, apply them, and check what each harness received
- [Security Context Preservation](SECURITY_CONTEXT_PRESERVATION.md) - Maintain security through sessions
- [Security Guides](security/README.md) - Comprehensive security documentation
- [Turn-Failure Error Hygiene](turn-error-hygiene.md) - Bounded, debug-gated turn-failure errors that avoid embedding child output (issue #1092)

### Safe Operations

- [Auto Mode Safety](AUTOMODE_SAFETY.md) - Autonomous operation guardrails

---

## 🛠️ Troubleshooting & Discoveries

Fix common issues and learn from past solutions.

### Troubleshooting

- [Discoveries](https://rysweet.github.io/amplihack-rs/discoveries/) - Known issues and solutions (CHECK HERE FIRST!)
- [Troubleshooting Guides](troubleshooting/README.md) - Common problems and fixes
- [Memory Consent Issues](troubleshooting/memory-consent-issues.md) - Fix prompt, timeout, and detection problems
- [Memory-Enabled Agents Issues](troubleshooting/memory-enabled-agents.md) - Fix memory persistence, pattern recognition, and learning problems
- [Platform Bridge Troubleshooting](troubleshooting/platform-bridge.md) - Fix platform detection and CLI issues
- [Stop Hook Exit Hang](troubleshooting/stop-hook-exit-hang.md) - Fix 10-13s hang on exit (resolved v0.9.1)

### Documentation Guides

- [Documentation Guidelines](DOCUMENTATION_GUIDELINES.md) - Writing effective docs
- [Documentation Knowledge Graph](documentation_knowledge_graph.md) - Graph-based doc navigation and indexing
- [How to Generate GitHub Pages](howto/github-pages-generation.md) - Publish your docs

### How-To Guides

- [Exception Handling](howto/exception-handling.md) - Implement proper error handling in amplihack code
- [Configure Memory Consent](howto/configure-memory-consent.md) - Customize prompt behavior, timeouts, and CI/CD integration
- [Configure Power-Steering Merge Preferences](howto/power-steering-merge-preferences.md) - Set up merge approval workflow
- [Platform Bridge Quick Start](tutorials/platform-bridge-quickstart.md) - Learn the basics in 10 minutes
- [Platform Bridge Workflows](howto/platform-bridge-workflows.md) - Common workflows for GitHub and Azure DevOps
- [Crusty Old Engineer](howto/use-crusty-old-engineer.md) - Skeptical engineering advisor for architecture and tooling decisions

---

## 🔬 Research & Advanced Topics

Cutting-edge research, experimental features, and deep technical dives.

### Research Projects

- [Blarify Code Graph Integration](blarify_integration.md) - Code graph indexing with Kuzu-backed memory
- [Documentation Knowledge Graph](documentation_knowledge_graph.md) - Graph-based documentation retrieval
- [External Knowledge Integration](external_knowledge_integration.md) - Import external data sources into memory workflows

### Advanced Topics

- [Agent Type Memory Sharing Patterns](agent_type_memory_sharing_patterns.md) - Advanced memory patterns
- [Documentation Knowledge Graph](documentation_knowledge_graph.md) - Graph-based doc navigation
- [Workspace Pattern](WORKSPACE_PATTERN.md) - Advanced workspace organization

---

## 📚 Reference & Resources

Quick references, guides, and additional resources.

### Quick References

- [Exception Handling Reference](reference/exception-handling.md) - Complete exception hierarchy and patterns
- [Command Selection Guide](commands/COMMAND_SELECTION_GUIDE.md) - Choose the right command
- [Platform Bridge API Reference](reference/platform-bridge-api.md) - Complete API documentation
- [Power Steering File Locking](reference/power-steering-file-locking.md) - Prevents counter race conditions
- [UserPromptSubmit Hook API Reference](reference/user-prompt-submit-hook-api.md) - Framework injection API
- [Hook State Root Reference](reference/hook-state-root.md) - Where `amplihack-hooks` writes metrics, transcripts and session state, and why never into the working directory
- [Doc Graph Quick Reference](doc_graph_quick_reference.md) - Navigate documentation

### Developing amplihack

- [Developing amplihack](DEVELOPING_AMPLIHACK.md) - Contribute to the framework
- [Create Your Own Tools](CREATE_YOUR_OWN_TOOLS.md) - Build custom tools
- [Workflow to Skills Migration](WORKFLOW_TO_SKILLS_MIGRATION.md) - Migration guide

### Contributing

- [File Organization](contributing/file-organization.md) - Where different file types belong in the repository
- [Branch Protection on main](contributing/branch-protection.md) - The 7 required CI checks, why strict is off, and the rule for changing CI jobs
- [Discoveries](discoveries.md) - Patterns and insights discovered during development

### Investigations

- [#434 gherkin-expert disposition](investigations/434-gherkin-v2-experiment-disposition.md) - Investigation confirming the gherkin-expert skill already ships in amplihack

### GitHub & Community

- [GitHub Repository](https://github.com/rysweet/MicrosoftHackathon2025-AgenticCoding) - Source code
- [Issue Tracker](https://github.com/rysweet/MicrosoftHackathon2025-AgenticCoding/issues) - Report bugs or request features
- [GitHub Pages](https://rysweet.github.io/amplihack-rs/) - Online documentation

---

## Philosophy in Action

amplihack follows three core principles:

1. **Ruthless Simplicity**: Start with the simplest solution that works. Add complexity only when justified.

2. **Modular Design**: Build self-contained modules (bricks) with clear public contracts (studs) that others can connect to.

3. **Zero-BS Implementation**: No stubs, no placeholders, no dead code. Every function must work or not exist.

---

## Example Workflow

```bash
# Start with a feature request
/ultrathink "Add user authentication to the API"

# UltraThink will:
# 1. Read the default workflow
# 2. Orchestrate multiple agents (architect, security, api-designer, database, builder, tester)
# 3. Follow all workflow steps systematically
# 4. Ensure quality and philosophy compliance
# 5. Generate tests and documentation
```

---

## Use Cases

amplihack excels at:

- **Feature Development**: Orchestrate multiple agents to design, implement, test, and document new features
- **Code Review**: Comprehensive analysis for philosophy compliance and best practices
- **Refactoring**: Systematic cleanup and improvement of existing code
- **Investigation**: Deep understanding of complex codebases and architectures
- **Integration**: Connect external services with proper error handling and testing
- **Security**: Vulnerability assessment and secure implementation patterns

---

## Need Help?

- **Skill model selection**: [Configure and validate neutral skills](howto/skill-model-neutrality.md) and [model-neutrality reference](reference/skill-model-neutrality.md)
- **Model-neutrality documentation evidence**: [Review scope and validation](audits/skill-model-neutrality-documentation.md)
- **Start here**: [Prerequisites](PREREQUISITES.md) → [Interactive Installation](INTERACTIVE_INSTALLATION.md) → [Quick Start](../README.md)
- **Common issues**: Check [Discoveries](discoveries.md) first
- **Questions**: See [DDD FAQ](document_driven_development/reference/faq.md)
- **Report issues**: [GitHub Issues](https://github.com/rysweet/MicrosoftHackathon2025-AgenticCoding/issues)

---

**Ready to get started?** Head to [Prerequisites](PREREQUISITES.md) to set up amplihack in your development environment.
