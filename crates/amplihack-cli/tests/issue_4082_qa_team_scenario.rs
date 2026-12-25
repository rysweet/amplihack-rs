//! #1996: the `test-student` scenario of the `qa-team` README ran `amplihack
//! claude` in a fixed folder, which another local user could create first.

use std::fs;
use std::path::Path;
use std::process::Command;

use serde_yaml::Value;

use crate::support::exec_stub::write_executable;

#[cfg(unix)]
#[test]
fn test_student_scenario_runs_the_agent_in_a_fresh_folder_and_removes_it() {
    let readme = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../amplifier-bundle/skills/qa-team/README.md");
    let readme = fs::read_to_string(readme).expect("read qa-team README");
    let block = readme
        .split("```yaml\n")
        .skip(1)
        .filter_map(|rest| rest.split_once("\n```").map(|(block, _)| block))
        .find(|block| block.contains("test-student"))
        .expect("test-student scenario");
    let scenario: Value = serde_yaml::from_str(block).expect("scenario is YAML");
    let cwd = &scenario["agents"][0]["config"]["cwd"];
    assert!(cwd.is_null(), "the scenario fixes its folder: {cwd:?}");

    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    for sub in ["bin", "scratch"] {
        fs::create_dir(dir.join(sub)).expect("create dir");
    }
    // Stands in for the agent: records its folder and leaves the guide file there.
    write_executable(
        &dir.join("bin/uvx"),
        "#!/bin/sh\npwd >> \"$SEEN\"\nmkdir -p .claude/agents/amplihack/core\n\
         echo 'TRY IT' > .claude/agents/amplihack/core/guide.md\necho 'amplihack AI'\n",
        0o755,
    );
    let path = std::env::join_paths(
        std::iter::once(dir.join("bin")).chain(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        )),
    )
    .expect("join PATH");
    for _ in 0..2 {
        for step in scenario["steps"].as_sequence().expect("steps") {
            let command = step["params"]["command"].as_str().expect("command");
            let status = Command::new("/bin/bash")
                .args(["-c", command])
                .current_dir(dir)
                .env("PATH", &path)
                .env("TMPDIR", dir.join("scratch"))
                .env("SEEN", dir.join("seen"))
                .status()
                .expect("run step");
            assert!(status.success(), "{command}");
        }
    }
    let seen = fs::read_to_string(dir.join("seen")).expect("the agent ran");
    let folders: Vec<&str> = seen.lines().collect();
    assert_eq!(folders.len(), 2, "{seen}");
    assert_ne!(folders[0], folders[1], "the folder is reused");
    for folder in folders {
        assert!(
            Path::new(folder).starts_with(dir.join("scratch")),
            "{folder}"
        );
        assert!(!Path::new(folder).exists(), "{folder} was left behind");
    }
}
