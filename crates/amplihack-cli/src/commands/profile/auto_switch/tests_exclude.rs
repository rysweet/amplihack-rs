//! Issue #3696: `exclude::apply` and `exclude::edit_from`.

use super::exclude::{Edit, apply, edit_from};
use crate::commands::profile::name::ProfileName;

fn names(raw: &[&str]) -> Vec<ProfileName> {
    raw.iter().map(|n| ProfileName::parse(n).unwrap()).collect()
}

fn strings(raw: &[&str]) -> Vec<String> {
    raw.iter().map(|s| s.to_string()).collect()
}

#[test]
fn clear_empties_the_list() {
    assert_eq!(
        apply(&Edit::Clear, &names(&["a", "ghost"])),
        (vec![], vec![])
    );
}

#[test]
fn replace_sets_the_names_given() {
    let (after, absent) = apply(&Edit::Replace(names(&["x", "y"])), &names(&["a"]));
    assert_eq!(after, names(&["x", "y"]));
    assert!(absent.is_empty());
}

#[test]
fn add_appends_new_names_once_in_order() {
    let edit = Edit::Add(names(&["b", "a", "c", "b"]));
    let (after, absent) = apply(&edit, &names(&["a", "ghost"]));
    assert_eq!(after, names(&["a", "ghost", "b", "c"]));
    assert!(absent.is_empty());
    // Adding again changes nothing.
    assert_eq!(apply(&edit, &after).0, after);
}

#[test]
fn remove_drops_only_the_names_given() {
    let list = names(&["a", "ghost", "b"]);
    let (after, absent) = apply(&Edit::Remove(names(&["a"])), &list);
    assert_eq!(after, names(&["ghost", "b"]));
    assert!(absent.is_empty());
    let (after, _) = apply(&Edit::Remove(names(&["ghost"])), &after);
    assert_eq!(after, names(&["b"]));
}

#[test]
fn remove_reports_absent_names_once() {
    let (after, absent) = apply(&Edit::Remove(names(&["z", "a", "z"])), &names(&["a", "b"]));
    assert_eq!(after, names(&["b"]));
    assert_eq!(absent, names(&["z"]));
}

#[test]
fn a_bare_call_is_a_listing() {
    assert_eq!(edit_from(&[], false, None, None).unwrap(), None);
}

#[test]
fn each_form_parses_to_its_edit() {
    assert_eq!(edit_from(&[], true, None, None).unwrap(), Some(Edit::Clear));
    assert_eq!(
        edit_from(&[], false, Some(&strings(&["b", ""])), None).unwrap(),
        Some(Edit::Add(names(&["b"])))
    );
    assert_eq!(
        edit_from(&[], false, None, Some(&strings(&["a"]))).unwrap(),
        Some(Edit::Remove(names(&["a"])))
    );
    assert_eq!(
        edit_from(&strings(&["x", "y"]), false, None, None).unwrap(),
        Some(Edit::Replace(names(&["x", "y"])))
    );
}

#[test]
fn empty_names_are_refused() {
    let e = edit_from(&strings(&[""]), false, None, None).unwrap_err();
    assert!(e.to_string().contains("--clear"), "{e}");
    let e = edit_from(&[], false, Some(&strings(&[""])), None).unwrap_err();
    assert!(e.to_string().contains("--add"), "{e}");
    let e = edit_from(&[], false, None, Some(&strings(&["", ""]))).unwrap_err();
    assert!(e.to_string().contains("--remove"), "{e}");
}

#[test]
fn invalid_names_are_refused_in_every_form() {
    let bad = strings(&["../etc"]);
    assert!(edit_from(&bad, false, None, None).is_err());
    assert!(edit_from(&[], false, Some(&bad), None).is_err());
    assert!(edit_from(&[], false, None, Some(&bad)).is_err());
}
