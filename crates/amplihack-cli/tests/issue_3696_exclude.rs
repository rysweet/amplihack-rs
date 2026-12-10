//! Issue #3696: a bare `amplihack profile auto-switch exclude` prints the
//! exclude list and changes nothing. `--clear`, `--add` and `--remove` edit
//! it, names given without a flag replace it, and every change prints the
//! list before and after. The shared exclude file is never written.
//!
//! Runs the real binary with a private `HOME` and profile root in a
//! temporary directory.

#![cfg(unix)]

use crate::support::amplihack_bin::amplihack_bin;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Output;

const FILE: &str = ".auto-switch";

struct Fixture {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    root: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let home = tmp.path().join("home");
        let root = tmp.path().join("profiles");
        for d in [&home, &root] {
            fs::create_dir_all(d).unwrap();
            fs::set_permissions(d, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let root = root.canonicalize().unwrap();
        Self {
            _tmp: tmp,
            home,
            root,
        }
    }

    fn file(&self) -> PathBuf {
        self.root.join(FILE)
    }

    fn write(&self, body: &str) {
        private(&self.file(), body);
    }

    fn bytes(&self) -> Vec<u8> {
        fs::read(self.file()).unwrap()
    }

    fn exclude(&self, args: &[&str]) -> Output {
        crate::isolated_amplihack::isolated(amplihack_bin())
            .args(["profile", "auto-switch", "exclude"])
            .args(args)
            .current_dir(&self.home)
            .env_clear()
            .env(crate::isolated_amplihack::HOME_GUARD_ENV, "1")
            // `env_clear` dropped the probe knob `isolated` set (issue #2019).
            .env(crate::isolated_amplihack::PROBE_WAIT_ENV, "exit")
            .env(
                crate::isolated_amplihack::PROC_ROOT_ENV,
                crate::isolated_amplihack::shared_empty_proc_root(),
            )
            .env("TMPDIR", std::env::temp_dir())
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &self.home)
            .env("AMPLIHACK_CLAUDE_PROFILE_ROOT", &self.root)
            .env("AMPLIHACK_NONINTERACTIVE", "1")
            .env("AMPLIHACK_NO_FRESHNESS_CHECK", "1")
            .env("AMPLIHACK_SKIP_AUTO_INSTALL", "1")
            .env("AMPLIHACK_ROTATE_AUTOSTART", "0")
            .output()
            .unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.exclude(args);
        assert!(out.status.success(), "{args:?}: {}", describe(&out));
        text(&out.stdout)
    }

    fn changed(&self) -> String {
        format!("changed: {}", self.file().display())
    }

    fn unchanged(&self) -> String {
        format!("unchanged: {}", self.file().display())
    }
}

