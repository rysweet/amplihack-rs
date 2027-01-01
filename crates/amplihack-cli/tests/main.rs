//! Single integration-test binary for the `amplihack-cli` package.
//!
//! Every top-level `.rs` file in this directory used to be its own test target,
//! so Cargo compiled and linked one executable per file (none of which sccache
//! can cache: they are bin crate types). They are now modules of this one
//! crate root, wired as the single `[[test]] name = "cli_integration"` target
//! (`autotests = false` in the manifest). Each module keeps the name of its
//! old target minus any `_test` suffix, so a former
//! `cargo test -p amplihack-cli --test <name>` is now
//! `cargo test -p amplihack-cli --test cli_integration <module>::`.
//!
//! All modules share one process under `cargo test`. A test that must change
//! the environment or the working directory runs its body in a child process
//! of this binary (`support::quiet_process::in_quiet_process`) and makes the
//! change there with the `child_*` functions; stubs that tests exec are
//! written with `support::exec_stub`.
//!
//! To add a new integration test file: create `<name>.rs` here and add a
//! `#[path = "<name>.rs"] mod <name>;` line below. Do NOT add a new
//! `[[test]]` entry to the manifest. The guards in
//! `tests/integration/test_harness_binary_path_contract_test.rs`, which run in
//! the `amplihack` package's `integration` binary, fail on anything this root
//! does not reach and on process-state changes outside a quiet child.

#[path = "../../../tests/support/isolated_amplihack.rs"]
mod isolated_amplihack;
// Issue #2658: shared pinned recipe-runner-rs resolution.
#[path = "../../../tests/support/pinned_runner.rs"]
mod pinned_runner;
mod support;

#[path = "issue_3240_list_config.rs"]
mod issue_3240_list_config;

#[path = "issue_3240_list_scenarios.rs"]
mod issue_3240_list_scenarios;

#[path = "issue_2922_quiet_child_purge.rs"]
mod issue_2922_quiet_child_purge;

#[path = "issue_2808_named_checkout.rs"]
mod issue_2808_named_checkout;

#[path = "issue_2884_task_conditions.rs"]
mod issue_2884_task_conditions;

#[path = "issue_2912_standing_relaunch.rs"]
mod issue_2912_standing_relaunch;

#[path = "issue_2912_supervisor_skill.rs"]
mod issue_2912_supervisor_skill;

#[path = "issue_2912_crash_loop_stop.rs"]
mod issue_2912_crash_loop_stop;

#[path = "issue_2329_autodrive_outcomes.rs"]
mod issue_2329_autodrive_outcomes;
#[path = "issue_2569_criterion1_judgement.rs"]
mod issue_2569_criterion1_judgement;
#[path = "issue_2575_agentic_merge_ready.rs"]
mod issue_2575_agentic_merge_ready;
// #3129: the goal loop, its shared module and its behaviour tests.
#[path = "issue_3129_goal_loop/mod.rs"]
mod issue_3129_goal_loop;
#[path = "issue_3161_pr_url_live_run.rs"]
mod issue_3161_pr_url_live_run;
// #3364: the waiting record and `recipe waiting`.
#[path = "issue_3364_waiting_listing.rs"]
mod issue_3364_waiting_listing;
#[path = "issue_3931_await_answer/mod.rs"]
mod issue_3931_await_answer;
// #3628: a check with a conclusion and a completion time is finished.
#[path = "issue_3628_concluded_checks.rs"]
mod issue_3628_concluded_checks;
// #3951: pause and resume findings of the #3937 outside-in QA.
#[path = "issue_3951_pause_resume/mod.rs"]
mod issue_3951_pause_resume;
// PR #3190 review: the #3161 drive cases and a run that ends unread, real runner.
#[path = "issue_3161_pinned_runner_drive.rs"]
mod issue_3161_pinned_runner_drive;
#[path = "issue_3162_stdin_prompt_guidance.rs"]
mod issue_3162_stdin_prompt_guidance;
// #3162: guidance reaches an agent step of a nested recipe, real runner.
#[path = "issue_3162_nested_recipe_guidance.rs"]
mod issue_3162_nested_recipe_guidance;
// PR #3190 review: Copilot reads a block after a stdin prompt (run by hand).
#[path = "issue_3162_copilot_stdin_live.rs"]
mod issue_3162_copilot_stdin_live;
// PR #3190 review: the launcher's half of the Copilot stdin route, in CI.
#[path = "issue_3162_copilot_stdin_launcher.rs"]
mod issue_3162_copilot_stdin_launcher;
// Issue #3642: a marked goal turn launch moves its goal and task text to the
// Claude system prompt; the real launcher with a stand-in `claude`.
#[path = "issue_3642_run_prompt_launch.rs"]
mod issue_3642_run_prompt_launch;
// #3435: guidance reaches an agent step that is already running.
#[path = "issue_3435_running_step_guidance.rs"]
mod issue_3435_running_step_guidance;
#[path = "issue_3457_extra_launch_hooks.rs"]
mod issue_3457_extra_launch_hooks;
// #3679: a launch nested in a hooked step records no guidance drop.
#[path = "issue_3679_nested_claude_guidance.rs"]
mod issue_3679_nested_claude_guidance;
// #3599: the event that ends a run's wait for its model service.
#[path = "issue_3599_service_wait_event.rs"]
mod issue_3599_service_wait_event;
// #3547: an install does not stop runs in progress that set extra hooks.
#[path = "issue_3547_install_keeps_runs.rs"]
mod issue_3547_install_keeps_runs;
// #3580: an install does not change what a run in flight uses.
#[path = "issue_3580_install_keeps_runs_in_flight.rs"]
mod issue_3580_install_keeps_runs_in_flight;
#[path = "issue_3593_starting_bundle.rs"]
mod issue_3593_starting_bundle;
// #3129 PR 2: the build goal loop and the old tools it keeps alive.
#[path = "issue_3129_build_loop/mod.rs"]
mod issue_3129_build_loop;
// #3644: workflow-prep keeps the key and shape of every output later steps read.
#[path = "issue_3644_prep_outputs.rs"]
mod issue_3644_prep_outputs;
// #3427: a build that delivered nothing ends as failed.
mod issue_3427_undelivered_build;
// #3427: autodrive-build step-02r reports an undelivered build, not a failed attempt.
mod issue_3427_step02r_delivery;
// #1888: the merge method, through `amplihack recipe run` and the real runner.
mod issue_1888_merge_method_recipe_run;
#[path = "issue_2582_context_off_argv.rs"]
mod issue_2582_context_off_argv;
#[path = "issue_2582_degraded_runner_no_set.rs"]
mod issue_2582_degraded_runner_no_set;
#[path = "issue_2582_real_runner_argv.rs"]
mod issue_2582_real_runner_argv;
#[path = "issue_2585_launch_notices_stderr.rs"]
mod issue_2585_launch_notices_stderr;
#[path = "issue_2959_invocation_record_lifetime.rs"]
mod issue_2959_invocation_record_lifetime;
// #3053, #2996, #2997: every auto-drive step uses the runner-bound state folder.
mod issue_3053_one_state_folder;

