//! Single integration-test binary for the `amplihack` package.
//!
//! Every file in this directory that belongs to the `amplihack` package used to
//! be its own `[[test]]` target in `bins/amplihack/Cargo.toml` (three others,
//! `hook_dispatch_test.rs`, `hook_aliases_test.rs` and `lbug_ffi_test.rs`, belong
//! to `amplihack-hooks` and `amplihack-cli`), so Cargo compiled and linked ~74 separate
//! test executables (none of which sccache can cache: they are bin crate
//! types). They are now modules of this one crate root, wired as the
//! single `[[test]] name = "integration"` target. Each module keeps the
//! name its old target had, so a former
//! `cargo test -p amplihack --test <name>` is now
//! `cargo test -p amplihack --test integration <name>::`.
//!
//! To add a new integration test file: create `<name>.rs` here and add a
//! `#[path = "<name>.rs"] mod <name>;` line below. Do NOT add a new
//! `[[test]]` entry to the manifest.

#[path = "amplihack_path.rs"]
mod amplihack_path;
#[path = "../../crates/amplihack-cli/tests/support/exec_stub.rs"]
#[allow(dead_code)]
mod exec_stub;
#[path = "investigation_workflow_decomposition_test.rs"]
mod investigation_workflow_decomposition;
#[path = "../support/isolated_amplihack.rs"]
mod isolated_amplihack;
#[path = "isolated_amplihack_scan.rs"]
mod isolated_amplihack_scan;
#[path = "issue_3416_release_preflight_test.rs"]
mod issue_3416_release_preflight;
// Issue #2658: the real-runner tests build or reuse recipe-runner-rs at the
// pinned revision instead of using whatever the host has installed.
#[path = "../support/pinned_runner.rs"]
mod pinned_runner;
// The helper's unit tests run in this binary only.
#[path = "../support/pinned_runner_tests.rs"]
mod pinned_runner_tests;

// Issue #1973: condition waits with one ceiling, shared with cli_integration.
#[path = "../../crates/amplihack-cli/tests/support/wait.rs"]
mod wait;

#[path = "smart_orchestrator_decomposition_test.rs"]
mod smart_orchestrator_decomposition;

#[path = "issue_1025_pr_green_shortcircuit_test.rs"]
mod issue_1025_pr_green_shortcircuit;

#[path = "automated_action_failure_investigation_contract_test.rs"]
mod automated_action_failure_investigation_contract;

#[path = "cli_launch_test.rs"]
mod cli_launch;

#[path = "cargo_lock_cxx_consistency_test.rs"]
mod cargo_lock_cxx_consistency;

// WS1: CI cxx-build pin assertion structural tests
#[path = "ci_cxx_build_pin_test.rs"]
mod ci_cxx_build_pin;

// Issue #744: CI speed-up + robustness contract (toolchain pin, nextest +
// doctests, CARGO_PROFILE_TEST_DEBUG=0, SHA-pinned free-disk-space, cache
// save-if main-only). Structural — reads ci.yml / rust-toolchain.toml only.
#[path = "ci_speedup_optimization_test.rs"]
mod ci_speedup_optimization;

// Signal shipping contract: release/snapshot/required CI build jobs must compile
// the shipped hook binary with the Signal feature enabled.
#[path = "signal_release_feature_build_test.rs"]
mod signal_release_feature_build;

// Issue #744: integration-test binary-path robustness contract. Fragile tests
// must resolve the binary via env!(CARGO_BIN_EXE_*) instead of hand-rolled
// target/debug paths, and the orphan skip-update-check test must be wired.
#[path = "test_harness_binary_path_contract_test.rs"]
mod test_harness_binary_path_contract;

// Issue #744: previously an orphan file (never compiled/run in CI). Wiring it
// as a [[test]] target both runs its assertions and makes CARGO_BIN_EXE_amplihack
// resolve for it, so it can locate the binary robustly.
#[path = "skip_update_check_flag_test.rs"]
mod skip_update_check_flag;