fn private(path: &std::path::Path, body: &str) {
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn describe(out: &Output) -> String {
    format!(
        "status {:?}\nstdout:\n{}\nstderr:\n{}",
        out.status.code(),
        text(&out.stdout),
        text(&out.stderr)
    )
}

const BASE: &str = "enabled=on\nthreshold=75\nexclude=a,ghost\n";

#[test]
fn a_bare_call_lists_and_leaves_the_file_byte_identical() {
    let f = Fixture::new();
    f.write(BASE);
    let before = f.bytes();
    let out = f.ok(&[]);
    assert_eq!(out, "auto-switch exclusions: a, ghost\n");
    assert_eq!(f.bytes(), before);
}

#[test]
fn a_bare_call_with_no_file_lists_none_and_creates_nothing() {
    let f = Fixture::new();
    assert_eq!(f.ok(&[]), "auto-switch exclusions: none\n");
    assert!(!f.file().exists());
}

#[test]
fn a_bare_call_on_an_unsafe_file_fails_and_names_it() {
    let f = Fixture::new();
    f.write(BASE);
    fs::set_permissions(f.file(), fs::Permissions::from_mode(0o666)).unwrap();
    let before = f.bytes();
    let out = f.exclude(&[]);
    assert!(!out.status.success(), "{}", describe(&out));
    let err = text(&out.stderr);
    assert!(err.contains(&f.file().display().to_string()), "{err}");
    assert!(err.contains("unreadable or unsafe"), "{err}");
    assert!(err.contains("every profile counts as excluded"), "{err}");
    assert_eq!(f.bytes(), before);
}

#[test]
fn clear_empties_the_list_and_keeps_every_other_key() {
    let f = Fixture::new();
    f.write("enabled=on\nthreshold=75\nexclude=a,ghost\nexclude_file=shared.txt\n");
    private(&f.root.join("shared.txt"), "s1\n");
    let out = f.ok(&["--clear"]);
    assert!(out.starts_with("before: a, ghost\nafter: none\n"), "{out}");
    assert!(out.contains(&f.changed()), "{out}");
    let after = text(&f.bytes());
    assert!(after.contains("enabled=on\n"), "{after}");
    assert!(after.contains("threshold=75\n"), "{after}");
    assert!(after.contains("exclude=\n"), "{after}");
    assert!(after.contains("exclude_file=shared.txt\n"), "{after}");
    assert_eq!(
        f.ok(&[]).lines().next(),
        Some("auto-switch exclusions: none")
    );
}

#[test]
fn add_appends_and_a_repeated_add_does_not_duplicate() {
    let f = Fixture::new();
    f.write(BASE);
    let out = f.ok(&["--add", "b"]);
    assert_eq!(
        out,
        format!("before: a, ghost\nafter: a, ghost, b\n{}\n", f.changed())
    );
    assert_eq!(
        text(&f.bytes()),
        "enabled=on\nthreshold=75\nexclude=a,ghost,b\n"
    );
    let bytes = f.bytes();
    let out = f.ok(&["--add", "b,a"]);
    assert_eq!(
        out,
        format!(
            "before: a, ghost, b\nafter: a, ghost, b\n{}\n",
            f.unchanged()
        )
    );
    assert_eq!(f.bytes(), bytes);
    // Several values after one flag, and the flag repeated.
    f.ok(&["--add", "c", "d", "--add", "e,c"]);
    assert_eq!(
        text(&f.bytes()),
        "enabled=on\nthreshold=75\nexclude=a,ghost,b,c,d,e\n"
    );
}

#[test]
fn remove_drops_only_the_names_given() {
    let f = Fixture::new();
    f.write(BASE);
    let out = f.ok(&["--remove", "a"]);
    assert_eq!(
        out,
        format!("before: a, ghost\nafter: ghost\n{}\n", f.changed())
    );
    assert_eq!(
        text(&f.bytes()),
        "enabled=on\nthreshold=75\nexclude=ghost\n"
    );
    f.ok(&["--remove", "ghost"]);
    assert_eq!(text(&f.bytes()), "enabled=on\nthreshold=75\nexclude=\n");
}

#[test]
fn remove_of_an_absent_name_is_a_note_not_an_error() {
    let f = Fixture::new();
    f.write(BASE);
    let before = f.bytes();
    let out = f.exclude(&["--remove", "zz"]);
    assert!(out.status.success(), "{}", describe(&out));
    assert!(
        text(&out.stdout).contains(&f.unchanged()),
        "{}",
        describe(&out)
    );
    assert_eq!(
        text(&out.stderr).lines().find(|l| l.starts_with("note:")),
        Some("note: zz is not in the local exclude list")
    );
    assert_eq!(f.bytes(), before);
}

#[test]
fn bare_names_replace_the_list() {
    let f = Fixture::new();
    f.write(BASE);
    let out = f.ok(&["x", "y"]);
    assert_eq!(
        out,
        format!("before: a, ghost\nafter: x, y\n{}\n", f.changed())
    );
    assert_eq!(text(&f.bytes()), "enabled=on\nthreshold=75\nexclude=x,y\n");
}

#[test]
fn conflicting_forms_are_usage_errors_and_change_nothing() {
    let f = Fixture::new();
    f.write(BASE);
    let before = f.bytes();
    for args in [
        &["x", "--clear"][..],
        &["x", "--add", "b"],
        &["x", "--remove", "a"],
        &["--clear", "--add", "b"],
        &["--clear", "--remove", "a"],
        &["--add", "b", "--remove", "a"],
    ] {
        let out = f.exclude(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {}", describe(&out));
        assert_eq!(f.bytes(), before, "{args:?}");
    }
}

#[test]
fn an_invalid_or_empty_name_in_any_form_writes_nothing() {
    let f = Fixture::new();
    f.write(BASE);
    let before = f.bytes();
    for args in [
        &["../etc"][..],
        &["b", "../etc"],
        &["--add", "b,../etc"],
        &["--remove", "../etc"],
    ] {
        let out = f.exclude(args);
        assert!(!out.status.success(), "{args:?}: {}", describe(&out));
        assert!(
            text(&out.stderr).contains("invalid profile name"),
            "{args:?}: {}",
            describe(&out)
        );
        assert_eq!(f.bytes(), before, "{args:?}");
    }
    let out = f.exclude(&[""]);
    assert!(!out.status.success(), "{}", describe(&out));
    assert!(text(&out.stderr).contains("--clear"), "{}", describe(&out));
    for flag in ["--add", "--remove"] {
        let out = f.exclude(&[flag, ""]);
        assert!(!out.status.success(), "{flag}: {}", describe(&out));
        assert!(
            text(&out.stderr).contains(&format!("no profile names given to {flag}")),
            "{}",
            describe(&out)
        );
    }
    assert_eq!(f.bytes(), before);
}

#[test]
fn the_shared_file_is_reported_and_never_written() {
    let f = Fixture::new();
    f.write("enabled=on\nthreshold=75\nexclude=a,ghost\nexclude_file=shared.txt\n");
    let shared = f.root.join("shared.txt");
    private(&shared, "s1\ns2\n");
    let shared_bytes = fs::read(&shared).unwrap();

    assert_eq!(
        f.ok(&[]),
        "auto-switch exclusions: a, ghost\nshared exclude file: s1, s2\n"
    );

    let out = f.ok(&["--add", "b"]);
    assert_eq!(
        out,
        format!(
            "before: a, ghost\nafter: a, ghost, b\n{}\nshared exclude file: s1, s2 (not changed)\n",
            f.changed()
        )
    );

    let out = f.exclude(&["--remove", "s1"]);
    assert!(out.status.success(), "{}", describe(&out));
    assert!(
        text(&out.stdout).contains(&f.unchanged()),
        "{}",
        describe(&out)
    );
    let err = text(&out.stderr);
    assert!(
        err.contains(
            "note: s1 is not in the local exclude list; it stays excluded through \
             the shared exclude file, which this command does not change"
        ),
        "{err}"
    );

    f.ok(&["--clear"]);
    f.ok(&["x"]);
    assert_eq!(fs::read(&shared).unwrap(), shared_bytes);
    assert!(text(&f.bytes()).contains("exclude_file=shared.txt\n"));
}

#[test]
fn an_unreadable_shared_file_is_reported() {
    let f = Fixture::new();
    f.write("enabled=on\nthreshold=75\nexclude=a\nexclude_file=missing.txt\n");
    assert_eq!(
        f.ok(&[]),
        "auto-switch exclusions: a\nshared exclude file: unreadable; only the local list applies\n"
    );
    let out = f.ok(&["--add", "b"]);
    assert!(
        out.ends_with("shared exclude file: unreadable (not changed)\n"),
        "{out}"
    );
    assert!(!f.root.join("missing.txt").exists());
}

#[test]
fn help_describes_the_listing_and_the_three_flags() {
    let f = Fixture::new();
    let out = f.ok(&["--help"]);
    for want in [
        "--clear",
        "--add",
        "--remove",
        "With no arguments it prints",
    ] {
        assert!(out.contains(want), "help lacks {want:?}:\n{out}");
    }
    assert!(!out.contains("no names clears"), "{out}");
}
