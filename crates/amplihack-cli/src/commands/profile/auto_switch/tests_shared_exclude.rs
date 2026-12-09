//! Issue #3695: the optional shared exclude file, named by
//! `AMPLIHACK_CLAUDE_EXCLUDE_FILE` or the `exclude_file=` setting, and read
//! by `config::shared_exclude` for every reader of the exclude list.
//!
//! The variable is given through an injected lookup; no test changes the
//! process environment. Every file is under a temporary directory and every
//! login name is invented.

use super::config::{
    self, Config, EXCLUDE_FILE_ENV, ExcludeFile, MAX_SHARED_EXCLUDE_BYTES, ReadMode, SharedExclude,
    shared_exclude, shared_exclude_path,
};
use crate::commands::profile::name::ProfileName;
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

fn names(list: &[&str]) -> Vec<ProfileName> {
    list.iter()
        .map(|n| ProfileName::parse(n).unwrap())
        .collect()
}

fn no_env(_: &str) -> Option<OsString> {
    None
}

/// A lookup that gives `value` for the exclude file variable only.
fn env_of(value: &'static str) -> impl Fn(&str) -> Option<OsString> {
    move |k| (k == EXCLUDE_FILE_ENV).then(|| OsString::from(value))
}

fn write_mode(path: &Path, body: &[u8], mode: u32) {
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

fn root() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    fs::set_permissions(d.path(), fs::Permissions::from_mode(0o700)).unwrap();
    d
}

#[test]
fn neither_the_variable_nor_the_setting_names_no_file() {
    let d = root();
    assert_eq!(shared_exclude_path(d.path(), None, &no_env), None);
    assert_eq!(
        shared_exclude(d.path(), None, &no_env),
        SharedExclude::Unset
    );
    // An empty variable counts as unset.
    assert_eq!(shared_exclude_path(d.path(), None, &env_of("")), None);
}

#[test]
fn a_variable_that_is_not_empty_wins_over_the_setting() {
    let d = root();
    let got = shared_exclude_path(d.path(), Some("from-setting"), &env_of("/srv/x/from-env"));
    assert_eq!(got, Some(PathBuf::from("/srv/x/from-env")));
    let got = shared_exclude_path(d.path(), Some("from-setting"), &env_of(""));
    assert_eq!(got, Some(d.path().join("from-setting")));
}

#[test]
fn a_relative_path_is_taken_from_the_profile_root_and_an_absolute_one_as_given() {
    let d = root();
    let rel = shared_exclude_path(d.path(), Some("team/exclude"), &no_env);
    assert_eq!(rel, Some(d.path().join("team/exclude")));
    let abs = shared_exclude_path(d.path(), Some("/etc/x/exclude"), &no_env);
    assert_eq!(abs, Some(PathBuf::from("/etc/x/exclude")));
    let env_rel = shared_exclude_path(d.path(), None, &env_of("list"));
    assert_eq!(env_rel, Some(d.path().join("list")));
}

#[test]
fn the_format_skips_blanks_and_comments() {
    let raw = b"# shared logins\n\n  aspen  \nbirch\r\n#cedar\nbirch\ndune\n";
    assert_eq!(
        config::parse_shared(raw),
        Some(names(&["aspen", "birch", "dune"]))
    );
    assert_eq!(
        config::parse_shared(b"aspen\n\xff\xfe\n"),
        None,
        "not UTF-8"
    );
    assert_eq!(config::parse_shared(b""), Some(Vec::new()));
}

#[test]
fn a_private_file_of_yours_is_read() {
    let d = root();
    write_mode(&d.path().join("shared"), b"aspen\nbirch\n", 0o600);
    assert_eq!(
        shared_exclude(d.path(), Some("shared"), &no_env),
        SharedExclude::Read(names(&["aspen", "birch"]))
    );
    // A file others may read is still read: only writers matter.
    write_mode(&d.path().join("shared"), b"aspen\n", 0o644);
    assert_eq!(
        shared_exclude(d.path(), Some("shared"), &no_env),
        SharedExclude::Read(names(&["aspen"]))
    );
}

#[test]
fn a_symlink_is_followed_and_its_target_checked() {
    let d = root();
    let target = d.path().join("target");
    write_mode(&target, b"aspen\n", 0o600);
    std::os::unix::fs::symlink(&target, d.path().join("link")).unwrap();
    assert_eq!(
        shared_exclude(d.path(), Some("link"), &no_env),
        SharedExclude::Read(names(&["aspen"]))
    );
    fs::set_permissions(&target, fs::Permissions::from_mode(0o666)).unwrap();
    assert_eq!(
        shared_exclude(d.path(), Some("link"), &no_env),
        SharedExclude::Unreadable
    );
}