#[path = "issue_1753_expired_live.rs"]
mod issue_1753_expired_live;
#[path = "issue_1753_login_identity.rs"]
mod issue_1753_login_identity;
#[path = "issue_1753_refusal_named_once.rs"]
mod issue_1753_refusal_named_once;
#[path = "issue_1947_login_identity.rs"]
mod issue_1947_login_identity;
#[path = "issue_1962_causes.rs"]
mod issue_1962_causes;
#[path = "issue_1962_dir_rule.rs"]
mod issue_1962_dir_rule;
#[path = "issue_1962_dry_run.rs"]
mod issue_1962_dry_run;
#[path = "issue_1962_host_a_cause.rs"]
mod issue_1962_host_a_cause;
#[path = "issue_1962_refresh_ledger.rs"]
mod issue_1962_refresh_ledger;
#[path = "issue_1962_seed.rs"]
mod issue_1962_seed;
#[path = "issue_1962_seed_cmd.rs"]
mod issue_1962_seed_cmd;
#[path = "issue_1962_seed_output.rs"]
mod issue_1962_seed_output;
#[path = "issue_1962_seed_scan.rs"]
mod issue_1962_seed_scan;
#[path = "issue_1974_probe_sandbox.rs"]
mod issue_1974_probe_sandbox;
#[path = "issue_1976_orphaned_nested_run.rs"]
mod issue_1976_orphaned_nested_run;
#[path = "issue_1976_real_runner_nested_run.rs"]
mod issue_1976_real_runner_nested_run;
#[path = "issue_1976_removed_should_publish.rs"]
mod issue_1976_removed_should_publish;
#[path = "issue_2030_guards.rs"]
mod issue_2030_guards;
#[path = "issue_2030_no_prompt_in_argv.rs"]
mod issue_2030_no_prompt_in_argv;
#[path = "issue_3869_runner_limit_ignored.rs"]
mod issue_3869_runner_limit_ignored;
#[path = "issue_3945_expired_refreshable.rs"]
mod issue_3945_expired_refreshable;

