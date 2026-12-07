//! `amplihack recipe run` names the operating-system cause when it cannot
//! open or inspect the work root (issue #3257). The error line carries the
//! whole cause chain, not only the outermost message.
//!
//! The expected cause comes from std's own rendering of the same failure, so
//! the tests pin no wording of their own.

use super::fixture::*;
use std::fs;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

/// The error `std` gives for opening `path` as a folder without following a
/// link, the way the work root is opened.
fn open_nofollow_error(path: &Path) -> std::io::Error {
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
        .open(path)
        .expect_err("opening a symbolic link without following it fails")
}

/// A work root reached through a symbolic link to a private folder passes
/// validation and is then refused when it is opened. stderr names the work
/// root, the link and the operating-system cause.
///
/// The cause is derived by the primary method: the same open is repeated
/// with std, `O_NOFOLLOW | O_DIRECTORY` on the link component, and stderr
/// must contain that `io::Error`'s `to_string()`.
#[test]
fn work_root_behind_a_link_names_the_os_cause() {
    let fx = Fx::new();
    let target = fx.root.join("private");
    mkdir_0700(&target.join("work"));
    let link = fx.root.join("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let root = link.join("work");

    let out = fx.recipe_run(&format!("#!/bin/sh\n{RUNNER_SUCCESS_JSON}\n"), |c| {
        c.env("AMPLIHACK_WORK_ROOT", &root);
    });
    assert_eq!(out.status.code(), Some(1), "{}", describe(&out));
    let stderr = String::from_utf8_lossy(&out.stderr);
    let opened = format!("cannot open work root {}", root.display());
    assert!(stderr.contains(&opened), "{}", describe(&out));
    assert!(
        stderr.contains(&format!("{} is a symbolic link", link.display())),
        "{}",
        describe(&out)
    );
    let cause = open_nofollow_error(&link).to_string();
    assert!(
        stderr.contains(&cause),
        "stderr lacks the cause {cause:?}: {}",
        describe(&out)
    );
}

/// A work root below a regular file is refused when it is inspected, and
/// stderr names the work root and the operating-system cause.
#[test]
fn work_root_below_a_file_names_the_os_cause() {
    let fx = Fx::new();
    let file = fx.root.join("plain-file");
    fs::write(&file, "not a folder\n").unwrap();
    let root = file.join("work");

    let out = fx.recipe_run(&format!("#!/bin/sh\n{RUNNER_SUCCESS_JSON}\n"), |c| {
        c.env("AMPLIHACK_WORK_ROOT", &root);
    });
    assert_eq!(out.status.code(), Some(1), "{}", describe(&out));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains(&root.display().to_string()),
        "{}",
        describe(&out)
    );
    let cause = fs::symlink_metadata(&root).unwrap_err().to_string();
    assert!(
        stderr.contains(&cause),
        "stderr lacks the cause {cause:?}: {}",
        describe(&out)
    );
}