// Issue #1971: pins the AMPLIHACK_SKIP_AUTO_INSTALL bypass and --skip-update-check
// by recording stub git/npm/curl, with no timing assertion.
#[path = "issue_1971_skip_guard_test.rs"]
mod issue_1971_skip_guard;

// WS3: Recipe runner E2E integration tests
// These tests verify the full recipe delegation chain:
// amplihack recipe list / validate / run --dry-run
// Tests recipe_run_dry_run_* FAIL until recipe-runner-rs is installed.
#[path = "recipe_e2e_test.rs"]
mod recipe_e2e;

// Issue #77 AC9: no-Python probe integration tests (TC-04 through TC-07).
// These tests verify that index-code, index-scip, and query-code subcommands
// work correctly in a Python-free environment.
// Tests tc04-tc07 FAIL until the probe script extension is implemented.
#[path = "no_python_probe_test.rs"]
mod no_python_probe;

// Default-workflow decomposition parity tests.
// Locks the v3 contract: composer calls 9 phase sub-recipes, every original
// step ID is preserved in order, no duplicates, every brick stays under 400
// LOC, and mandatory steps (0/14/17/18) remain present. Pure structural,
// no recipe-runner needed.
#[path = "default_workflow_decomposition_test.rs"]
mod default_workflow_decomposition;

// Issue #615: agentic work-verifier contract tests.
// Locks the behavioral contract for the step-08c pair that replaced the
// legacy six-escape-hatch bash hollow-success guard. Asserts (a) the agent
// step's type/wiring/prompt content (investigation surfaces, fast-path
// opt-outs, three verdicts, JSON-on-last-line), (b) the bash gate's
// type/wiring, (c) condition-clause preservation, and (d) executes the
// actual gate command against synthetic verdicts to lock the exit-code
// mapping (WORK_VERIFIED->0, INSUFFICIENT_EVIDENCE->0+WARN, HOLLOW_SUCCESS->1,
// empty/unparseable->0+WARN, ALLOW_NO_OP->0, sentinel->0).
#[path = "issue_615_work_verifier_test.rs"]
mod issue_615_work_verifier;

#[path = "issue_1538_context_transport.rs"]
mod issue_1538_context_transport;

#[path = "issue_1538_startup_provider.rs"]
mod issue_1538_startup_provider;

// Issue #1062: brittle-parsing findings from the default-workflow audit. Pins
// the migration of free-text agent-output scraping to the tested
// `amplihack orch helper extract-json | extract-field | normalise-verdict`
// path, plus the additive `session-tree register --json` mode and the
// structured no_merge/goal_status control signals.
#[path = "issue_1062_brittle_parsing_test.rs"]
mod issue_1062_brittle_parsing;

#[path = "workflow_prep_git_recovery_test.rs"]
mod workflow_prep_git_recovery;

#[path = "version_contract_test.rs"]
mod version_contract;

#[path = "workflow_publish_pr_metadata_test.rs"]
mod workflow_publish_pr_metadata;

#[path = "workflow_publish_resilience.rs"]
mod workflow_publish_resilience;

// Issue #2335: amplihack runtime files never make a worktree dirty.
#[path = "issue_2335_runtime_paths_publish.rs"]
mod issue_2335_runtime_paths_publish;

// Issue #1976: step-16 publishes a local tracking reference as no linked issue.
#[path = "issue_1976_publish_local_issue.rs"]
mod issue_1976_publish_local_issue;

#[path = "issue_978_step15_rebase_base_test.rs"]
mod issue_978_step15_rebase_base;

#[path = "workflow_publish_azdo_contract_test.rs"]
mod workflow_publish_azdo_contract;

#[path = "default_workflow_terminal_state.rs"]
mod default_workflow_terminal_state;

#[path = "workflow_publish_terminal_gate.rs"]
mod workflow_publish_terminal_gate;