#[path = "active_agent_binary_default_test.rs"]
mod active_agent_binary_default;
#[path = "agentic_workflow_first_present.rs"]
mod agentic_workflow_first_present;
#[path = "auto_mode_prompt_delivery.rs"]
mod auto_mode_prompt_delivery;
#[path = "bugfix_341_install_freshness.rs"]
mod bugfix_341_install_freshness;
#[path = "bugfix_install_tests.rs"]
mod bugfix_install_tests;
#[path = "cargo_cxx_pin_test.rs"]
mod cargo_cxx_pin;
#[path = "claude_code_plugin_manifest.rs"]
mod claude_code_plugin_manifest;
#[path = "claude_install_contract.rs"]
mod claude_install_contract;
#[path = "claude_profile_rotation_skill_present.rs"]
mod claude_profile_rotation_skill_present;
#[path = "codex_frontdoor_contract.rs"]
mod codex_frontdoor_contract;
#[path = "cycle2_module_budget.rs"]
mod cycle2_module_budget;
#[path = "dead_code_guard.rs"]
mod dead_code_guard;
#[path = "doctor_prompt_delivery.rs"]
mod doctor_prompt_delivery;
#[path = "install_update_output_contract.rs"]
mod install_update_output_contract;
#[path = "issue_1274_one_path_traversal.rs"]
mod issue_1274_one_path_traversal;
#[path = "issue_1333_leaf_steps_do_not_orchestrate.rs"]
mod issue_1333_leaf_steps_do_not_orchestrate;
#[path = "issue_1348_documented_cli_commands_exist.rs"]
mod issue_1348_documented_cli_commands_exist;
#[path = "issue_1356_release_tags_last.rs"]
mod issue_1356_release_tags_last;
#[path = "issue_1358_sccache_installed_before_cargo.rs"]
mod issue_1358_sccache_installed_before_cargo;
#[path = "issue_1437_final_marker.rs"]
mod issue_1437_final_marker;
#[path = "issue_1526_release_version_stamp.rs"]
mod issue_1526_release_version_stamp;
#[path = "issue_1552_investigation_report_written.rs"]
mod issue_1552_investigation_report_written;
#[path = "issue_1553_max_total_steps_cap.rs"]
mod issue_1553_max_total_steps_cap;
#[path = "issue_1561_step_outputs_prefer_recipe_var.rs"]
mod issue_1561_step_outputs_prefer_recipe_var;
#[path = "issue_1567_nested_profile.rs"]
mod issue_1567_nested_profile;
#[path = "issue_1569_auto_switch.rs"]
mod issue_1569_auto_switch;
#[path = "issue_1570_auto_prompt_file.rs"]
mod issue_1570_auto_prompt_file;
#[path = "issue_1570_autodrive_recipes.rs"]
mod issue_1570_autodrive_recipes;
#[path = "issue_1570_body_file.rs"]
mod issue_1570_body_file;
#[path = "issue_1570_context_value.rs"]
mod issue_1570_context_value;
#[path = "issue_1570_recipe_context_file.rs"]
mod issue_1570_recipe_context_file;
#[path = "issue_1570_recipe_text.rs"]
mod issue_1570_recipe_text;
#[path = "issue_1570_run_output_stdin.rs"]
mod issue_1570_run_output_stdin;
#[path = "issue_1578_profile_usage.rs"]
mod issue_1578_profile_usage;
#[path = "issue_1592_daemon.rs"]
mod issue_1592_daemon;
#[path = "issue_1592_oneshot.rs"]
mod issue_1592_oneshot;
#[path = "issue_1592_recovery.rs"]
mod issue_1592_recovery;
#[path = "issue_1592_root.rs"]
mod issue_1592_root;
#[path = "issue_1592_root_rotator.rs"]
mod issue_1592_root_rotator;
#[path = "issue_1606_config_cli.rs"]
mod issue_1606_config_cli;
#[path = "issue_1606_detach.rs"]
mod issue_1606_detach;
#[path = "issue_1618_fixture.rs"]
mod issue_1618_fixture;
#[path = "issue_1618_wait_ends.rs"]
mod issue_1618_wait_ends;
#[path = "issue_1618_wait_profiles.rs"]
mod issue_1618_wait_profiles;
#[path = "issue_1618_wait_recipe.rs"]
mod issue_1618_wait_recipe;
#[path = "issue_1618_wait_settings.rs"]
mod issue_1618_wait_settings;
#[path = "issue_1618_wait_signals.rs"]
mod issue_1618_wait_signals;
#[path = "issue_1618_wait_stdin.rs"]
mod issue_1618_wait_stdin;
#[path = "issue_1618_wait_step.rs"]
mod issue_1618_wait_step;
#[path = "issue_1618_wait_threshold.rs"]
mod issue_1618_wait_threshold;
#[path = "issue_1621_harness_overflow.rs"]
mod issue_1621_harness_overflow;
#[path = "issue_1634_shared_sessions.rs"]
mod issue_1634_shared_sessions;
#[path = "issue_1650_profile_identity.rs"]
mod issue_1650_profile_identity;
#[path = "issue_1659_limit_resume_gate.rs"]
mod issue_1659_limit_resume_gate;
#[path = "issue_1688_routing_gap_report.rs"]
mod issue_1688_routing_gap_report;
#[path = "issue_1690_isolated_autostart.rs"]
mod issue_1690_isolated_autostart;
#[path = "issue_1691_switch_live.rs"]
mod issue_1691_switch_live;
#[path = "issue_1698_probe_load.rs"]
mod issue_1698_probe_load;
#[path = "issue_1699_isolated_profile_root.rs"]
mod issue_1699_isolated_profile_root;
#[path = "issue_1699_real_root_guard.rs"]
mod issue_1699_real_root_guard;
#[path = "issue_1707_claim_check_shell_suites.rs"]
mod issue_1707_claim_check_shell_suites;
#[path = "issue_1740_checks_tool.rs"]
mod issue_1740_checks_tool;
#[path = "issue_1740_diff_limits.rs"]
mod issue_1740_diff_limits;
#[path = "issue_1740_diff_limits_awk.rs"]
mod issue_1740_diff_limits_awk;
#[path = "issue_1740_diff_limits_guards.rs"]
mod issue_1740_diff_limits_guards;
#[path = "issue_1740_diff_limits_shared_config.rs"]
mod issue_1740_diff_limits_shared_config;
#[path = "issue_1740_quick_change_recipe.rs"]
mod issue_1740_quick_change_recipe;
#[path = "issue_1740_quick_change_steps.rs"]
mod issue_1740_quick_change_steps;
#[path = "issue_1740_routing_recipes.rs"]
mod issue_1740_routing_recipes;
#[path = "issue_1740_select_workflow.rs"]
mod issue_1740_select_workflow;
#[path = "issue_1740_state_gates.rs"]
mod issue_1740_state_gates;
#[path = "issue_1741_fixture.rs"]
mod issue_1741_fixture;
#[path = "issue_1741_recipe_recovery.rs"]
mod issue_1741_recipe_recovery;
#[path = "issue_1741_recovery_admission.rs"]
mod issue_1741_recovery_admission;
#[path = "issue_1741_recovery_compatibility.rs"]
mod issue_1741_recovery_compatibility;
#[path = "issue_1741_recovery_security.rs"]
mod issue_1741_recovery_security;
#[path = "issue_1741_runner_contract.rs"]
mod issue_1741_runner_contract;
#[path = "issue_1745_home_statusline.rs"]
mod issue_1745_home_statusline;
#[path = "issue_1746_daily_archive_rotator.rs"]
mod issue_1746_daily_archive_rotator;
#[path = "issue_1746_sessions_archive.rs"]
mod issue_1746_sessions_archive;
#[path = "issue_1746_sessions_live.rs"]
mod issue_1746_sessions_live;
#[path = "issue_1746_sessions_lock_restore.rs"]
mod issue_1746_sessions_lock_restore;
#[path = "issue_1760_agent_markers.rs"]
mod issue_1760_agent_markers;
#[path = "issue_1760_agent_profile_resolved.rs"]
mod issue_1760_agent_profile_resolved;
#[path = "issue_1760_agent_register_discover.rs"]
mod issue_1760_agent_register_discover;
#[path = "issue_1760_agent_register_env.rs"]
mod issue_1760_agent_register_env;
#[path = "issue_1760_agent_register_pane.rs"]
mod issue_1760_agent_register_pane;
#[path = "issue_1760_agent_registry.rs"]
mod issue_1760_agent_registry;
#[path = "issue_1760_agent_registry_safety.rs"]
mod issue_1760_agent_registry_safety;
#[path = "issue_1760_agent_source_scan.rs"]
mod issue_1760_agent_source_scan;
#[path = "issue_1760_agent_supervise.rs"]
mod issue_1760_agent_supervise;
#[path = "issue_1760_agent_supervise_checks.rs"]
mod issue_1760_agent_supervise_checks;
#[path = "issue_1760_agent_supervise_dupes.rs"]
mod issue_1760_agent_supervise_dupes;
#[path = "issue_1760_agent_supervise_limits.rs"]
mod issue_1760_agent_supervise_limits;
#[path = "issue_1760_agent_tmux_scope.rs"]
mod issue_1760_agent_tmux_scope;
#[path = "issue_1760_agent_wrapper.rs"]
mod issue_1760_agent_wrapper;
#[path = "issue_1760_agent_wrapper_refusals.rs"]
mod issue_1760_agent_wrapper_refusals;
#[path = "issue_1760_fake_proc.rs"]
mod issue_1760_fake_proc;
#[path = "issue_1760_fake_systemd_run.rs"]
mod issue_1760_fake_systemd_run;
#[path = "issue_1760_fakes.rs"]
mod issue_1760_fakes;
#[path = "issue_1760_fixture.rs"]
mod issue_1760_fixture;
#[path = "issue_1760_fixture_files.rs"]
mod issue_1760_fixture_files;
#[path = "issue_1794_wait.rs"]
mod issue_1794_wait;
#[path = "issue_1797_capacity_summary.rs"]
mod issue_1797_capacity_summary;
#[path = "issue_1801_capacity_wait.rs"]
mod issue_1801_capacity_wait;
#[path = "issue_1801_evaluator_retry.rs"]
mod issue_1801_evaluator_retry;
#[path = "issue_1802_auto_drive_light_eligibility.rs"]
mod issue_1802_auto_drive_light_eligibility;
#[path = "issue_1802_auto_drive_light_recipe.rs"]
mod issue_1802_auto_drive_light_recipe;
#[path = "issue_1802_auto_drive_light_round.rs"]
mod issue_1802_auto_drive_light_round;
#[path = "issue_1803_rotation_owner.rs"]
mod issue_1803_rotation_owner;
#[path = "issue_1808_run_cleanup.rs"]
mod issue_1808_run_cleanup;
#[path = "issue_1811_fail_open.rs"]
mod issue_1811_fail_open;
#[path = "issue_1811_fixture.rs"]
mod issue_1811_fixture;
#[path = "issue_1811_governor.rs"]
mod issue_1811_governor;
#[path = "issue_1811_limits.rs"]
mod issue_1811_limits;
#[path = "issue_1811_nesting.rs"]
mod issue_1811_nesting;
#[path = "issue_1811_status.rs"]
mod issue_1811_status;
#[path = "issue_1811_switch.rs"]
mod issue_1811_switch;
#[path = "issue_1818_no_session_limit.rs"]
mod issue_1818_no_session_limit;
#[path = "issue_1846_exhausted_reading.rs"]
mod issue_1846_exhausted_reading;
#[path = "issue_1870_reread_probe_mode.rs"]
mod issue_1870_reread_probe_mode;
#[path = "issue_1954_first_install_restager.rs"]
mod issue_1954_first_install_restager;
#[path = "issue_1954_install_leaves_live_runs_alone.rs"]
mod issue_1954_install_leaves_live_runs_alone;
#[path = "issue_1954_no_foreign_signals.rs"]
mod issue_1954_no_foreign_signals;
#[path = "issue_1955_install_cli.rs"]
mod issue_1955_install_cli;
#[path = "issue_1973_rotate_fixture.rs"]
mod issue_1973_rotate_fixture;
#[path = "issue_1973_wait_helpers.rs"]
mod issue_1973_wait_helpers;
#[path = "issue_1979_crusty_minor_followups.rs"]
mod issue_1979_crusty_minor_followups;
#[path = "issue_1985_codex_agent_step_flags.rs"]
mod issue_1985_codex_agent_step_flags;
#[path = "issue_3301_model_weeks.rs"]
mod issue_3301_model_weeks;
#[path = "issue_3391_recipe_profile.rs"]
mod issue_3391_recipe_profile;
#[path = "issue_3564_minor_issues_followups.rs"]
mod issue_3564_minor_issues_followups;
#[path = "issue_3696_exclude.rs"]
mod issue_3696_exclude;
#[path = "issue_3700_release_changelog.rs"]
mod issue_3700_release_changelog;
#[path = "issue_3700_release_check_staged.rs"]
mod issue_3700_release_check_staged;
#[path = "issue_3733_recipe_credit.rs"]
mod issue_3733_recipe_credit;
#[path = "issue_4082_azure_cleanup.rs"]
mod issue_4082_azure_cleanup;
#[path = "issue_4082_qa_team_scenario.rs"]
mod issue_4082_qa_team_scenario;
#[path = "issue_4082_workstreams_cleanup.rs"]
mod issue_4082_workstreams_cleanup;
// Local-model launches of `amplihack codex`: the generated Codex home and
// AMPLIHACK_HOOK_TEXT=none for the child.
#[path = "codex_local_model_launch/mod.rs"]
mod codex_local_model_launch;
#[path = "issue_2001_codex_usage.rs"]
mod issue_2001_codex_usage;
#[path = "issue_2005_codex_account_swap.rs"]
mod issue_2005_codex_account_swap;
#[path = "issue_2010_codex_exec_notice.rs"]
mod issue_2010_codex_exec_notice;
#[path = "issue_2019_private_binary.rs"]
mod issue_2019_private_binary;
#[path = "issue_2042_fake_proc_seam.rs"]
mod issue_2042_fake_proc_seam;
#[path = "issue_2042_host_proc_strace.rs"]
mod issue_2042_host_proc_strace;
#[path = "issue_2042_proc_root_guard.rs"]
mod issue_2042_proc_root_guard;
#[path = "issue_2042_seam_dry_run_and_refusal.rs"]
mod issue_2042_seam_dry_run_and_refusal;
#[path = "issue_2095_test_rotator_lifetime.rs"]
mod issue_2095_test_rotator_lifetime;
#[path = "issue_2190_recipe_steps_report_real_exit_status.rs"]
mod issue_2190_recipe_steps_report_real_exit_status;
#[path = "issue_2211_live_freshness.rs"]
mod issue_2211_live_freshness;
#[path = "issue_2218_excluded.rs"]
mod issue_2218_excluded;
// #3813: `profile usage` reads an excluded login with its stored token only.
#[path = "issue_2284_codex_recovery.rs"]
mod issue_2284_codex_recovery;
#[path = "issue_2284_codex_reset_recovery.rs"]
mod issue_2284_codex_reset_recovery;
#[path = "issue_2317_codex_step_commits_in_worktree.rs"]
mod issue_2317_codex_step_commits_in_worktree;
#[path = "issue_2336_autodrive_completion.rs"]
mod issue_2336_autodrive_completion;
#[path = "issue_2339_follow.rs"]
mod issue_2339_follow;
#[path = "issue_2339_watch_start.rs"]
mod issue_2339_watch_start;
#[path = "issue_2535_recipe_guide_cli.rs"]
mod issue_2535_recipe_guide_cli;
#[path = "issue_2535_recipe_guide_injection.rs"]
mod issue_2535_recipe_guide_injection;
#[path = "issue_2535_recipe_guide_publish.rs"]
mod issue_2535_recipe_guide_publish;
#[path = "issue_2538_cross_repo_refusal.rs"]
mod issue_2538_cross_repo_refusal;
#[path = "issue_2539_step_recovery_driver.rs"]
mod issue_2539_step_recovery_driver;
#[path = "issue_2539_step_recovery_fixture.rs"]
mod issue_2539_step_recovery_fixture;
#[path = "issue_2539_step_recovery_init.rs"]
mod issue_2539_step_recovery_init;
#[path = "issue_2539_step_recovery_loop.rs"]
mod issue_2539_step_recovery_loop;
#[path = "issue_2539_step_recovery_policy.rs"]
mod issue_2539_step_recovery_policy;
#[path = "issue_2539_step_recovery_recipes.rs"]
mod issue_2539_step_recovery_recipes;
#[path = "issue_2539_step_recovery_recurrence.rs"]
mod issue_2539_step_recovery_recurrence;
#[path = "issue_2539_step_recovery_report.rs"]
mod issue_2539_step_recovery_report;
#[path = "issue_2539_step_recovery_stop.rs"]
mod issue_2539_step_recovery_stop;
#[path = "issue_2539_step_recovery_validation.rs"]
mod issue_2539_step_recovery_validation;
#[path = "issue_2658_routing_replay.rs"]
mod issue_2658_routing_replay;
#[path = "issue_2731_login_change_wait.rs"]
mod issue_2731_login_change_wait;
#[path = "issue_2783_recipe_guide_work_root.rs"]
mod issue_2783_recipe_guide_work_root;
#[path = "issue_2815_piped_prompt_wait.rs"]
mod issue_2815_piped_prompt_wait;
#[path = "issue_2857_limit_after_a_wait.rs"]
mod issue_2857_limit_after_a_wait;
#[path = "issue_2857_wakes_only_on_room.rs"]
mod issue_2857_wakes_only_on_room;
#[path = "issue_2882_spend_limit_capacity_wait.rs"]
mod issue_2882_spend_limit_capacity_wait;
#[path = "issue_2889_freshest_live_reading.rs"]
mod issue_2889_freshest_live_reading;
#[path = "issue_2890_limit_handed_on.rs"]
mod issue_2890_limit_handed_on;
#[path = "issue_2909_limit_event.rs"]
mod issue_2909_limit_event;
#[path = "issue_2911_auto_switch_chosen_profile.rs"]
mod issue_2911_auto_switch_chosen_profile;
#[path = "issue_2911_codex_credits.rs"]
mod issue_2911_codex_credits;
#[path = "issue_2911_forged_limit_message.rs"]
mod issue_2911_forged_limit_message;
#[path = "issue_2911_prompt_loss_ending.rs"]
mod issue_2911_prompt_loss_ending;
#[path = "issue_2911_prompt_loss_resumes.rs"]
mod issue_2911_prompt_loss_resumes;
#[path = "issue_2911_repeated_limits_wait.rs"]
mod issue_2911_repeated_limits_wait;
#[path = "issue_2911_spend_limit_no_reset.rs"]
mod issue_2911_spend_limit_no_reset;
#[path = "issue_2911_wait_wakes_on_events.rs"]
mod issue_2911_wait_wakes_on_events;
#[path = "issue_2911_weekly_limit_waits.rs"]
mod issue_2911_weekly_limit_waits;
#[path = "issue_2952_codex_limit_texts.rs"]
mod issue_2952_codex_limit_texts;
#[path = "issue_2967_other_logins.rs"]
mod issue_2967_other_logins;
#[path = "issue_3627_spend_limit_wait.rs"]
mod issue_3627_spend_limit_wait;
#[path = "issue_3763_rerun_notes.rs"]
mod issue_3763_rerun_notes;
#[path = "issue_3768_model_wait.rs"]
mod issue_3768_model_wait;
#[path = "issue_3813_excluded_usage.rs"]
mod issue_3813_excluded_usage;
#[path = "issue_3854_ended_login.rs"]
mod issue_3854_ended_login;
#[path = "issue_3867_credit_fallback_status.rs"]
mod issue_3867_credit_fallback_status;
#[path = "issue_439_no_per_step_timeout.rs"]
mod issue_439_no_per_step_timeout;
#[path = "issue_507_routing_question_passthrough.rs"]
mod issue_507_routing_question_passthrough;
#[path = "issue_585_copilot_npm_hang.rs"]
mod issue_585_copilot_npm_hang;
#[path = "issue_634_asset_resolution_parity.rs"]
mod issue_634_asset_resolution_parity;
#[path = "issue_646_quality_audit_cycle_bugs.rs"]
mod issue_646_quality_audit_cycle_bugs;
#[path = "issue_672_workflow_reliability_contracts.rs"]
mod issue_672_workflow_reliability_contracts;
#[path = "issue_754_scoped_monitor_contracts.rs"]
mod issue_754_scoped_monitor_contracts;
#[path = "issue_817_runtime_artifact_resolution.rs"]
mod issue_817_runtime_artifact_resolution;
#[path = "issue_820_merge_validations_mixed_output.rs"]
mod issue_820_merge_validations_mixed_output;
#[path = "issue_833_merge_validations_json_tolerance.rs"]
mod issue_833_merge_validations_json_tolerance;
#[path = "issue_860_pr_guide_present.rs"]
mod issue_860_pr_guide_present;
#[path = "issue_899_merge_validations_abstention.rs"]
mod issue_899_merge_validations_abstention;
#[path = "no_capacity_notice_statusline.rs"]
mod no_capacity_notice_statusline;
#[path = "pr_712_named_asset_canonicalization.rs"]
mod pr_712_named_asset_canonicalization;
#[path = "profile_issue_1804.rs"]
mod profile_issue_1804;
#[path = "profile_issue_3181.rs"]
mod profile_issue_3181;
#[path = "profile_overflow.rs"]
mod profile_overflow;
#[path = "profile_platform.rs"]
mod profile_platform;
#[path = "profile_rotate_issue_1886.rs"]
mod profile_rotate_issue_1886;
#[path = "profile_usage_direct.rs"]
mod profile_usage_direct;
// Issue #3486: a login the rotator has just read directly is read passively
// by `profile usage`, with no request.
#[path = "issue_3392_shared_login.rs"]
mod issue_3392_shared_login;
#[path = "issue_3486_rotator_readings_stand_in.rs"]
mod issue_3486_rotator_readings_stand_in;
#[path = "issue_3848_reads_per_cycle.rs"]
mod issue_3848_reads_per_cycle;
#[path = "remote_cli_contract.rs"]
mod remote_cli_contract;
#[path = "runner_probe_cleanup.rs"]
mod runner_probe_cleanup;
#[path = "runner_probe_lifecycle.rs"]
mod runner_probe_lifecycle;
#[path = "runner_validation_contract.rs"]
mod runner_validation_contract;
#[path = "signal_azlin_lister.rs"]
mod signal_azlin_lister;
#[path = "signal_chat_it.rs"]
mod signal_chat_it;
#[path = "signal_config_writer.rs"]
mod signal_config_writer;
#[path = "signal_daemon_strategy.rs"]
mod signal_daemon_strategy;
#[path = "signal_distribute_state.rs"]
mod signal_distribute_state;
#[path = "signal_endpoint_precedence.rs"]
mod signal_endpoint_precedence;
#[path = "signal_endpoint_validator_parity.rs"]
mod signal_endpoint_validator_parity;
#[path = "signal_error_taxonomy.rs"]
mod signal_error_taxonomy;
#[path = "signal_identity_mode.rs"]
mod signal_identity_mode;
#[path = "signal_render.rs"]
mod signal_render;
#[path = "signal_seams_injection.rs"]
mod signal_seams_injection;
#[path = "signal_security.rs"]
mod signal_security;
#[path = "signal_setup_idempotency.rs"]
mod signal_setup_idempotency;
#[path = "signal_validator_parity.rs"]
mod signal_validator_parity;
#[path = "spec_conformance.rs"]
mod spec_conformance;
#[path = "system_prompt_append_fragment.rs"]
mod system_prompt_append_fragment;

