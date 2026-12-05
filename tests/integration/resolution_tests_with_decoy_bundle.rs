//! The workflow shell tests in this binary that point `AMPLIHACK_HOME` at the
//! checkout clear `AMPLIHACK_BUNDLE_ROOT` for the shell they start, so they
//! pass inside a recipe run that selects another bundle. This test re-runs
//! each one with a decoy selected.

use crate::bundle_root_decoy::assert_tests_pass_with_decoy_bundle;

#[test]
fn resolution_tests_pass_with_a_decoy_bundle_selected() {
    assert_tests_pass_with_decoy_bundle(
        None,
        &[
            "default_workflow_terminal_state::a_closed_unmerged_pr_with_failing_checks_is_still_failed_closed_unmerged",
            "default_workflow_terminal_state::failing_checks_continue_to_ci_repair",
            "default_workflow_terminal_state::terminal_state_accepts_a_tracking_ref_that_moved_forward_through_several_pushes",
            "default_workflow_terminal_state::terminal_state_accepts_named_open_pr_behind_local_head",
            "default_workflow_terminal_state::terminal_state_accepts_open_pr_behind_local_head_in_discovery_mode",
            "default_workflow_terminal_state::terminal_state_allows_git_only_no_diff_when_no_pr_dependency_exists",
            "default_workflow_terminal_state::terminal_state_continues_for_dirty_target_worktree_without_terminal_success",
            "default_workflow_terminal_state::terminal_state_fails_closed_when_required_pr_metadata_is_unavailable",
            "default_workflow_terminal_state::terminal_state_fails_when_repo_checkout_is_not_requested_branch",
            "default_workflow_terminal_state::terminal_state_ignores_failing_checks_on_a_head_behind_local_head",
            "default_workflow_terminal_state::terminal_state_keeps_meaningful_diff_active_on_non_github_remote_without_metadata",
            "default_workflow_terminal_state::terminal_state_rejects_closed_unmerged_pr_with_meaningful_diff",
            "default_workflow_terminal_state::terminal_state_rejects_cross_repo_pr_url",
            "default_workflow_terminal_state::terminal_state_rejects_stale_pr_head_sha",
            "default_workflow_terminal_state::terminal_state_scopes_current_work_pr_despite_local_tracking_issue_number",
            "default_workflow_terminal_state::terminal_state_skips_github_pr_list_for_https_azure_remote",
            "default_workflow_terminal_state::terminal_state_skips_github_pr_list_for_ssh_azure_remote",
            "default_workflow_terminal_state::terminal_state_skips_github_pr_list_for_unknown_remote",
            "default_workflow_terminal_state::terminal_state_still_discovers_branch_prs_for_github_remote",
            "default_workflow_terminal_state::terminal_state_still_rejects_a_remote_rewound_behind_what_was_pushed",
            "default_workflow_terminal_state::terminal_state_still_rejects_a_rewind_that_was_already_fetched",
            "default_workflow_terminal_state::terminal_state_still_rejects_merged_pr_behind_local_head",
            "default_workflow_terminal_state::terminal_state_still_rejects_open_pr_whose_head_diverged",
            "default_workflow_terminal_state::terminal_state_treats_merged_pr_as_success_even_with_historical_failing_checks",
            "default_workflow_terminal_state::terminal_state_uses_worktree_checkout_for_meaningful_diff",
            "issue_2538_terminal_state_cross_repo::terminal_state_accepts_exact_false",
            "issue_2538_terminal_state_cross_repo::terminal_state_refuses_every_value_but_exact_false",
            "workflow_prep_git_recovery::worktree_setup_treats_fetch_failure_as_recoverable_after_repo_validation",
        ],
    );
}