#[path = "workflow_finalize_terminal_state.rs"]
mod workflow_finalize_terminal_state;

#[path = "workflow_finalize_resilience.rs"]
mod workflow_finalize_resilience;

#[path = "issue_808_finalization_cleanup.rs"]
mod issue_808_finalization_cleanup;

#[path = "hygiene_cleanup.rs"]
mod hygiene_cleanup;

// Issue #755: Artifact Guard CLI, workflow, and pre-commit contracts.
#[path = "artifact_guard_cli_tests.rs"]
mod artifact_guard_cli;

#[path = "artifact_guard_workflow_tests.rs"]
mod artifact_guard_workflow;

#[path = "pre_commit_artifact_guard_tests.rs"]
mod pre_commit_artifact_guard;

// Issue #1528: auto-drive phases 2-3 commit only inside the PR's linked
// worktree. PR-worktree resolver behaviour, loop step-02 and round step-04
// contracts.
#[path = "autodrive_pr_worktree_tests.rs"]
mod autodrive_pr_worktree;

#[path = "doctor_node_remediation_test.rs"]
mod doctor_node_remediation;

// PR #1530: brick-budget hook reads its limit with POSIX sed (macOS/BSD).
#[path = "brick_budget_hook_portability_test.rs"]
mod brick_budget_hook_portability;

// PR #1530: Linux-only auto-switch test helpers allow dead_code on macOS.
#[path = "linux_only_test_helpers_test.rs"]
mod linux_only_test_helpers;

// Consensus-workflow decomposition parity tests.
// Locks the v3 contract: composer calls 11 phase sub-recipes, all 60 step IDs
// preserved in order, brick budget enforced, and 7 mandatory consensus gates
// (requirements/design debates, N-version vote, refactor/PR/philosophy/final
// panels) remain present.
#[path = "consensus_workflow_decomposition_test.rs"]
mod consensus_workflow_decomposition;

// Issue #78 / v0.5.0: Fleet local dashboard probe tests (TC-09 through TC-12).
// These tests validate the local session management dashboard:
// TC-09: fleet --help exits 0
// TC-10: no crash on empty locks directory
// TC-11: FleetDashboardSummary JSON schema roundtrip
// TC-12: run_fleet_dashboard(None) completes inline without spawning threads
// Tests TC-10 and TC-12 FAIL until fleet_local implementation is complete.
#[path = "fleet_probe.rs"]
mod fleet_probe;

// Issue #77 pre-merge security hygiene tests (TC-SEC-01 through TC-SEC-24).
// These TDD tests define the security contract for the fleet module and drive
// the four PENDING pre-merge checklist items:
// TC-SEC-01:    Cargo.lock present for `cargo audit`
// TC-SEC-02–04: No `Command::new("sh")` / `sh -c` patterns
// TC-SEC-05–07: tempfile::persist() produces 0o600 files (umask-independent)
// TC-SEC-08–14: CLI session-ID and VM-name args validated against allowlist
// TC-SEC-15–19: shell_single_quote escaping contract
// TC-SEC-20:    No hardcoded high-entropy secrets in source
// TC-SEC-21–22: Error messages do not expose absolute filesystem paths
// TC-SEC-23:    No wildcard version specifiers in Cargo.toml
// TC-SEC-24:    kill(PID) built from numeric type, not user string
//
// Tests TC-SEC-07 and TC-SEC-08–14 FAIL until the corresponding implementation
// work (persist-site annotations, CLI-level input validation) is complete.
#[path = "security_hygiene_test.rs"]
mod security_hygiene;

#[path = "kuzu_path_notice_test.rs"]
mod kuzu_path_notice;

#[path = "cli_golden_tests.rs"]
mod cli_golden;

