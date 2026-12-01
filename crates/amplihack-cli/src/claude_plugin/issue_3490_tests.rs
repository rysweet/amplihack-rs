//! Issue #3490: an upgraded installation kept offering commands a release had
//! stopped shipping.
//!
//! An earlier release mirrored the staged `commands/amplihack/` folder into
//! the plugin wrapper at `~/.claude/skills/amplihack/commands`. Claude Code
//! read that folder as a second source of `amplihack:` commands, beside
//! `~/.claude/commands/amplihack/` (#1344). The staged folder is never
//! removed on upgrade, so the mirror stayed live, with commands such as
//! `amplihack:xpia` that #3436 removed from the bundle. A fresh install has no
//! `commands` entry in the wrapper. These tests put an upgraded home in the
//! earlier state and check that a publish brings the wrapper in line with a
//! fresh install, and that a wrapper amplihack cannot vouch for is left alone.
//!
//! Every test runs with `HOME` set to a temporary directory.

use super::tests::{isolated_home, write_legacy_plugin_wrapper};
use super::*;

/// The commands #3436 removed from the bundle.
pub(crate) const REMOVED_COMMANDS: &[&str] =
    &["xpia", "transcripts", "ingest-code", "knowledge-builder"];

/// Staged framework as an earlier release left it: the current assets plus
/// the 18 command files that release staged under `commands/amplihack/`.
fn stage_upgraded_framework(home: &Path, with_stale_commands: bool) -> PathBuf {
    let staged = home.join(".amplihack/.claude");
    let files = [
        "skills/dev-orchestrator/SKILL.md",
        "agents/amplihack/core/architect.md",
        "context/PHILOSOPHY.md",
        "workflow/DEFAULT_WORKFLOW.md",
    ];
    for relative in files {
        let path = staged.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, format!("{relative}\n")).unwrap();
    }
    if with_stale_commands {
        let commands = staged.join("commands/amplihack");
        fs::create_dir_all(&commands).unwrap();
        let current = (1..=14).map(|n| format!("current-{n:02}"));
        for name in current.chain(REMOVED_COMMANDS.iter().map(|name| (*name).to_owned())) {
            fs::write(commands.join(format!("{name}.md")), format!("# /{name}\n")).unwrap();
        }
        assert_eq!(fs::read_dir(&commands).unwrap().count(), 18);
    }
    staged
}

/// Put a `commands` mirror into a hash-verified wrapper and record the new
/// digest, as the earlier release's publisher did. Shared with the
/// install-level test.
pub(crate) fn plant_verified_commands_mirror(staged: &Path, plugin_dir: &Path) {
    let source = resolve_asset_source(staged, "commands");
    let target = plugin_dir.join("commands");
    if try_symlink(&source, &target).is_err() {
        copy_dir_recursive(&source, &target).unwrap();
    }
    let ownership_path = skill_ownership_manifest_path(staged);
    let mut ownership = read_skill_ownership_manifest(&ownership_path).unwrap();
    ownership.plugin = Some(OwnedDestination {
        name: PLUGIN_NAME.to_owned(),
        content_sha256: hash_directory_tree(plugin_dir).unwrap(),
    });
    write_skill_ownership_manifest(&ownership_path, &ownership).unwrap();
}

