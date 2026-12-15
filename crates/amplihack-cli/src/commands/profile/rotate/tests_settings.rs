//! `rotate::settings`: flag, then `AMPLIHACK_ROTATE_*`, then default, with
//! the documented ranges (issue #1592).
//!
//! Contract (tests are children of `rotate`, declared in `rotate/mod.rs`):
//! - `TuneFlags { session_at, week_at, margin, upgrade_margin, hold }`, each
//!   `Option<String>`, `Default`.
//! - `settings::resolve(&TuneFlags, interval: Option<&str>, env: &dyn
//!   Fn(&str) -> Option<OsString>) -> Result<Settings, ProfileError>`.
//! - `Settings { session_at, week_at, margin, upgrade_margin: u8, hold,
//!   interval: u64 }` and `Settings::to_args(with_interval) -> Vec<String>`.

use super::TuneFlags;
use super::settings::{Settings, resolve};
use crate::commands::profile::ProfileError;
use std::collections::HashMap;
use std::ffi::OsString;

fn env_of(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> + use<> {
    let map: HashMap<String, OsString> = pairs
        .iter()
        .map(|(k, v)| (k.to_string(), OsString::from(v)))
        .collect();
    move |k| map.get(k).cloned()
}

fn no_env() -> impl Fn(&str) -> Option<OsString> + use<> {
    env_of(&[])
}

fn flags() -> TuneFlags {
    TuneFlags::default()
}

fn err(r: Result<Settings, ProfileError>) -> String {
    match r {
        Err(e @ ProfileError::RotateConfig(_)) => e.to_string(),
        other => panic!("expected RotateConfig, got {other:?}"),
    }
}

#[test]
fn defaults_match_the_prototype() {
    let s = resolve(&flags(), None, &no_env()).unwrap();
    assert_eq!(
        (s.session_at, s.week_at, s.margin, s.upgrade_margin),
        (85, 90, 5, 30)
    );
    assert_eq!((s.hold, s.interval), (3600, 600));
}

#[test]
fn flag_beats_variable_beats_default() {
    let env = env_of(&[
        ("AMPLIHACK_ROTATE_SESSION_AT", "70"),
        ("AMPLIHACK_ROTATE_WEEK_AT", "80"),
        ("AMPLIHACK_ROTATE_MARGIN", "7"),
        ("AMPLIHACK_ROTATE_UPGRADE_MARGIN", "40"),
        ("AMPLIHACK_ROTATE_HOLD", "60"),
        ("AMPLIHACK_ROTATE_INTERVAL", "30"),
    ]);
    let s = resolve(&flags(), None, &env).unwrap();
    assert_eq!(
        (
            s.session_at,
            s.week_at,
            s.margin,
            s.upgrade_margin,
            s.hold,
            s.interval
        ),
        (70, 80, 7, 40, 60, 30)
    );
    let f = TuneFlags {
        session_at: Some("50".into()),
        hold: Some("0".into()),
        ..flags()
    };
    let s = resolve(&f, Some("5"), &env).unwrap();
    assert_eq!(
        (s.session_at, s.week_at, s.hold, s.interval),
        (50, 80, 0, 5)
    );
}

#[test]
fn an_empty_variable_counts_as_unset() {
    let env = env_of(&[("AMPLIHACK_ROTATE_MARGIN", "")]);
    assert_eq!(resolve(&flags(), None, &env).unwrap().margin, 5);
}

#[test]
fn range_boundaries_are_inclusive() {
    for (field, ok, bad) in [
        ("session-at", ["1", "100"], ["0", "101"]),
        ("week-at", ["1", "100"], ["0", "101"]),
        ("margin", ["0", "100"], ["101", "256"]),
        ("upgrade-margin", ["0", "100"], ["101", "1000"]),
    ] {
        let set = |v: &str| {
            let mut f = flags();
            let slot = match field {
                "session-at" => &mut f.session_at,
                "week-at" => &mut f.week_at,
                "margin" => &mut f.margin,
                _ => &mut f.upgrade_margin,
            };
            *slot = Some(v.into());
            f
        };
        for v in ok {
            assert!(resolve(&set(v), None, &no_env()).is_ok(), "--{field} {v}");
        }
        for v in bad {
            let e = err(resolve(&set(v), None, &no_env()));
            assert!(e.contains(&format!("--{field}")), "{e}");
        }
    }
}

#[test]
fn interval_is_one_to_a_day_and_hold_has_no_upper_bound() {
    assert!(resolve(&flags(), Some("1"), &no_env()).is_ok());
    assert!(resolve(&flags(), Some("86400"), &no_env()).is_ok());
    assert!(err(resolve(&flags(), Some("0"), &no_env())).contains("--interval"));
    assert!(err(resolve(&flags(), Some("86401"), &no_env())).contains("--interval"));
    let f = TuneFlags {
        hold: Some("31536000".into()),
        ..flags()
    };
    assert_eq!(resolve(&f, None, &no_env()).unwrap().hold, 31_536_000);
}

#[test]
fn only_unsigned_decimal_integers_are_accepted() {
    for v in [
        "eighty",
        "+5",
        "-5",
        " 5",
        "5 ",
        "5.0",
        "0x10",
        "",
        "99999999999999999999999",
    ] {
        let f = TuneFlags {
            margin: Some(v.into()),
            ..flags()
        };
        let e = err(resolve(&f, None, &no_env()));
        assert!(e.contains("--margin"), "{v:?}: {e}");
    }
}

#[test]
fn a_bad_variable_is_named_and_its_value_escaped_and_cut() {
    let long = format!("\x1b[31m{}", "9".repeat(80));
    let env = env_of(&[("AMPLIHACK_ROTATE_HOLD", &long)]);
    let e = err(resolve(&flags(), None, &env));
    assert!(e.contains("AMPLIHACK_ROTATE_HOLD"), "{e}");
    assert!(!e.contains('\x1b'), "control characters escaped: {e:?}");
    assert!(
        !e.contains(&"9".repeat(40)),
        "value cut to 32 characters: {e}"
    );
}

#[test]
fn the_documented_message_shape() {
    let f = TuneFlags {
        session_at: Some("eighty".into()),
        ..flags()
    };
    let e = err(resolve(&f, None, &no_env()));
    assert_eq!(
        e,
        "invalid rotate setting --session-at \"eighty\": expected a whole number from 1 to 100"
    );
}

#[test]
fn to_args_round_trips_through_resolve() {
    let env = env_of(&[("AMPLIHACK_ROTATE_WEEK_AT", "77")]);
    let f = TuneFlags {
        margin: Some("9".into()),
        ..flags()
    };
    let s = resolve(&f, Some("42"), &env).unwrap();
    let args = s.to_args(true);
    assert!(!args.iter().any(|a| a == "--spawned"), "{args:?}");

    let mut back = flags();
    let mut interval = None;
    for pair in args.chunks(2) {
        let v = Some(pair[1].clone());
        match pair[0].as_str() {
            "--session-at" => back.session_at = v,
            "--week-at" => back.week_at = v,
            "--margin" => back.margin = v,
            "--upgrade-margin" => back.upgrade_margin = v,
            "--hold" => back.hold = v,
            "--overflow-wait" => back.overflow_wait = v,
            "--overflow-unknown-reset" => back.overflow_unknown_reset = v,
            // Issue #2910: passed on to `rotate start`, so a background
            // rotator uses the ceiling the starter resolved.
            "--target-week-max" => back.target_week_max = v,
            // Issue #3750: the margin in seconds and the alert days.
            "--sign-in-end-margin" => back.sign_in_end_margin = v,
            "--sign-in-end-alert-days" => back.sign_in_end_alert_days = v,
            // Issue #3884: the account-move approval setting.
            "--approve-account-moves" => back.approve_account_moves = v,
            "--interval" => interval = v,
            other => panic!("unexpected flag {other}"),
        }
    }
    let again = resolve(&back, interval.as_deref(), &no_env()).unwrap();
    assert_eq!(again, s);
    assert!(!s.to_args(false).iter().any(|a| a == "--interval"));
}

// --- --overflow-wait (issue #1606) -----------------------------------------

#[test]
fn overflow_wait_defaults_to_half_an_hour() {
    assert_eq!(
        resolve(&flags(), None, &no_env()).unwrap().overflow_wait,
        1800
    );
}

#[test]
fn overflow_wait_flag_beats_variable_beats_default() {
    let env = env_of(&[("AMPLIHACK_ROTATE_OVERFLOW_WAIT", "60")]);
    assert_eq!(resolve(&flags(), None, &env).unwrap().overflow_wait, 60);
    let f = TuneFlags {
        overflow_wait: Some("0".into()),
        ..flags()
    };
    assert_eq!(
        resolve(&f, None, &env).unwrap().overflow_wait,
        0,
        "0 is allowed"
    );
    let empty = env_of(&[("AMPLIHACK_ROTATE_OVERFLOW_WAIT", "")]);
    assert_eq!(resolve(&flags(), None, &empty).unwrap().overflow_wait, 1800);
}

#[test]
fn overflow_wait_is_zero_to_a_week_and_rejected_not_clamped() {
    let f = |v: &str| TuneFlags {
        overflow_wait: Some(v.into()),
        ..flags()
    };
    assert_eq!(
        resolve(&f("604800"), None, &no_env())
            .unwrap()
            .overflow_wait,
        604_800
    );
    let e = err(resolve(&f("604801"), None, &no_env()));
    assert!(e.contains("--overflow-wait"), "{e}");
    assert!(e.contains("0 to 604800"), "{e}");
    for bad in ["-1", "1.5", " 60", "1e3", "abc"] {
        let e = err(resolve(&f(bad), None, &no_env()));
        assert!(e.contains("--overflow-wait"), "{bad:?}: {e}");
    }
    let env = env_of(&[("AMPLIHACK_ROTATE_OVERFLOW_WAIT", "999999")]);
    let e = err(resolve(&flags(), None, &env));
    assert!(e.contains("AMPLIHACK_ROTATE_OVERFLOW_WAIT"), "{e}");
}

#[test]
fn to_args_passes_overflow_wait_to_the_background_process() {
    let f = TuneFlags {
        overflow_wait: Some("90".into()),
        ..flags()
    };
    let args = resolve(&f, None, &no_env()).unwrap().to_args(false);
    let i = args
        .iter()
        .position(|a| a == "--overflow-wait")
        .expect("--overflow-wait in to_args");
    assert_eq!(args[i + 1], "90");
}

#[test]
fn rotate_help_lists_overflow_wait() {
    use clap::CommandFactory;
    let mut cmd = crate::Cli::command();
    let mut out = Vec::new();
    let rotate = cmd
        .find_subcommand_mut("profile")
        .and_then(|p| p.find_subcommand_mut("rotate"))
        .expect("profile rotate");
    rotate.write_long_help(&mut out).unwrap();
    let help = String::from_utf8(out).unwrap();
    assert!(help.contains("--overflow-wait"), "{help}");
}

#[test]
fn overflow_wait_variable_must_be_a_whole_number_of_seconds() {
    for bad in ["-1", "1.5", "abc", "30m"] {
        let env = env_of(&[("AMPLIHACK_ROTATE_OVERFLOW_WAIT", bad)]);
        let e = err(resolve(&flags(), None, &env));
        assert!(e.contains("AMPLIHACK_ROTATE_OVERFLOW_WAIT"), "{bad:?}: {e}");
    }
    let env = env_of(&[("AMPLIHACK_ROTATE_OVERFLOW_WAIT", "0")]);
    assert_eq!(resolve(&flags(), None, &env).unwrap().overflow_wait, 0);
}

// --- --target-week-max (issue #2910, D14) ------------------------------------
//
// The ceiling on a login's weekly use for it to be a swap target. It is
// separate from `--week-at`, which says when the live login must leave, and it
// is a rotator setting only: auto-switch reads the overflow `Gate`, which does
// not carry it.

#[test]
fn target_week_max_defaults_to_95() {
    assert_eq!(
        resolve(&flags(), None, &no_env()).unwrap().target_week_max,
        95
    );
}

#[test]
fn target_week_max_flag_beats_variable_beats_default() {
    let env = env_of(&[("AMPLIHACK_ROTATE_TARGET_WEEK_MAX", "80")]);
    assert_eq!(resolve(&flags(), None, &env).unwrap().target_week_max, 80);
    let f = TuneFlags {
        target_week_max: Some("70".into()),
        ..flags()
    };
    assert_eq!(resolve(&f, None, &env).unwrap().target_week_max, 70);
}

#[test]
fn target_week_max_is_one_to_a_hundred_and_refused_outside_that() {
    let set = |v: &str| TuneFlags {
        target_week_max: Some(v.into()),
        ..flags()
    };
    for v in ["1", "95", "100"] {
        assert!(
            resolve(&set(v), None, &no_env()).is_ok(),
            "--target-week-max {v}"
        );
    }
    for v in ["0", "101", "-1", "9.5", "ninety", "", "95%"] {
        let e = err(resolve(&set(v), None, &no_env()));
        assert!(e.contains("--target-week-max"), "{v:?}: {e}");
    }
    let env = env_of(&[("AMPLIHACK_ROTATE_TARGET_WEEK_MAX", "101")]);
    let e = err(resolve(&flags(), None, &env));
    assert!(e.contains("AMPLIHACK_ROTATE_TARGET_WEEK_MAX"), "{e}");
}

/// No cross-check: a ceiling below `--week-at`, or above it, is accepted as
/// given. The two answer different questions.
#[test]
fn target_week_max_is_independent_of_week_at() {
    for (week_at, max) in [("90", "50"), ("50", "100"), ("100", "1")] {
        let f = TuneFlags {
            week_at: Some(week_at.into()),
            target_week_max: Some(max.into()),
            ..flags()
        };
        let s = resolve(&f, None, &no_env()).unwrap();
        assert_eq!(
            (
                s.week_at.to_string().as_str(),
                s.target_week_max.to_string().as_str()
            ),
            (week_at, max)
        );
    }
}

#[test]
fn to_args_passes_target_week_max_to_the_background_process() {
    let f = TuneFlags {
        target_week_max: Some("88".into()),
        ..flags()
    };
    let s = resolve(&f, None, &no_env()).unwrap();
    for with_interval in [true, false] {
        let args = s.to_args(with_interval);
        let i = args
            .iter()
            .position(|a| a == "--target-week-max")
            .expect("--target-week-max in to_args");
        assert_eq!(args[i + 1], "88", "{args:?}");
    }
}

#[test]
fn rotate_help_lists_target_week_max_and_the_hold_covers_moves_past_session_at() {
    use clap::CommandFactory;
    let mut cmd = crate::Cli::command();
    let mut out = Vec::new();
    let rotate = cmd
        .find_subcommand_mut("profile")
        .and_then(|p| p.find_subcommand_mut("rotate"))
        .expect("profile rotate");
    rotate.write_long_help(&mut out).unwrap();
    let help = String::from_utf8(out).unwrap();
    assert!(help.contains("--target-week-max"), "{help}");
    // D3: `--hold` is no longer described as covering upgrades alone.
    let hold = help
        .lines()
        .skip_while(|l| !l.contains("--hold"))
        .take(3)
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        hold.contains("--session-at"),
        "the --hold help names the new case: {hold}"
    );
}