#[path = "issue_2182_binary_isolation.rs"]
mod issue_2182_binary_isolation;

#[path = "issue_2279_doctor.rs"]
mod issue_2279_doctor;

#[path = "issue_2297_codex_installation.rs"]
mod issue_2297_codex_installation;

#[path = "issue_2519_crusty_step05_worktree.rs"]
mod issue_2519_crusty_step05_worktree;

#[path = "issue_2552_build_preflight_decision.rs"]
mod issue_2552_build_preflight_decision;

// Issue #1619 (TDD): per-step model tiers reach the harness.
// `issue_1619_tier_propagation` exercises the real chain through an
// argv-recording fake harness: tier resolution per harness, the fall-back,
// both overrides, Codex reasoning effort and the measurement record.
// `issue_1619_tier_argv_safety` pins that rewriting `--model` disturbs
// nothing else on the command line.
#[path = "issue_1619_tier_argv_safety.rs"]
mod issue_1619_tier_argv_safety;
#[path = "issue_1619_tier_propagation.rs"]
mod issue_1619_tier_propagation;
// `issue_1619_step_tier_diagnostics` pins that what `[step_tiers]` could not
// act on reaches the operator: the recipe-run process performs no launch of
// its own, so a line it does not print is a line nobody sees.
// `issue_1619_real_runner_step_tier` runs fixture recipes through the pinned
// runner: a `[step_tiers]` override, and a declared tier on Claude, Codex
// and Copilot.
#[path = "issue_1619_real_runner_step_tier.rs"]
mod issue_1619_real_runner_step_tier;
#[path = "issue_1619_step_tier_diagnostics.rs"]
mod issue_1619_step_tier_diagnostics;
// Issue #3819: a recipe agent step runs on gemini through the pinned runner.
#[path = "issue_3819_real_runner_gemini_step.rs"]
mod issue_3819_real_runner_gemini_step;
// Issue #3819: a short-lived Gemini stop is started again by `amplihack
// gemini`; a stop that lifts in hours is not.
#[path = "issue_3819_gemini_short_stop_relaunch.rs"]
mod issue_3819_gemini_short_stop_relaunch;
// Issue #3827: a goal-loop limit wait on agy ends at the stated reset and
// never watches agy's sign-in.
#[path = "issue_3827_agy_limit_wait.rs"]
mod issue_3827_agy_limit_wait;
// Issue #3827: a recipe agent step runs on agy through the pinned runner.
#[path = "issue_3827_real_runner_agy_step.rs"]
mod issue_3827_real_runner_agy_step;
// `issue_3647_step_tiers_env` pins that AMPLIHACK_STEP_TIERS sets one run's
// step tiers over the tier file's `[step_tiers]`, entry by entry.
#[path = "issue_3647_step_tiers_env.rs"]
mod issue_3647_step_tiers_env;
// `issue_3652_step_env_and_id` runs a fixture recipe through the pinned
// runner: each agent launch carries its step id, and a step's `env` entry
// reaches that step's agent alone.
#[path = "issue_3652_step_env_and_id.rs"]
mod issue_3652_step_env_and_id;
// `issue_3652_shipped_recipes_parse` runs the pinned runner binary with
// `--validate-only` on every recipe in `amplifier-bundle/recipes`, and
// checks that every agent step in those recipes has a prompt.
#[path = "issue_3652_shipped_recipes_parse.rs"]
mod issue_3652_shipped_recipes_parse;
// `issue_1619_operator_default_model` pins the condition in the #1619 issue
// comment of 16 November: an operator's own AMPLIHACK_DEFAULT_MODEL still
// chooses the Claude column's model with the tier table in place, and never
// reaches a Codex or Copilot step. `issue_1619_effort_ceiling` pins that a
// declared per-column ceiling steps a raised effort down rather than failing.
#[path = "issue_1619_effort_ceiling.rs"]
mod issue_1619_effort_ceiling;
#[path = "issue_1619_operator_default_model.rs"]
mod issue_1619_operator_default_model;
// Issue #2804: a recipe agent step keeps its tier's model with
// AMPLIHACK_DEFAULT_MODEL inherited, and the run summary says which setting
// chose a forced launch's model.
#[path = "issue_2804_inherited_default_model.rs"]
mod issue_2804_inherited_default_model;
// Issue #2916: a tier's reasoning effort reaches Claude Code as `--effort`.
#[path = "issue_2916_claude_effort.rs"]
mod issue_2916_claude_effort;

