//! The asset and runtime-artifact resolution tests in this binary clear
//! `AMPLIHACK_BUNDLE_ROOT` themselves, so they pass inside a recipe run that
//! selects another bundle. This test re-runs each one with a decoy selected.

use crate::bundle_root_decoy::assert_tests_pass_with_decoy_bundle;

#[test]
fn resolution_tests_pass_with_a_decoy_bundle_selected() {
    assert_tests_pass_with_decoy_bundle(
        None,
        &[
            "issue_634_asset_resolution_parity::issue_634_named_assets_resolve_to_expected_runtime_paths",
            "issue_634_asset_resolution_parity::issue_634_legacy_runtime_assets_module_matches_named_asset_contract",
            "issue_634_asset_resolution_parity::issue_634_resolve_bundle_asset_cli_accepts_all_parity_asset_names",
            "issue_634_asset_resolution_parity::issue_634_helper_path_does_not_resolve_to_removed_python_helper",
            "issue_817_runtime_artifact_resolution::checkpoint_resolves_runtime_helper_from_amplihack_home_when_repo_has_no_bundle",
            "issue_817_runtime_artifact_resolution::checkpoint_prefers_amplihack_home_over_installed_fallback",
            "issue_817_runtime_artifact_resolution::checkpoint_prefers_copilot_bundle_over_amplihack_bundle",
            "issue_1552_investigation_report_written::recipe_runner_exports_context_and_executes_shipped_report_step",
            "issue_1570_recipe_context_file::recipe_runner_delivers_200k_value_to_bash_step",
        ],
    );
}
