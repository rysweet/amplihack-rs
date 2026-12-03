//! Issue #1621: the step record's fields and numbering.

use super::record::{self, Record, read_all};
use super::{Harness, Reason};

#[test]
fn records_are_numbered_and_read_back_in_order() {
    let dir = tempfile::tempdir().unwrap();
    record::append(dir.path(), &Record::new(Harness::Claude, None));
    record::append(
        dir.path(),
        &Record::new(Harness::Codex, Some((Harness::Claude, Reason::SpendLimit))),
    );
    let all = read_all(dir.path());
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].seq, 1);
    assert_eq!(all[0].harness, "claude");
    assert_eq!(all[0].overflow_from, None);
    assert_eq!(all[0].overflow_reason, None);
    assert_eq!(all[1].seq, 2);
    assert_eq!(all[1].harness, "codex");
    assert_eq!(all[1].overflow_from.as_deref(), Some("claude"));
    assert_eq!(all[1].overflow_reason, Some(Reason::SpendLimit));
}

#[test]
fn a_primary_record_has_no_overflow_fields_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    record::append(dir.path(), &Record::new(Harness::Claude, None));
    let text = std::fs::read_to_string(dir.path().join(record::RECORD_FILE)).unwrap();
    let v: serde_json::Value = serde_json::from_str(text.trim()).unwrap();
    let keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys, ["harness", "seq", "v"]);
}

#[test]
fn a_line_that_is_not_a_known_harness_is_skipped() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join(record::RECORD_FILE),
        "{\"v\":1,\"seq\":1,\"harness\":\"other\"}\nnot json\n",
    )
    .unwrap();
    record::append(dir.path(), &Record::new(Harness::Codex, None));
    let all = read_all(dir.path());
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].harness, "codex");
    assert_eq!(all[0].seq, 3);
}

#[test]
fn a_symlink_in_the_records_place_is_not_written_through() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("elsewhere");
    std::fs::write(&target, "").unwrap();
    std::os::unix::fs::symlink(&target, dir.path().join(record::RECORD_FILE)).unwrap();
    record::append(dir.path(), &Record::new(Harness::Codex, None));
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "");
}