#[test]
fn a_missing_large_binary_writable_or_non_regular_file_is_unreadable() {
    let d = root();
    let unreadable = |setting: &str| shared_exclude(d.path(), Some(setting), &no_env);
    assert_eq!(unreadable("missing"), SharedExclude::Unreadable);
    let big = vec![b'a'; usize::try_from(MAX_SHARED_EXCLUDE_BYTES).unwrap() + 1];
    write_mode(&d.path().join("big"), &big, 0o600);
    assert_eq!(unreadable("big"), SharedExclude::Unreadable);
    // Valid lines filling the limit exactly are read.
    let at_limit = b"a\n".repeat(usize::try_from(MAX_SHARED_EXCLUDE_BYTES).unwrap() / 2);
    assert_eq!(at_limit.len() as u64, MAX_SHARED_EXCLUDE_BYTES);
    write_mode(&d.path().join("limit"), &at_limit, 0o600);
    assert_eq!(unreadable("limit"), SharedExclude::Read(names(&["a"])));
    write_mode(&d.path().join("binary"), b"aspen\n\xff\n", 0o600);
    assert_eq!(unreadable("binary"), SharedExclude::Unreadable);
    write_mode(&d.path().join("world"), b"aspen\n", 0o602);
    assert_eq!(unreadable("world"), SharedExclude::Unreadable);
    fs::create_dir(d.path().join("dir")).unwrap();
    assert_eq!(unreadable("dir"), SharedExclude::Unreadable);
    let fifo = d.path().join("fifo");
    let c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
    // SAFETY: a valid NUL-terminated path; mkfifo only creates a node.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    assert_eq!(
        unreadable("fifo"),
        SharedExclude::Unreadable,
        "never blocks"
    );
}

#[test]
fn the_union_adds_the_shared_names_once_and_an_unreadable_file_leaves_the_local_list() {
    let d = root();
    let file = ExcludeFile::Read {
        names: names(&["aspen", "birch"]),
        trusted: true,
        exclude_file: Some("shared".into()),
    };
    let union = |shared| config::excluded_with(file.clone(), shared, d.path()).unwrap();
    let both = union(SharedExclude::Read(names(&["birch", "cedar"])));
    assert_eq!(both, names(&["aspen", "birch", "cedar"]));
    assert_eq!(union(SharedExclude::Unreadable), names(&["aspen", "birch"]));
    assert_eq!(union(SharedExclude::Unset), names(&["aspen", "birch"]));
}

#[test]
fn an_unreadable_settings_file_does_not_consult_the_shared_file() {
    let d = root();
    assert_eq!(
        config::shared_for(&ExcludeFile::Unreadable, d.path()),
        SharedExclude::Unset
    );
}

#[test]
fn the_setting_is_read_with_the_local_list_even_from_an_untrusted_file() {
    let d = root();
    // An unknown kind: `read` calls the file corrupt, its list still holds.
    write_mode(
        &d.path().join(config::FILE),
        b"enabled=on\nexclude=aspen\nkind=aspen:enterprise\nexclude_file=shared\n",
        0o600,
    );
    assert_eq!(
        config::read_exclude(d.path()),
        ExcludeFile::Read {
            names: names(&["aspen"]),
            trusted: false,
            exclude_file: Some("shared".into()),
        }
    );
}

#[test]
fn render_round_trips_the_setting_and_leaves_a_file_without_it_unchanged() {
    let c = Config {
        enabled: true,
        exclude: names(&["aspen"]),
        ..Config::default()
    };
    let plain = config::render(&c);
    assert_eq!(plain, "enabled=on\nthreshold=90\nexclude=aspen\n");
    let with = Config {
        exclude_file: Some("team/exclude".into()),
        ..c
    };
    let text = config::render(&with);
    assert_eq!(
        text,
        "enabled=on\nthreshold=90\nexclude=aspen\nexclude_file=team/exclude\n"
    );
    assert_eq!(config::parse(text.as_bytes()).unwrap(), with);
}

#[test]
fn shared_names_are_never_written_into_the_settings_file() {
    let d = root();
    write_mode(&d.path().join("shared"), b"cedar\n", 0o600);
    config::update(d.path(), ReadMode::Editable, |c| {
        c.exclude = names(&["aspen"]);
        c.exclude_file = Some("shared".into());
        Ok(())
    })
    .unwrap();
    // An edit through `update` keeps the local list local.
    config::update(d.path(), ReadMode::Editable, |c| {
        c.threshold = 80;
        Ok(())
    })
    .unwrap();
    let text = fs::read_to_string(d.path().join(config::FILE)).unwrap();
    assert!(text.contains("exclude=aspen\n"), "{text}");
    assert!(!text.contains("cedar"), "{text}");
    // `with_shared` gives a reader the union without changing the file.
    let read = match config::read(d.path()) {
        config::FileState::Valid(c) => c,
        other => panic!("{other:?}"),
    };
    let shared = super::config::shared_exclude(d.path(), read.exclude_file.as_deref(), &no_env);
    assert_eq!(shared, SharedExclude::Read(names(&["cedar"])));
}