// Issue #342: Targeting existing PR branch via context (existing_branch / pr_number).
// Verifies step-04-setup-worktree (default-workflow.yaml) and step3-setup-worktree
// (consensus-workflow.yaml) skip branch creation when an existing branch is supplied,
// resolve pr_number via `gh`, validate inputs against shell/path injection, and
// preserve byte-identical legacy behaviour when both vars are empty.
// Issue #453: skip_pre_agent_validation context variable TDD tests.
// Verifies the context variable is declared in smart-orchestrator.yaml and
// default-workflow.yaml with string "true" default, forwarded through
// smart-execute-routing.yaml, and guarded in workflow-prep.yaml step-01.
#[path = "skip_pre_agent_validation_context_test.rs"]
mod skip_pre_agent_validation_context;

#[path = "existing_branch_context_test.rs"]
mod existing_branch_context;

// Issue #858: recipe task worktrees must always be created from a fresh remote
// base ref on a dedicated branch, never inheriting the caller checkout's dirty
// branch / local commits / uncommitted files.
#[path = "clean_worktree_baseline_test.rs"]
mod clean_worktree_baseline;

// Issue #858: workflow-worktree caller-checkout reuse refusal.
// Verifies step-04-setup-worktree refuses fail-closed (exit 1, zero stdout,
// stderr cites #858) when the target branch resolves to the caller's own
// checkout (Gates A/B/C) and that dirty caller state never leaks into a new
// task worktree, while legitimate separate-worktree reuse is preserved.
#[path = "workflow_worktree_caller_refusal_test.rs"]
mod workflow_worktree_caller_refusal;

// Issue #3592: a branch setup creates new from the base takes a name the
// remote does not have and gets no upstream; existing_branch reuses as before,
// and a clean branch that setup resumes is linked to its remote branch.
#[path = "issue_3592_new_branch_free_on_remote_test.rs"]
mod issue_3592_new_branch_free_on_remote;

// Issue #259: Documentation-vs-code drift detection tests.
// Verify docs match source code for flag injection, completions,
// memory index output format, and all new reference docs.
#[path = "doc_code_drift_test.rs"]
mod doc_code_drift;

// Issue #420 Doc Parity Batch E: hive-mind documentation port.
// Verifies the four ported docs (tutorials/getting-started, tutorials/tutorial,
// concepts/design, concepts/eval) exist at kebab-case Diataxis paths, are
// linked from docs/index.md, reference only real amplihack-hive symbols
// (no fabricated APIs), use `amplihack hive` CLI calls (not Python), and
// reference the `lbug` graph backend (not `kuzu`).
#[path = "hive_mind_doc_parity_test.rs"]
mod hive_mind_doc_parity;

// Issue #248: Native `amplihack orch run <WS_FILE>` regression test.
// Verifies the subcommand is wired into clap and short-circuits cleanly on an
// empty workstreams JSON array (matches multitask::run_multitask semantics).
#[path = "orch_run_cli_test.rs"]
mod orch_run_cli;

// sdk-comparison.yaml graceful skip when the native SDK eval runner is unavailable.
#[path = "sdk_comparison_optional_python_test.rs"]
mod sdk_comparison_optional_python;

// self-improvement-loop.yaml graceful-skip contract for native eval runner absence.
#[path = "self_improvement_loop_skip_test.rs"]
mod self_improvement_loop_skip;

// Issue #435: docs/discoveries.md rolling log.
// Verifies the file exists, follows the prescribed format (title, archive
// policy, entry format guide, category tags, dated seed entry, ToC), and
// is linked from docs/index.md under Contributing.
#[path = "discoveries_doc_test.rs"]
mod discoveries_doc;

// Issue #434: Gherkin v2 experiment disposition investigation.
// Verifies investigation doc structure, index.md linkage, and regression guards
// ensuring the gherkin-expert skill and allowlist entry remain present.
#[path = "gherkin_investigation_doc_test.rs"]
mod gherkin_investigation_doc;

// Issue #592: Skill frontmatter name validation.
// Ensures all SKILL.md `name:` fields match ^[a-z0-9-]+$ (no colons).
// Regression guard for amplihack:migrate → amplihack-migrate fix.
#[path = "skill_frontmatter_name_test.rs"]
mod skill_frontmatter_name;

