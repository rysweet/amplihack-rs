//! Regression + validation guard for the `agentic-workflow-first` skill: it must
//! remain present and valid in the bundled skill corpus so Copilot CLI keeps
//! listing it and surfacing it on design / "how should I build this" questions.
//!
//! # Background
//!
//! `agentic-workflow-first` is an overwhelmingly-markdown skill that teaches the
//! ordered decision procedure for classifying each step of new work as agentic
//! (judgment → prompt), tool (side-effect → bash), or thin rail (glue → code).
//! Because the skills directory is the single source of truth for Copilot
//! discovery (#865), a skill silently vanishes from the list if its definition
//! is removed, renamed, has frontmatter that does not start at byte 0, carries a
//! non-string scalar field (#890), or has a `name` that no longer matches its
//! directory (#860).
//!
//! This guard fails loudly the moment any of those failure modes appears.
//!
//! # Read-only invariant
//!
//! This test only reads the bundled source files. It never writes or stages.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde_yaml::Value;

use crate::support::exec_stub::write_executable;

const SKILL_NAME: &str = "agentic-workflow-first";

/// Walk up from the crate manifest dir until we find the workspace root
/// (the directory that owns both `amplifier-bundle/` and `Cargo.toml`).
fn workspace_root() -> &'static Path {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        let mut cur = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        loop {
            if cur.join("amplifier-bundle").is_dir() && cur.join("Cargo.toml").is_file() {
                return cur;
            }
            assert!(
                cur.pop(),
                "walked above filesystem root looking for workspace root"
            );
        }
    })
    .as_path()
}

fn skill_dir() -> PathBuf {
    workspace_root().join(format!("amplifier-bundle/skills/{SKILL_NAME}"))
}

fn skill_md() -> PathBuf {
    skill_dir().join("SKILL.md")
}

/// Extract the YAML frontmatter block (between the opening `---\n` at byte 0 and
/// the next `\n---`). Returns `None` when frontmatter is absent.
fn extract_frontmatter(content: &str) -> Option<&str> {
    let after_open = content.strip_prefix("---\n")?;
    let close_idx = after_open.find("\n---")?;
    Some(&after_open[..close_idx])
}

/// Parse `SKILL.md`, extract its YAML frontmatter, and return the `name` field as
/// a `String`. Uses `serde_yaml` (like TC-AWF-03) so the name is read from parsed
/// YAML rather than by brittle line scanning, which would mishandle quoting,
/// inline comments, or block scalars.
fn frontmatter_name() -> String {
    let content = fs::read_to_string(skill_md()).expect("read agentic-workflow-first SKILL.md");
    let frontmatter = extract_frontmatter(&content).expect("SKILL.md must have YAML frontmatter");
    let mapping = match serde_yaml::from_str::<Value>(frontmatter) {
        Ok(Value::Mapping(map)) => map,
        Ok(other) => panic!("{SKILL_NAME} frontmatter must be a YAML mapping, found {other:?}"),
        Err(err) => panic!("{SKILL_NAME} frontmatter is not valid YAML: {err}"),
    };
    mapping
        .get("name")
        .and_then(Value::as_str)
        .expect("SKILL.md must declare a string `name` field")
        .to_string()
}

/// TC-AWF-01: The `agentic-workflow-first` skill directory and its canonical
/// `SKILL.md` entrypoint must exist. A missing/moved/renamed definition is the
/// most direct way the skill drops out of Copilot's list.
#[test]
fn tc_awf_01_skill_definition_exists() {
    let dir = skill_dir();
    assert!(
        dir.is_dir(),
        "{SKILL_NAME} skill directory is missing at {} — the skill will not be \
         staged to ~/.copilot/skills and disappears from Copilot CLI",
        dir.display()
    );

    let md = skill_md();
    assert!(
        md.is_file(),
        "{SKILL_NAME}/SKILL.md is missing at {} — Copilot skill discovery requires \
         a canonical uppercase SKILL.md entrypoint",
        md.display()
    );
}

/// TC-AWF-02: `SKILL.md` frontmatter must start at byte 0. A Markdown title or
/// comment before the opening `---` prevents Copilot from parsing the metadata
/// and silently hides the skill.
#[test]
fn tc_awf_02_frontmatter_starts_at_first_byte() {
    let content = fs::read_to_string(skill_md()).expect("read agentic-workflow-first SKILL.md");
    assert!(
        content.starts_with("---\n"),
        "{SKILL_NAME}/SKILL.md frontmatter must start at the first byte"
    );
}

