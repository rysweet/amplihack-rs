//! #4082: the clean-up step of `smart-execute-routing` removed every
//! workstreams file in `/tmp`, including those of other runs.

use std::fs;
use std::path::Path;
use std::process::Command;

use serde_yaml::Value;

use crate::support::exec_stub::write_executable;

#[cfg(unix)]
#[test]
fn workstreams_cleanup_removes_only_the_file_of_its_own_run() {
    let recipe = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../amplifier-bundle/recipes/smart-execute-routing.yaml");
    let recipe = fs::read_to_string(recipe).expect("read recipe");
    let recipe: Value = serde_yaml::from_str(&recipe).expect("recipe is YAML");
    let command = recipe["steps"]
        .as_sequence()
        .expect("steps")
        .iter()
        .find(|step| step["id"] == "cleanup-helper")
        .and_then(|step| step["command"].as_str())
        .expect("cleanup-helper command");

    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();
    fs::create_dir(dir.join("bin")).expect("create bin");
    // Records what would be removed and removes nothing, so that a step which
    // names other runs' files does them no harm here.
    write_executable(
        &dir.join("bin/rm"),
        "#!/bin/sh\nfor a in \"$@\"; do case \"$a\" in -*) ;; *) echo \"$a\" >> \"$SEEN\" ;; esac; done\n",
        0o755,
    );
    let path = std::env::join_paths(
        std::iter::once(dir.join("bin")).chain(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        )),
    )
    .expect("join PATH");
    let own = dir.join("smart-orch-ws-own.json");
    let status = Command::new("/bin/bash")
        .args(["-c", command])
        .env("PATH", &path)
        .env("SEEN", dir.join("seen"))
        .env("RECIPE_VAR_workstreams_file", &own)
        .status()
        .expect("run step");
    assert!(status.success());
    let seen = fs::read_to_string(dir.join("seen")).unwrap_or_default();
    assert_eq!(seen.lines().collect::<Vec<_>>(), [own.to_str().unwrap()]);
}