// Issue #890: Skill frontmatter TYPE validation.
// Ensures every SKILL.md encodes name/description/argument-hint as string
// scalars (not YAML lists/maps). Regression guard for the Copilot CLI
// "argument-hint must be a string" failure (merge-ready fix, commit e0abfb4).
#[path = "skill_frontmatter_type_test.rs"]
mod skill_frontmatter_type;

#[path = "npe_hunting_skill_test.rs"]
mod npe_hunting_skill;

// QA-022: Formal specification for multitask orchestrator refactoring.
#[path = "multitask_orchestrator_spec_test.rs"]
mod multitask_orchestrator_spec;

// Issue #799: deterministic metadata-only workflow-log inventory helper.
#[path = "orch_workflow_log_inventory_test.rs"]
mod orch_workflow_log_inventory;

// Issue #891: smart-orchestrator active execution must not require orch_helper.py.
#[path = "active_recipe_guard.rs"]
mod active_recipe_guard;

// Issue #801: generated workflow requirements must omit saved preference notices.
#[path = "workflow_prep_requirements_sanitizer_test.rs"]
mod workflow_prep_requirements_sanitizer;

// Issues #599–#608: Repo-sweep regression tests.
// Guards against re-introduction of stale refs, broken links, missing feature gates.
#[path = "repo_sweep_issues_599_608_test.rs"]
mod repo_sweep_issues_599_608;

// Issue #605: GitHubDistributor TDD tests.
// Defines the contract for the fixed GitHubDistributor implementation.
// Tests FAIL against the feature-gated stubs and PASS after applying the
// implementation (UTF-8 truncation, base64 crate, temp file push, SHA
// idempotency, visibility parameter).
#[path = "github_distributor_tdd_test.rs"]
mod github_distributor_tdd;

// Issues #655/#656: SKILL.md stale Python instructions + git fetch resilience.
// #655 tests PASS (SKILL.md already fixed). #656 tests FAIL (TDD red) until
// workflow-prep.yaml step-01 breaks git fetch out of the &&-chain.
#[path = "issue_655_656_skill_fetch_resilience_test.rs"]
mod issue_655_656_skill_fetch_resilience;

#[path = "p1_workflow_reliability_test.rs"]
mod p1_workflow_reliability;

// Issue #661: Scan SKILL.md files for stale Python recipe-runner patterns.
// Prevents re-introduction of run_recipe_by_name, python3 -c recipe, etc.
#[path = "no_stale_python_patterns_test.rs"]
mod no_stale_python_patterns;

// Issue #746: Default workflow guidance must point to skills/recipes, not
// stale DEFAULT_WORKFLOW.md or UltraThink-era canonical instructions.
#[path = "issue_746_default_workflow_guidance_test.rs"]
mod issue_746_default_workflow_guidance;

// Issue #684: Host-aware workflow steps (commit refs, PR body, summary, percent-decode).
// TDD-RED tests — fail until implementation lands across 4 recipe files.
#[path = "issue_684_host_aware_workflow_test.rs"]
mod issue_684_host_aware_workflow;

// Issue #1595: step-03 tracking-issue selection on GitHub (explicit
// issue_number wins; task-text #N reused only when it is an open issue).
#[path = "issue_1595_tracking_issue_selection_test.rs"]
mod issue_1595_tracking_issue_selection;

// Issue #1881: step-03 uses local tracking unless create_issue=true, reuses an
// open issue with exactly the same title, and bounds creation retries.
#[path = "issue_1881_local_default_tracking_test.rs"]
mod issue_1881_local_default_tracking;
// base_branch and strict_delivery: the shared helper, the step-15/16 guard,
// step-06d for an issue in another repository, step-04's base, finalize, and
// the callers that do not deliver to base_branch (quick-change, auto-drive-light,
// smart-orchestrator's parallel launcher).
#[path = "workflow_delivery_inputs_test.rs"]
mod workflow_delivery_inputs;