/// TC-AWF-03: `SKILL.md` frontmatter must be valid YAML declaring a string
/// `name: agentic-workflow-first` and a non-empty string `description`.
/// Non-string scalar fields (list/map) are exactly what Copilot CLI rejects
/// (#890), and a wrong name breaks the directory/name match Copilot relies on.
#[test]
fn tc_awf_03_frontmatter_metadata_is_valid() {
    let content = fs::read_to_string(skill_md()).expect("read agentic-workflow-first SKILL.md");
    let frontmatter = extract_frontmatter(&content).expect("SKILL.md must have YAML frontmatter");

    let mapping = match serde_yaml::from_str::<Value>(frontmatter) {
        Ok(Value::Mapping(map)) => map,
        Ok(other) => panic!("{SKILL_NAME} frontmatter must be a YAML mapping, found {other:?}"),
        Err(err) => panic!("{SKILL_NAME} frontmatter is not valid YAML: {err}"),
    };

    let name = mapping
        .get("name")
        .expect("SKILL.md must declare a `name` field");
    assert_eq!(
        name.as_str(),
        Some(SKILL_NAME),
        "{SKILL_NAME}/SKILL.md `name` must be the string \"{SKILL_NAME}\" (must also \
         match the containing directory name for Copilot discovery)"
    );

    let description = mapping
        .get("description")
        .expect("SKILL.md must declare a `description` field");
    match description {
        Value::String(s) => assert!(
            !s.trim().is_empty(),
            "{SKILL_NAME}/SKILL.md `description` must be a non-empty string scalar"
        ),
        other => panic!(
            "{SKILL_NAME}/SKILL.md `description` must be a string scalar — Copilot CLI \
             rejects list/map scalar fields, found {other:?}"
        ),
    }
}

/// TC-AWF-04: The skill name must match its containing directory. Copilot stages
/// each skill into `~/.copilot/skills/<dir>/` and lists it under that directory;
/// a name/dir mismatch makes the listing inconsistent (#860).
#[test]
fn tc_awf_04_name_matches_directory() {
    let name = frontmatter_name();

    let dir_name = skill_dir()
        .file_name()
        .and_then(|n| n.to_str())
        .expect("skill directory has a name")
        .to_string();

    assert_eq!(
        name, dir_name,
        "{SKILL_NAME} skill `name` ({name}) must match its directory ({dir_name})"
    );
}

/// TC-AWF-05: The skill `name` must not contain the forbidden token "Bridge"
/// (case-insensitive) — an explicit naming constraint for this skill.
#[test]
fn tc_awf_05_name_has_no_forbidden_token() {
    let name = frontmatter_name();

    assert!(
        !name.to_lowercase().contains("bridge"),
        "{SKILL_NAME} skill `name` ({name}) must not contain the token \"Bridge\""
    );
}

/// The shell body of one bash step of `worked-example.md`, as a reader copies it.
fn example_step(id: &str) -> String {
    let doc = fs::read_to_string(skill_dir().join("worked-example.md")).expect("read example");
    let (_, step) = doc
        .split_once(&format!("- id: \"{id}\""))
        .expect("example step");
    let (_, block) = step.split_once("command: |\n").expect("command block");
    block
        .lines()
        .take_while(|line| line.is_empty() || line.starts_with("      "))
        .map(|line| format!("{}\n", line.get(6..).unwrap_or("")))
        .collect()
}

/// Run an example step with `gh` and `git` stubbed and no `jq` on `PATH`.
/// Returns the typed line it printed and the arguments `gh` was given.
fn run_step_without_jq(id: &str) -> (serde_json::Value, String) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    for sub in ["bin", "scripts"] {
        fs::create_dir(dir.join(sub)).expect("create stub dir");
    }
    let stubs = [
        (
            "bin/gh",
            "printf '%s\\n' \"$@\" >> \"$GH_ARGS\"\necho '[]'\n",
        ),
        ("bin/git", "echo 0123abc\n"),
        ("scripts/read_record.sh", "echo urgent\n"),
    ];
    for (name, body) in stubs {
        write_executable(&dir.join(name), format!("#!/bin/sh\n{body}"), 0o755);
    }
    let body = example_step(id)
        .replace("{{nonce}}", "nonce-4082")
        .replace("{{repo_path}}", &dir.display().to_string());
    let out = std::process::Command::new("/bin/bash")
        .args(["-c", &body])
        .env_clear()
        .env("PATH", dir.join("bin"))
        .env("GH_ARGS", dir.join("gh-args"))
        .env("BRANCH_NAME", "topic")
        .env("EXPECTED_BASE", "main")
        .env("PR_LIST_PATH", dir.join("list.json"))
        .env("LIST_ERR_PATH", dir.join("list.err"))
        .env("RECORD_PATH", dir.join("record.json"))
        .env("EVIDENCE_PATH", dir.join("evidence"))
        .output()
        .expect("run example step");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{id}: {:?}\n{stderr}", out.status);
    let line = stdout.lines().last().unwrap_or_default();
    let typed = serde_json::from_str(line).unwrap_or_else(|e| panic!("{id}: {e}: {stdout}"));
    let args = fs::read_to_string(dir.join("gh-args")).unwrap_or_default();
    (typed, args)
}

/// #2822: a missing `jq` still leaves a typed line. #2824: the issue the route
/// step files carries the run's nonce, so a later pass can tell that it landed.
#[cfg(unix)]
#[test]
fn issue_4082_example_route_step_reports_without_jq_and_marks_its_issue() {
    let (typed, gh_args) = run_step_without_jq("route");
    assert_eq!(typed["routed"], "urgent", "{typed}");
    assert_eq!(typed["route_status"], "done", "{typed}");
    assert!(
        typed["evidence_path"]
            .as_str()
            .is_some_and(|p| !p.is_empty())
    );
    assert!(gh_args.contains("nonce-4082"), "{gh_args}");
}

/// #2822
#[cfg(unix)]
#[test]
fn issue_4082_example_pr_list_step_reports_without_jq() {
    let (typed, _) = run_step_without_jq("pr-list");
    assert_eq!(typed["listing"], "failed", "{typed}");
    assert!(typed["error_path"].as_str().is_some_and(|p| !p.is_empty()));
}