/// Inside `one_shared_read` the first read is returned to every later
/// reader, even after the file changes or becomes unsafe, and a nested call
/// keeps it; the next call reads the file afresh.
#[test]
fn one_shared_read_holds_the_first_read_until_it_returns() {
    let d = root();
    let path = d.path().join("shared");
    write_mode(&path, b"aspen\n", 0o600);
    let read = || shared_exclude(d.path(), Some("shared"), &no_env);
    config::one_shared_read(|| {
        assert_eq!(read(), SharedExclude::Read(names(&["aspen"])));
        // Half written: a valid but shorter list.
        write_mode(&path, b"", 0o600);
        assert_eq!(read(), SharedExclude::Read(names(&["aspen"])));
        // Now unsafe.
        write_mode(&path, b"aspen\n", 0o666);
        config::one_shared_read(|| {
            assert_eq!(read(), SharedExclude::Read(names(&["aspen"])));
        });
        assert_eq!(read(), SharedExclude::Read(names(&["aspen"])));
    });
    assert_eq!(read(), SharedExclude::Unreadable, "read afresh");
    config::one_shared_read(|| {
        assert_eq!(read(), SharedExclude::Unreadable);
        write_mode(&path, b"birch\n", 0o600);
        assert_eq!(read(), SharedExclude::Unreadable, "held as first read");
    });
    assert_eq!(read(), SharedExclude::Read(names(&["birch"])));
}

/// Like the settings file's `exclude` list, one invalid name makes the
/// whole shared file unreadable: a line such as `aspen,birch` or
/// `aspen  # retired` was meant to exclude a login, and skipping it would
/// leave that login eligible with no warning.
#[test]
fn an_invalid_name_line_makes_the_shared_file_unreadable() {
    for bad in [
        &b"cedar\naspen,birch\n"[..],
        b"cedar\naspen  # retired\n",
        b"cedar\n../bad\n",
        b"cedar\nnot a name\n",
    ] {
        assert_eq!(
            config::parse_shared(bad),
            None,
            "{}",
            String::from_utf8_lossy(bad)
        );
    }
    let d = root();
    write_mode(&d.path().join("shared"), b"cedar\naspen,birch\n", 0o600);
    let shared = shared_exclude(d.path(), Some("shared"), &no_env);
    assert_eq!(shared, SharedExclude::Unreadable);
    // The local list alone then applies, never an empty or a wider one.
    let file = ExcludeFile::Read {
        names: names(&["dune"]),
        trusted: true,
        exclude_file: Some("shared".into()),
    };
    assert_eq!(
        config::excluded_with(file, shared, d.path()).unwrap(),
        names(&["dune"])
    );
}

/// `auto-switch on` and `off` over a private file of yours that parses but
/// is invalid keep its `exclude_file=` setting with its `exclude` list, so
/// the shared names stay excluded after the rewrite.
#[test]
fn recovering_a_corrupt_settings_file_keeps_the_exclude_file_setting() {
    let _proc = crate::test_support::proc::fake_proc_scope();
    for (enabled, extra) in [(true, None), (false, None), (true, Some(names(&["birch"])))] {
        let d = root();
        write_mode(
            &d.path().join(config::FILE),
            b"enabled=on\nexclude=aspen\nkind=aspen:enterprise\nexclude_file=shared\n",
            0o600,
        );
        assert_eq!(config::read(d.path()), config::FileState::Corrupt);
        write_mode(&d.path().join("shared"), b"cedar\n", 0o600);
        let c = config::update(d.path(), ReadMode::DefaultOnInvalid, |c| {
            c.enabled = enabled;
            if let Some(e) = extra.clone() {
                c.exclude = e;
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(c.exclude_file.as_deref(), Some("shared"));
        let text = fs::read_to_string(d.path().join(config::FILE)).unwrap();
        assert!(text.ends_with("exclude_file=shared\n"), "{text}");
        let local = extra.clone().unwrap_or_else(|| names(&["aspen"]));
        let mut want = local;
        want.extend(names(&["cedar"]));
        assert_eq!(config::excluded_profiles(d.path()).unwrap(), want);
    }
}
