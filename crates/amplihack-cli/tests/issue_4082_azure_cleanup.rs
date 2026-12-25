//! #4082: `auto-cleanup-old-resources.sh` of the `azure-admin` skill deleted
//! every expired resource of the subscription without being told which.

use std::fs;
use std::path::Path;
use std::process::Command;

use crate::support::exec_stub::write_executable;

#[cfg(unix)]
#[test]
fn expired_resource_cleanup_deletes_only_the_ids_it_is_given() {
    for skills in ["amplifier-bundle/skills", "docs/claude/skills"] {
        let doc = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(skills)
            .join("azure-admin/docs/cost-optimization.md");
        let doc = fs::read_to_string(doc).expect("read cost-optimization.md");
        let script = doc
            .split("```bash\n")
            .skip(1)
            .filter_map(|rest| rest.split_once("\n```").map(|(block, _)| block))
            .find(|block| block.contains("auto-cleanup-old-resources.sh"))
            .expect("clean-up script");

        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = tmp.path();
        fs::create_dir(dir.join("bin")).expect("create bin");
        fs::write(dir.join("cleanup.sh"), script).expect("write script");
        // Lists two expired resources and records what it is told to delete.
        write_executable(
            &dir.join("bin/az"),
            "#!/bin/sh\ncase \"$2\" in\nlist) printf '/res/theirs\\n/res/mine\\n' ;;\n\
             delete) echo \"$4\" >> \"$DELETED\" ;;\nesac\n",
            0o755,
        );
        let path = std::env::join_paths(std::iter::once(dir.join("bin")).chain(
            std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()),
        ))
        .expect("join PATH");
        let run = |ids: &[&str]| {
            let out = Command::new("/bin/bash")
                .arg(dir.join("cleanup.sh"))
                .args(ids)
                .env("PATH", &path)
                .env("DELETED", dir.join("deleted"))
                .output()
                .expect("run script");
            assert!(out.status.success(), "{skills}: {out:?}");
            (
                String::from_utf8_lossy(&out.stdout).into_owned(),
                fs::read_to_string(dir.join("deleted")).unwrap_or_default(),
            )
        };

        let (listed, deleted) = run(&[]);
        assert_eq!(deleted, "", "{skills}: deleted without ids");
        assert!(listed.contains("/res/mine"), "{skills}: {listed}");
        assert_eq!(run(&["/res/mine"]).1, "/res/mine\n", "{skills}");
    }
}