// Issues #815/#804: default-workflow local tracking issue-number extraction.
// step-03b must accept hash-based `local-<hash>` references (propagate them),
// never surface a bare number for a local fallback, and never abort the workflow.
#[path = "issue_815_804_local_tracking_extract_test.rs"]
mod issue_815_804_local_tracking_extract;

// Issues #815/#804: downstream PR-scope consumers (pr_ready, final_status) must
// coerce a non-numeric local tracking issue_number to empty before scope matching.
#[path = "issue_815_804_local_tracking_scope_args_test.rs"]
mod issue_815_804_local_tracking_scope_args;

#[path = "issue_2538_terminal_state_cross_repo.rs"]
mod issue_2538_terminal_state_cross_repo;
// Issue #1017: PR-scope must match on the (head,base,same-repo) primary key so
// the recipe adopts its own unique-by-branch PR (stale --issue/--head-sha), and
// publish must be collision-tolerant (adopt an existing OPEN PR on create fail).
#[path = "pr_scope_primary_key_test.rs"]
mod pr_scope_primary_key;

// Issue #778: merge-ready must be platform-neutral, with explicit GitHub and
// Azure DevOps/AzDO guidance for every merge-readiness aspect.
#[path = "merge_ready_platform_contract_test.rs"]
mod merge_ready_platform_contract;

// code-philosophy-audit recipe structural parity tests.
#[path = "code_philosophy_audit_recipe_test.rs"]
mod code_philosophy_audit_recipe;

// Issue #849: default-workflow SKILL mirror parity + F-ERR-2 stale-citation guard.
// Pins byte-for-byte mirror equality, the extracted Step 17a gate node, absence of
// the stale `default-workflow.yaml:961` reference, and that the audit citations
// resolve to a live `step-17a-testing-evidence-gate` step in workflow-pr-review.yaml.
#[path = "issue_849_skill_mirror_citation_test.rs"]
mod issue_849_skill_mirror_citation;

// Phase-1 of #4610: verus-expert formal-methods skill contract tests. Pins the
// 4-file layout (bundle skill, agent, docs mirror, durable assessment), skill/
// agent frontmatter + agent-id resolution, mandated sections/keywords, evidence-
// grounded Verus vocabulary, primary-source citations, durability (no dated
// framing), the no-Bridge/no-kuzu/no-Python guards, ASCII cleanliness, and the
// mkdocs nav + known-agents registration so the skill loads.
#[path = "verus_expert_skill_test.rs"]
mod verus_expert_skill;

// Agent definitions leave the model to the user: each definition under
// amplifier-bundle/agents and docs/claude/agents parses, and none sets its
// model to `inherit`, which would override the user's default for helpers.
#[path = "agent_definitions_model_test.rs"]
mod agent_definitions_model;

// PR #1027 (spike/ci-wallclock-parallelize): CI wall-clock parallelization +
// conditional release-profile contract. Pins the 7 required check names, the
// removal of `needs: check` from test/install-smoke/cross-compile, the release
// fan-in, install-smoke's unconditional LTO-off, cross-compile's tag-keyed LTO,
// release.yml having no profile overrides, and [profile.release] full LTO.
// Structural — reads ci.yml / release.yml / Cargo.toml only.
#[path = "ci_wallclock_parallelize_test.rs"]
mod ci_wallclock_parallelize;

// Issue #1337: reusable agentic loop-health evaluation contract.
// Pins the loop-health-evaluator brick (three-outcome CONTINUE/DONE/STUCK
// verdict, evidence collection, exit-79 terminal handling, no numeric
// iteration cap, no per-step timeout), the `orch helper
// normalise-loop-verdict` fail-safe-to-STUCK helper, and runs the executable
// STUCK / malformed-verdict contract test.
#[path = "issue_1337_loop_health_evaluator_test.rs"]
mod issue_1337_loop_health_evaluator;