/// The overflow `Gate` auto-switch reads is built from four variables only;
/// the ceiling is not one of them, so a bad ceiling variable cannot stop
/// auto-switch.
#[test]
fn the_ceiling_is_not_part_of_the_overflow_gate() {
    let env = env_of(&[("AMPLIHACK_ROTATE_TARGET_WEEK_MAX", "not a number")]);
    assert!(super::settings::gate_from_env(&env).is_ok());
}

/// Issue #3689: `--overflow-ignores-model-week` names models, matched
/// without regard to ASCII case. Unset, no model is named.
#[test]
fn overflow_ignores_model_week_is_empty_by_default() {
    let s = resolve(&flags(), None, &no_env()).unwrap();
    assert!(s.overflow_ignores_model_week.is_empty());
    assert!(!s.overflow_ignores_model_week.contains("Fable"));
    let args = s.to_args(false);
    assert!(!args.iter().any(|a| a == "--overflow-ignores-model-week"));
}

#[test]
fn overflow_ignores_model_week_reads_the_flag_then_the_variable() {
    let env = env_of(&[("AMPLIHACK_ROTATE_OVERFLOW_IGNORES_MODEL_WEEK", "Sonnet")]);
    let s = resolve(&flags(), None, &env).unwrap();
    assert!(s.overflow_ignores_model_week.contains("sonnet"));
    let f = TuneFlags {
        overflow_ignores_model_week: Some("Fable, Opus".into()),
        ..flags()
    };
    let s = resolve(&f, None, &env).unwrap();
    let named = s.overflow_ignores_model_week;
    assert!(named.contains("fable") && named.contains("Opus"));
    assert!(!named.contains("Sonnet"));
}

