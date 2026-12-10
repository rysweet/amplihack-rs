//! Issue #3695: the `exclude_file=` key of `.auto-switch`, which names an
//! optional shared exclude file. The parser stores the value as written;
//! the CLI resolves and reads the file.
//!
//! Contract:
//! - `Toggle.exclude_file: Option<String>`: `None` when the key is absent.
//! - The key may appear at most once; a second line is corrupt.
//! - An empty value is corrupt, so a file never says "set" and "unset" at
//!   once.

use amplihack_utils::rotator_status::parse_toggle;

#[test]
fn a_toggle_without_exclude_file_has_none() {
    let t = parse_toggle(b"enabled=on\nthreshold=90\nexclude=a\n").expect("valid");
    assert_eq!(t.exclude_file, None);
}

#[test]
fn exclude_file_is_read_once_as_written() {
    let t =
        parse_toggle(b"enabled=on\nexclude=a\nexclude_file=shared/exclude.txt\n").expect("valid");
    assert_eq!(t.exclude_file.as_deref(), Some("shared/exclude.txt"));
    assert_eq!(t.exclude, vec!["a".to_string()]);
    let abs = parse_toggle(b"enabled=off\nexclude_file=/srv/team/exclude\n").expect("valid");
    assert_eq!(abs.exclude_file.as_deref(), Some("/srv/team/exclude"));
}

#[test]
fn a_repeated_or_empty_exclude_file_is_corrupt() {
    assert!(parse_toggle(b"enabled=on\nexclude_file=a\nexclude_file=b\n").is_err());
    assert!(parse_toggle(b"enabled=on\nexclude_file=a\nexclude_file=a\n").is_err());
    assert!(parse_toggle(b"enabled=on\nexclude_file=\n").is_err());
}