fn top_level(plugin_dir: &Path) -> BTreeSet<String> {
    fs::read_dir(plugin_dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect()
}

fn staged_command_names(staged: &Path) -> BTreeSet<String> {
    fs::read_dir(staged.join("commands/amplihack"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect()
}

/// The wrapper a fresh install writes, from a staged framework that never
/// had commands, in a second temporary home.
fn fresh_install_layout() -> BTreeSet<String> {
    let fresh = tempfile::tempdir().unwrap();
    let _home = crate::test_support::HomeGuard::set(fresh.path());
    stage_upgraded_framework(fresh.path(), false);
    let registration = ensure_claude_plugin_with_selection(&tests::all_lists()).unwrap();
    assert_eq!(registration.warning(), None);
    top_level(&fresh.path().join(".claude/skills/amplihack"))
}

fn assert_stale_commands_removed(
    registration: &PluginRegistration,
    staged: &Path,
    plugin_dir: &Path,
    staged_before: &BTreeSet<String>,
) {
    assert_eq!(registration.warning(), None, "{registration:?}");
    assert!(
        plugin_dir.join("commands").symlink_metadata().is_err(),
        "the plugin wrapper must not keep a commands folder: {:?}",
        top_level(plugin_dir)
    );
    assert!(
        registration.removed_assets.contains("commands"),
        "the removal must be reported: {registration:?}"
    );
    for name in REMOVED_COMMANDS {
        assert!(!plugin_dir.join(format!("commands/{name}.md")).exists());
    }
    assert_eq!(
        &staged_command_names(staged),
        staged_before,
        "the staged framework is not this fix's to change"
    );
}

#[test]
fn upgraded_verified_wrapper_drops_its_commands_mirror() {
    let (_lock, temp, _home) = isolated_home();
    let staged = stage_upgraded_framework(temp.path(), true);
    let plugin_dir = temp.path().join(".claude/skills/amplihack");
    ensure_full_list_plugin_for_tests();
    if plugin_dir.join("commands").symlink_metadata().is_err() {
        plant_verified_commands_mirror(&staged, &plugin_dir);
    }
    assert!(plugin_dir.join("commands/xpia.md").is_file());
    let staged_before = staged_command_names(&staged);

    let registration = ensure_full_list_plugin_for_tests();

    assert_stale_commands_removed(&registration, &staged, &plugin_dir, &staged_before);
    let upgraded = top_level(&plugin_dir);
    assert_eq!(upgraded, fresh_install_layout());

    let again = ensure_full_list_plugin_for_tests();
    assert_eq!(again.warning(), None, "the wrapper must have been rehashed");
    assert!(again.removed_assets.is_empty(), "{again:?}");
    assert_eq!(top_level(&plugin_dir), upgraded);
}

#[test]
fn adopted_legacy_wrapper_drops_its_commands_mirror() {
    let (_lock, temp, _home) = isolated_home();
    let staged = stage_upgraded_framework(temp.path(), true);
    let plugin_dir = temp.path().join(".claude/skills/amplihack");
    write_legacy_plugin_wrapper(&staged, &plugin_dir);
    assert!(plugin_dir.join("commands/xpia.md").is_file());
    let staged_before = staged_command_names(&staged);

    let registration = ensure_full_list_plugin_for_tests();

    assert_stale_commands_removed(&registration, &staged, &plugin_dir, &staged_before);
    assert_eq!(top_level(&plugin_dir), fresh_install_layout());
    let again = ensure_full_list_plugin_for_tests();
    assert_eq!(again.warning(), None);
    assert!(again.removed_assets.is_empty(), "{again:?}");
}

#[test]
fn changed_wrapper_keeps_its_commands_and_names_the_wrapper() {
    let (_lock, temp, _home) = isolated_home();
    let staged = stage_upgraded_framework(temp.path(), true);
    let plugin_dir = temp.path().join(".claude/skills/amplihack");
    ensure_full_list_plugin_for_tests();
    if plugin_dir.join("commands").symlink_metadata().is_err() {
        plant_verified_commands_mirror(&staged, &plugin_dir);
    }
    fs::write(plugin_dir.join("notes.md"), "the user's own\n").unwrap();

    let registration = ensure_full_list_plugin_for_tests();

    let error = registration.wrapper_error.as_deref().unwrap_or_default();
    assert!(
        error.contains(".claude/skills/amplihack"),
        "the warning must name the wrapper: {registration:?}"
    );
    assert!(registration.removed_assets.is_empty());
    assert!(plugin_dir.join("commands/xpia.md").is_file());
    assert_eq!(
        fs::read_to_string(plugin_dir.join("notes.md")).unwrap(),
        "the user's own\n"
    );
    assert!(registration.published.contains("dev-orchestrator"));
}

fn ensure_full_list_plugin_for_tests() -> PluginRegistration {
    ensure_claude_plugin_with_selection(&tests::all_lists()).unwrap()
}
