//! Issue #1526 — a source build of a release tag must report that release.
//!
//! The Auto Release `release` job runs `scripts/stamp-release-version.sh X`
//! on the released `main` SHA, commits the manifests as
//! `chore(release): stamp vX` and tags that child commit, so
//! `cargo install --git … --tag vX` reports X. Nothing is pushed to `main`.

#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const MANIFESTS: [&str; 3] = ["Cargo.toml", "Cargo.lock", "package.json"];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A temp directory holding copies of the real workspace manifests.
fn manifests_copy() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for name in MANIFESTS {
        fs::copy(repo_root().join(name), dir.path().join(name)).unwrap();
    }
    dir
}

fn stamp(dir: &Path, args: &[&str]) -> Output {
    Command::new("sh")
        .arg(repo_root().join("scripts/stamp-release-version.sh"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap()
}

fn read(dir: &Path, name: &str) -> String {
    fs::read_to_string(dir.join(name)).unwrap()
}

#[test]
fn stamps_workspace_members_and_leaves_registry_crates_alone() {
    let dir = manifests_copy();
    let out = stamp(dir.path(), &["9999.0.7"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let toml = read(dir.path(), "Cargo.toml");
    assert!(toml.contains("[workspace.package]\nversion = \"9999.0.7\"\n"));
    assert!(read(dir.path(), "package.json").contains("\n  \"version\": \"9999.0.7\","));

    let lock = read(dir.path(), "Cargo.lock");
    let original = fs::read_to_string(repo_root().join("Cargo.lock")).unwrap();
    for block in lock.split("[[package]]").skip(1) {
        let stamped = block.contains("\nversion = \"9999.0.7\"\n");
        let is_member = !block.contains("\nsource = ");
        assert_eq!(stamped, is_member, "wrong Cargo.lock stamp:{block}");
    }
    assert_eq!(lock.lines().count(), original.lines().count());

    let again = stamp(dir.path(), &["9999.0.7"]);
    assert!(again.status.success());
    assert_eq!(
        read(dir.path(), "Cargo.lock"),
        lock,
        "a second run is a no-op"
    );
}

#[test]
fn bad_arguments_are_usage_errors_and_write_nothing() {
    let dir = manifests_copy();
    let before: Vec<String> = MANIFESTS.iter().map(|n| read(dir.path(), n)).collect();
    for bad in [
        "1.2",
        "01.2.3",
        "v1.2.3",
        "1.2.3-rc.1",
        "1.2.3; rm -rf /",
        "$(id)",
        "1.2.3\n1.2.4",
    ] {
        let out = stamp(dir.path(), &[bad]);
        assert_eq!(out.status.code(), Some(2), "argument {bad:?}");
    }
    assert_eq!(stamp(dir.path(), &[]).status.code(), Some(2));
    let after: Vec<String> = MANIFESTS.iter().map(|n| read(dir.path(), n)).collect();
    assert_eq!(before, after);
}

#[test]
fn release_job_stamps_before_tagging_and_pushes_only_the_tag() {
    let yml = fs::read_to_string(repo_root().join(".github/workflows/release.yml")).unwrap();
    let stamp_at = yml
        .find("scripts/stamp-release-version.sh \"${VERSION}\"")
        .expect("release.yml must run the stamp script");
    let tag_at = yml
        .find("git tag -a \"${TAG}\"")
        .expect("release.yml must tag");
    assert!(
        stamp_at < tag_at,
        "the manifests must be stamped before tagging"
    );
    assert!(yml.contains("git push origin \"refs/tags/${TAG}\"\n"));
    assert!(!yml.contains("git push origin main") && !yml.contains("--force"));
    assert!(
        !yml.contains("|| true\n          git push"),
        "a failed tag push must fail the job"
    );
}

#[test]
fn release_notes_identify_the_build_checkout_when_the_tag_is_a_child() {
    let workflow: serde_yaml::Value =
        serde_yaml::from_str(&read(&repo_root(), ".github/workflows/release.yml")).unwrap();
    let build = "1111111111111111111111111111111111111111";
    let stamp = "2222222222222222222222222222222222222222";
    let render_input = |job: &str, action: &str, input: &str| {
        let steps = workflow["jobs"][job]["steps"].as_sequence().unwrap();
        let step = steps
            .iter()
            .find(|step| {
                step["uses"]
                    .as_str()
                    .is_some_and(|name| name.starts_with(action))
            })
            .unwrap();
        step["with"][input]
            .as_str()
            .unwrap()
            .replace("${{ needs.version-bump.outputs.sha }}", build)
            .replace("${{ github.sha }}", stamp)
    };
    let checkout = render_input("build", "actions/checkout@", "ref");
    let notes = render_input("release", "softprops/action-gh-release@", "body");
    assert_eq!(checkout, build);
    assert!(
        notes.contains(&checkout),
        "release notes omit the build SHA"
    );
}

/// #1526's repair path must stay reachable from a re-run.
///
/// `Push tag` succeeding and `Create GitHub Release` then failing is the one
/// failure #1356's ordering cannot prevent: a public tag is left with no
/// release behind it. The designed repair is a re-run — `version-bump` finds
/// the existing tag, re-emits that version instead of minting a new one, and
/// the `release` job takes its `steps.existing.outputs.exists` path and
/// attaches the assets to the tag already pushed.
///
/// A re-run reuses the original run's `GITHUB_SHA`, so by the time a human
/// notices, `main` has moved past that commit. If the tip-of-`main`
/// supersession comparison (#2740) ran first it would `exit 0` before the tag
/// was ever read, leaving the stranded tag unrepairable from every path — a
/// dispatch carries the current tip, not the stranded commit. So the
/// already-released short-circuit must come first.
///
/// Ordering it first is safe in both directions: it mints no version number,
/// so it cannot publish an older tree under a higher one, and `make_latest` is
/// gated on tip-ness so a repair cannot drag `latest` backwards.
#[test]
fn already_released_short_circuit_precedes_the_tip_comparison() {
    let yml = fs::read_to_string(repo_root().join(".github/workflows/release.yml")).unwrap();

    let tip_read = yml
        .find("MAIN_TIP=$(git rev-parse")
        .expect("version-bump must read the current tip of main");
    let short_circuit = yml
        .find("EXISTING=$(git tag --points-at HEAD")
        .expect("version-bump must look for an existing tag on HEAD");
    let comparison = yml
        .find(r#"if [ "${MAIN_TIP}" != "${HEAD_SHA}" ]; then"#)
        .expect("version-bump must compare the released commit against main's tip");

    let assignment = yml
        .find("MAKE_LATEST=true")
        .expect("version-bump must decide who may claim `latest`");

    assert!(
        tip_read < assignment && assignment < short_circuit,
        "MAKE_LATEST must be computed after the tip is read and before the \
         short-circuit that emits it, or the step dies under `set -u`"
    );
    assert!(
        short_circuit < comparison,
        "the already-released short-circuit must precede the tip-of-main comparison, \
         or a re-run cannot repair a tag whose release failed to publish (#1526)"
    );

    // The repair path reaches `release` with a commit main has moved past, so
    // `latest` must not be asserted unconditionally.
    for literal in [
        r#"make_latest: "true""#,
        r#"make_latest: 'true'"#,
        "make_latest: true",
    ] {
        assert!(
            !yml.contains(literal),
            "make_latest must be gated on tip-ness, not hard-coded as {literal}: a \
             repair re-run publishes a commit main has moved past and must not \
             claim `latest`"
        );
    }

    // `false` is an assertion, and the action sends it on the release *update*
    // path too: re-running a release that already published would ask GitHub to
    // un-designate a release that is currently `latest`, moving the pointer
    // backwards. `legacy` asserts nothing and lets GitHub re-elect by date and
    // semantic version.
    assert!(
        !yml.contains("MAKE_LATEST=false"),
        "the off-tip value must be `legacy`, not `false`: `false` demotes a \
         release that is currently `latest` when a completed release is re-run"
    );
    assert!(
        yml.contains("MAKE_LATEST=legacy"),
        "the off-tip value must be `legacy` so GitHub re-elects `latest` itself"
    );

    // Two separate wiring points. Dropping either leaves make_latest empty,
    // which the action drops from the request, and the API then defaults to
    // `true` — the unsafe answer, reached silently.
    assert!(
        yml.contains("make_latest: ${{ steps.bump.outputs.make_latest }}"),
        "`version-bump` must expose make_latest as a job output"
    );
    assert!(
        yml.contains("make_latest: ${{ needs.version-bump.outputs.make_latest }}"),
        "the `release` job must take make_latest from version-bump"
    );
    assert_eq!(
        yml.matches(r#"echo "make_latest=${MAKE_LATEST}" >> "$GITHUB_OUTPUT""#)
            .count(),
        2,
        "both of version-bump's publishing exits must emit make_latest, or the \
         `release` job receives an empty value and the API defaults to `true`"
    );
}
