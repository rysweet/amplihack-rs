//! Issue #3818 (#3295, Wanted 1): the per-host model setting, `--models`
//! or `AMPLIHACK_ROTATE_MODELS`.
//!
//! Each test resolves the settings the way every rotate command does
//! (`settings::resolve`) from flags and a variable table the test gives, and
//! asserts on the set resolved, on which name an error carries, and on
//! `Settings::to_args` parsed back by the command line's own flags. No
//! process environment is read and no wording is pinned beyond the name of
//! the flag or variable.

use super::super::super::TuneFlags;
use super::super::resolve;
use super::HostModels;
use amplihack_utils::limit_model::LimitModel::{Fable, Opus, Sonnet};
use std::ffi::OsString;

fn env_of(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> + use<> {
    let pairs: Vec<(String, String)> = pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    move |k| {
        pairs
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| OsString::from(v))
    }
}

fn models(flag: Option<&str>, env: &[(&str, &str)]) -> Result<HostModels, String> {
    let tune = TuneFlags {
        models: flag.map(str::to_string),
        ..TuneFlags::default()
    };
    resolve(&tune, None, &env_of(env))
        .map(|s| s.models)
        .map_err(|e| e.to_string())
}

const VAR: &str = "AMPLIHACK_ROTATE_MODELS";

#[test]
fn the_setting_is_empty_by_default_and_with_an_empty_variable() {
    assert!(models(None, &[]).unwrap().is_empty());
    assert!(models(None, &[(VAR, "")]).unwrap().is_empty());
}

#[test]
fn the_flag_wins_over_the_variable_and_the_variable_over_the_default() {
    assert_eq!(
        models(None, &[(VAR, "opus")]).unwrap(),
        HostModels::of(&[Opus])
    );
    assert_eq!(
        models(Some("Fable"), &[(VAR, "opus")]).unwrap(),
        HostModels::of(&[Fable])
    );
}

#[test]
fn labels_are_trimmed_matched_without_case_and_folded_into_canonical_order() {
    let got = models(Some(" sonnet , FABLE,Fable "), &[]).unwrap();
    assert_eq!(got, HostModels::of(&[Fable, Sonnet]));
    assert_eq!(got.iter().collect::<Vec<_>>(), [Fable, Sonnet]);
    assert!(got.contains(Fable) && got.contains(Sonnet) && !got.contains(Opus));
}

#[test]
fn an_empty_long_control_or_unknown_label_fails_naming_the_flag() {
    let long = "F".repeat(65);
    for raw in [
        "",
        "Fable,",
        " , Opus",
        "Haiku",
        "Fable,Opus4",
        long.as_str(),
        "Fa\u{7}ble",
    ] {
        let e = models(Some(raw), &[]).unwrap_err();
        assert!(e.contains("--models"), "{raw:?}: {e}");
    }
}

#[test]
fn a_bad_variable_fails_naming_the_variable() {
    for raw in ["Fable,", "Haiku", " , "] {
        let e = models(None, &[(VAR, raw)]).unwrap_err();
        assert!(e.contains(VAR), "{raw:?}: {e}");
    }
}

/// The background process gets the same set back from `to_args`, parsed by
/// the rotate command's own flags; an empty set adds no `--models`.
#[test]
fn to_args_carries_the_set_to_the_background_process() {
    #[derive(clap::Parser)]
    struct Line {
        #[command(flatten)]
        tune: TuneFlags,
    }
    use clap::Parser;
    for raw in [None, Some("Sonnet,fable"), Some("Opus")] {
        let tune = TuneFlags {
            models: raw.map(str::to_string),
            ..TuneFlags::default()
        };
        let s = resolve(&tune, None, &env_of(&[])).unwrap();
        let args = s.to_args(false);
        assert_eq!(
            args.iter().any(|a| a == "--models"),
            raw.is_some(),
            "{args:?}"
        );
        let line = Line::try_parse_from(std::iter::once("rotate".to_string()).chain(args)).unwrap();
        let back = resolve(&line.tune, None, &env_of(&[])).unwrap();
        assert_eq!(back, s, "{raw:?}");
    }
}