// Issue #1671: a rejected git hook in a checkpoint or publish step goes to a
// fixing agent and the step retries until the loop-health evaluator ends the
// loop. Pins the fixing recipe, its manifest entry, the brick budget, the
// reference page links, and runs the executable shell contract.
#[path = "issue_1671_hook_rejection_repair_test.rs"]
mod issue_1671_hook_rejection_repair;

// Issue #2626: a run's checkout runs the repository's pre-commit and pre-push
// hooks from its first commit and its first push, and a recipe push stops
// when either hook is missing. Runs the shell contract and pins its CI step.
#[path = "issue_2626_run_checkout_hooks_test.rs"]
mod issue_2626_run_checkout_hooks;

// Issues #1510 and #1437: the loop-evidence collector reads no round text for
// a refusal. It applies terminal_refusal from autodrive_refusal.sh, the helper
// autodrive_loop.sh sources: exit 79, or the runner's final failure_class
// marker with structural_refusal true. A review quoting the guard is not a
// refusal. Runs the real step-01 command through bash; needs bash, git and
// the built amplihack binary.
#[path = "issue_1510_collector_agent_prose_test.rs"]
mod issue_1510_collector_agent_prose;

// auto-drive-to-merge: wrap default-workflow and drive the PR to merge through
// two agentically-terminated loops (crusty, then merge-ready). Pins the absence
// of any numeric iteration cap, the fail-safe-to-blocking verdict defaults, the
// two forbidden-flag prohibitions, the evidence-gated merge, exit-79 terminality
// and the resume contract, and runs the executable STUCK / malformed-verdict
// contract test. Depends at RUNTIME on loop-health-evaluator (PR #1347); the
// tests themselves need only extract-json / extract-field, already on main.
#[path = "auto_drive_to_merge_test.rs"]
mod auto_drive_to_merge;

// Issue #2458: the base qa.toml declares how merge-ready criterion 1 is met.
#[path = "issue_2458_qa_declaration_test.rs"]
mod issue_2458_qa_declaration;

// Issue #1641: a resumed run whose branch already has an open, same-repo PR
// that the assessment reports as EXISTING_OPEN_PR finalizes as such instead of
// FAILED_IMPLEMENTATION; failing checks are repaired first (#2966; BLOCKED_CI
// only for a cause the run cannot fix), and every fail-closed case (no PR, no
// verification signal, hollow success, blockers) is kept. Runs the real
// validator against a private git repo and a stub gh.
#[path = "issue_1641_finalization_open_pr.rs"]
mod issue_1641_finalization_open_pr;

// Issue #1714: under auto-drive, a default-workflow build that finalizes
// BLOCKED_CI (#2966: an unfixable cause, named, from the assessment) with a
// published open PR hands that PR to the crusty and
// merge-ready loops; a standalone run and every other failure still fail
// closed. Runs the real validator and autodrive-build step-03 against stubs.
#[path = "issue_1714_finalization_handoff.rs"]
mod issue_1714_finalization_handoff;

#[path = "issue_1642_github_origin_parsing.rs"]
mod issue_1642_github_origin_parsing;

// Issue #1762: a target branch checked out in the caller's own checkout gets a
// task worktree on a local alias (`<B>--wt-<n>`) tracking origin/<B>; every
// later push and PR lookup uses <B>. Runs step 4, the push steps, the
// finalization helpers and the two new tools against a bare local origin and
// a fake gh, all through `isolated(..)`.
#[path = "issue_1762_caller_branch_alias_test.rs"]
mod issue_1762_caller_branch_alias;

// Issue #3507: with AMPLIHACK_WORKTREE_LOCK_FILE set, step-04 and
// autodrive_pr_worktree.sh hold a blocking shared flock on it while they
// create or reuse a worktree; without it nothing is opened. Linux only.
#[path = "issue_3507_worktree_lock_test.rs"]
mod issue_3507_worktree_lock;