#[test]
fn to_args_passes_overflow_ignores_model_week_to_the_background_process() {
    let f = TuneFlags {
        overflow_ignores_model_week: Some("Fable,Opus".into()),
        ..flags()
    };
    let s = resolve(&f, None, &no_env()).unwrap();
    let args = s.to_args(false);
    let i = args
        .iter()
        .position(|a| a == "--overflow-ignores-model-week")
        .expect("--overflow-ignores-model-week in to_args");
    let again = TuneFlags {
        overflow_ignores_model_week: Some(args[i + 1].clone()),
        ..flags()
    };
    let back = resolve(&again, None, &no_env()).unwrap();
    assert!(back.overflow_ignores_model_week.contains("Fable"));
    assert!(back.overflow_ignores_model_week.contains("Opus"));
}

#[test]
fn an_empty_model_name_is_rejected_with_the_flag_named() {
    for raw in ["", "Fable,", " , Opus"] {
        let f = TuneFlags {
            overflow_ignores_model_week: Some(raw.into()),
            ..flags()
        };
        assert!(err(resolve(&f, None, &no_env())).contains("--overflow-ignores-model-week"));
    }
}

/// Issue #3884, rulings 1 and 2 on review round 1 of #3891: the account-move
/// approval setting is on unset and for an empty variable. `0` and `off`
/// turn it off, `1` and `on` turn it on, and any other value counts as off.
/// The flag beats the variable, and `to_args` hands the setting to the
/// background `watch` as a flag it resolves back to the same value.
#[test]
fn the_account_move_setting_takes_two_spellings_each_way_and_counts_others_as_off() {
    let (flag, var) = super::settings::approve_moves::FLAG;
    assert!(
        resolve(&flags(), None, &no_env())
            .unwrap()
            .approve_account_moves
    );
    for (value, on) in [
        ("", true),
        ("1", true),
        ("on", true),
        ("0", false),
        ("off", false),
        ("false", false),
        ("no", false),
        ("0 ", false),
        ("ON", false),
    ] {
        let s = resolve(&flags(), None, &env_of(&[(var, value)])).unwrap();
        assert_eq!(s.approve_account_moves, on, "{var}={value:?}");
        if !value.is_empty() {
            let f = TuneFlags {
                approve_account_moves: Some(value.to_string()),
                ..flags()
            };
            let s = resolve(&f, None, &no_env()).unwrap();
            assert_eq!(s.approve_account_moves, on, "{flag} {value:?}");
        }
    }
    let f = TuneFlags {
        approve_account_moves: Some("on".into()),
        ..flags()
    };
    let s = resolve(&f, None, &env_of(&[(var, "0")])).unwrap();
    assert!(s.approve_account_moves, "the flag beats the variable");
    for on in [true, false] {
        let mut s = resolve(&flags(), None, &no_env()).unwrap();
        s.approve_account_moves = on;
        let args = s.to_args(true);
        let i = args.iter().position(|a| a == flag).expect("the flag");
        let back = TuneFlags {
            approve_account_moves: Some(args[i + 1].clone()),
            ..flags()
        };
        let got = resolve(&back, None, &no_env()).unwrap();
        assert_eq!(got.approve_account_moves, on, "{args:?}");
    }
}