// Issue #1619: a step whose shell body was extracted into
// amplifier-bundle/tools/ for the brick budget still has to be readable by
// the tests that assert on it. One copy follows the call-out.
#[path = "../../../tests/integration/recipe_step_body.rs"]
mod recipe_step_body;
// Issues #2738/#2808: tracing and private execution clones are gone.
// `issue_2738_support` holds the fixture the stub-runner tests share;
// `issue_2738_no_ptrace` drives the pinned runner and has none.
#[path = "issue_2738_drive_shaped_layout.rs"]
mod issue_2738_drive_shaped_layout;
#[path = "issue_2738_git_outside_repo.rs"]
mod issue_2738_git_outside_repo;
#[path = "issue_2738_no_ptrace.rs"]
mod issue_2738_no_ptrace;
#[path = "issue_2738_run_status.rs"]
mod issue_2738_run_status;
#[path = "issue_2738_support.rs"]
mod issue_2738_support;

// Issue #2756: a step reads the user's own global and system Git
// configuration again, while #2096's repository-routing protection stays.
#[path = "issue_2756_user_git_config.rs"]
mod issue_2756_user_git_config;

// Issue #2886: a run removes its own build output when it ends. No platform
// gate: the behaviour needs no `/proc`.
#[path = "issue_2886_build_output_cleanup.rs"]
mod issue_2886_build_output_cleanup;