// Issue #2471 (first slice of #2472): a failed push step (15, 18c) gets
// an agentic recovery. The real steps, taken by id, run through
// recipe-runner-rs against a bare remote whose pre-receive hook rejects an
// inherited RECIPE_VAR_issue_number, with a fake agent. Skipped without the
// runner; CI installs it.
#[path = "push_failure_recovery.rs"]
mod push_failure_recovery;

// Issue #1697: bundled journalistic-writing-style skill — content, trigger
// separation from documentation-writing, registration, isolated install.
#[path = "journalistic_writing_style_skill_test.rs"]
mod journalistic_writing_style_skill;

// Issue #1764: no git that a test or amplihack starts may wait on a
// credential prompt. Checks the cargo [env] table and isolated(..), runs git
// through amplihack_git::command() and under script and plain timeout against
// a server on 127.0.0.1 that answers 401, and pins the recipe guidance for
// long commands and the how-to links.
#[path = "issue_1764_git_never_prompts_test.rs"]
mod issue_1764_git_never_prompts;

// Issue #1771: runs tests/issue_1771_precommit_symlinked_caches.sh, the suite
// for the symlinked pre-commit cache sweep in scripts/git-hook-cargo.sh, so
// `cargo test --workspace` covers the shell change as well as CI's lint job.
#[path = "issue_1771_precommit_symlinked_caches_test.rs"]
mod issue_1771_precommit_symlinked_caches;

// Issue #2712: a recipe shell suite started inside a recipe run inherited
// AMPLIHACK_WORK_ROOT and AMPLIHACK_WORK_ROOT_EXPLICIT=1 and put its
// worktrees in the shared work root, outside its own EXIT trap. Runs
// test-default-workflow-reliability.sh with an explicit work root supplied
// from outside and requires that directory to stay empty, plus two unit tests
// of the shared setup fragment the suites source.
#[path = "issue_2712_recipe_test_work_root.rs"]
mod issue_2712_recipe_test_work_root;

// Issue #1966: is_critical_code is a required caller input. consensus-workflow
// step 0 and consensus-tdd-impl reject a missing or malformed value before any
// route, and the route gate fails unless exactly one route completed. Static
// checks, helper unit tests in bash, and the real recipes through
// recipe-runner-rs with agent steps stubbed, all under isolated(..).
#[path = "issue_1966_consensus_criticality.rs"]
mod issue_1966_consensus_criticality;

// Issue #1619 (TDD): the small-diff combined review. Runs the review-mode
// step's script against a temporary git repository with the settings in a
// temporary home, and checks the answer it prints in each case.
#[path = "issue_1619_review_mode_test.rs"]
mod issue_1619_review_mode;

// Issue #1619: a step whose shell body was extracted into
// amplifier-bundle/tools/ for the brick budget still has to be readable by
// the tests that assert on it. One place follows the call-out.
#[path = "recipe_step_body.rs"]
mod recipe_step_body;

// Issues #2343, #1726, #2809: finalization reads the run's real outcome.
#[path = "issue_2343_finalization_outcome.rs"]
mod issue_2343_finalization_outcome;

// Issue #2966, crusty rounds 1 to 3: continue-ci-repair's body starts one fresh
// assessment pass, hands it the last answer as data, prints its answer and
// passes on the nested run's exit code, with no loop and no answer field read.
// Runs the real dispatcher with a stub nested `recipe run`.
#[path = "issue_2966_ci_repair_reentry.rs"]
mod issue_2966_ci_repair_reentry;

// The workflow shell tests clear AMPLIHACK_BUNDLE_ROOT for the shells they
// start; this module re-runs them with a decoy bundle selected.
#[path = "../support/bundle_root_decoy.rs"]
mod bundle_root_decoy;
#[path = "resolution_tests_with_decoy_bundle.rs"]
mod resolution_tests_with_decoy_bundle;
