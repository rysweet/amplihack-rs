//! Issue #3871: `AMPLIHACK_BUILD_TARGET_ROOT` names the folder under which
//! `git-hook-cargo.sh` creates build folders. A usable value wins over the
//! work root and the cache folder; an unusable one falls back to the usual
//! choice with exactly one extra line on stderr; an empty one is unset.
//!
//! No test pins the wording of that line, only that there is one.

use super::fixture::*;
use super::scripts::hook_target;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Output;

const SETTING: &str = "AMPLIHACK_BUILD_TARGET_ROOT";

fn stderr_lines(out: &Output) -> usize {
    String::from_utf8_lossy(&out.stderr).lines().count()
}

/// Every entry directly inside `dir`, or none when it does not exist.
fn entries(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(dir)
        .map(|rd| rd.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    found.sort();
    found
}

#[test]
fn a_private_build_target_root_takes_precedence_over_the_work_root() {
    let fx = Fx::new();
    let builds = fx.root.join("builds");
    mkdir_0700(&builds);
    let targets_before = entries(&fx.work.join("targets"));
    let cache_before = entries(&fx.home.join(".cache/amplihack"));

    let (target, out) = hook_target(
        &fx,
        &[("AMPLIHACK_WORK_ROOT", &fx.work), (SETTING, &builds)],
        &[],
    );

    assert_eq!(
        target.parent(),
        Some(builds.as_path()),
        "{}",
        describe(&out)
    );
    assert_eq!(
        target.file_name().unwrap().to_string_lossy(),
        hook_target_name(&fx.repo)
    );
    assert_eq!(entries(&fx.work.join("targets")), targets_before);
    assert_eq!(entries(&fx.home.join(".cache/amplihack")), cache_before);
    assert_eq!(
        mode_of(&builds),
        0o700,
        "the setting's folder is not changed"
    );
}

#[test]
fn an_unusable_build_target_root_falls_back_with_one_line() {
    let fx = Fx::new();
    let private = fx.root.join("private");
    mkdir_0700(&private);
    let link = fx.root.join("link-to-private");
    std::os::unix::fs::symlink(&private, &link).unwrap();
    let group_writable = fx.root.join("group-writable");
    fs::create_dir_all(&group_writable).unwrap();
    fs::set_permissions(&group_writable, fs::Permissions::from_mode(0o770)).unwrap();
    let world_writable = fx.root.join("world-writable");
    fs::create_dir_all(&world_writable).unwrap();
    fs::set_permissions(&world_writable, fs::Permissions::from_mode(0o777)).unwrap();
    let missing = fx.root.join("missing");

    let values = [
        missing.display().to_string(),
        "relative/builds".to_string(),
        link.display().to_string(),
        group_writable.display().to_string(),
        world_writable.display().to_string(),
    ];
    for work in [None, Some(fx.work.as_path())] {
        let vars: Vec<(&str, &Path)> = work
            .map(|w| ("AMPLIHACK_WORK_ROOT", w))
            .into_iter()
            .collect();
        let (usual, usual_out) = hook_target(&fx, &vars, &[]);
        for value in &values {
            let (target, out) = hook_target(&fx, &vars, &[(SETTING, value)]);
            assert_eq!(
                target.parent(),
                usual.parent(),
                "{value} with work root {work:?}: {}",
                describe(&out)
            );
            assert_eq!(
                stderr_lines(&out),
                stderr_lines(&usual_out) + 1,
                "{value} with work root {work:?}: {}",
                describe(&out)
            );
        }
    }
    assert!(
        !missing.exists(),
        "the hook never creates the setting's folder"
    );
    assert!(!fx.repo.join("relative").exists());
    for dir in [&private, &group_writable, &world_writable] {
        assert!(entries(dir).is_empty(), "nothing is made in {dir:?}");
    }
}

#[test]
fn an_empty_build_target_root_is_the_same_as_unset() {
    let fx = Fx::new();
    for work in [None, Some(fx.work.as_path())] {
        let vars: Vec<(&str, &Path)> = work
            .map(|w| ("AMPLIHACK_WORK_ROOT", w))
            .into_iter()
            .collect();
        let (unset, unset_out) = hook_target(&fx, &vars, &[]);
        let (empty, empty_out) = hook_target(&fx, &vars, &[(SETTING, "")]);
        assert_eq!(empty, unset);
        assert_eq!(stderr_lines(&empty_out), stderr_lines(&unset_out));
    }
}