// Issue #3491: Cargo target folders inside a run's own folder, at run end
// and in the cleanup sweep. Same fixture as #2886.
#[path = "issue_3491_run_folder_build_output.rs"]
mod issue_3491_run_folder_build_output;

// Issue #3263: a claimed Cargo output folder that stayed empty because the run
// never built with Cargo is removed when the run ends.
#[path = "issue_3263_empty_claimed_target.rs"]
mod issue_3263_empty_claimed_target;
#[path = "issue_3286_untrusted_bundle_marker.rs"]
mod issue_3286_untrusted_bundle_marker;

// Issue #2769: the #2663 outcome rule is the top-level drive's, not every
// `autodrive-*` sub-recipe's.
#[path = "issue_2769_autodrive_outcome_scope.rs"]
mod issue_2769_autodrive_outcome_scope;

// Issue #2885: a macOS profile signed in through the login Keychain has no
// login file; the guard asks the Keychain (a fake `security`, never the real
// one) instead of refusing it.
#[path = "profile_issue_2885.rs"]
mod profile_issue_2885;

// The asset and runtime-artifact resolution tests clear AMPLIHACK_BUNDLE_ROOT
// themselves; this module re-runs them with a decoy bundle selected.
#[path = "../../../tests/support/bundle_root_decoy.rs"]
mod bundle_root_decoy;
#[path = "resolution_tests_with_decoy_bundle.rs"]
mod resolution_tests_with_decoy_bundle;

// Issue #3694: memory status and memory compact on the graph store.
#[path = "issue_3694_memory_status.rs"]
mod issue_3694_memory_status;

// Issue #3722: memory status and memory compact through a symbolic link.
#[path = "issue_3722_memory_through_link.rs"]
mod issue_3722_memory_through_link;

// Issue #3754: a swap of the shared login ends a step's limit wait, and a
// swap onto a full login starts that login's own wait.
#[path = "issue_3754_swap_ends_wait.rs"]
mod issue_3754_swap_ends_wait;

// Issue #3757: a full login's wait that reaches the deadline it kept from
// the wait it replaced ends `inherited deadline`, not `reset reached`.
#[path = "issue_3757_inherited_deadline.rs"]
mod issue_3757_inherited_deadline;

// Issue #3769: a credit login with a running session gets the default
// pointer from `profile switch`, and no login moves.
#[path = "issue_3769_credit_switch.rs"]
mod issue_3769_credit_switch;

// Issue #4219: a turned-away launch ends with exit status 83 and one reason
// line.
#[path = "issue_4219_turned_away.rs"]
mod issue_4219_turned_away;

// Issue #3988: the credit link's steps stopped at each abort point, then
// settled by the next rotate run.
#[path = "issue_3988_link_recovery.rs"]
mod issue_3988_link_recovery;

// Issue #3817: a spend-limit stop on one model, on a plan login, is recorded
// as a limit on that model and writes no block.
#[path = "issue_3817_spend_model_limit.rs"]
mod issue_3817_spend_model_limit;

// Issue #3860: a spent live login moves to the login above the week ceiling
// with session room and the most room, before a credit login, when no plan
// login under the ceiling has session room.
#[path = "issue_3860_above_ceiling.rs"]
mod issue_3860_above_ceiling;

// Issue #3914: a recipe run's runner capability probe waits until the run is
// stopped, never for a fixed time, so a loaded host cannot fail a turn run.
#[path = "issue_3914_runner_probe.rs"]
mod issue_3914_runner_probe;

// Issue #4218: the step fields of the pinned recipe runner.
#[path = "issue_4218_runner_step_fields.rs"]
mod issue_4218_runner_step_fields;
