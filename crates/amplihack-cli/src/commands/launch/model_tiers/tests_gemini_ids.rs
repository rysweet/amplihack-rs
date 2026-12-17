//! Issue #3819: the shipped Gemini tier ids are the ones Gemini CLI 0.74.0
//! itself names.
//!
//! The evidence is the released source, `models.ts` at the v0.74.0 tag,
//! frozen in `fixtures/gemini-models-0.74.0.ts.txt` with where it came from.
//! No `gemini --list-models` output is frozen: that list is what one account
//! can reach, and the source is what every install of 0.74.0 accepts.

use super::table::{Table, Tier};

const MODELS: &str = include_str!("../fixtures/gemini-models-0.74.0.ts.txt");

/// The id the `export const|let <name> = ...;` of [`MODELS`] gives: a quoted
/// id, which may sit on the next line, or another constant's name, followed.
fn constant(name: &str) -> &'static str {
    let at = ["export const ", "export let "]
        .iter()
        .find_map(|kind| {
            MODELS
                .find(&format!("{kind}{name} ="))
                .map(|at| at + kind.len())
        })
        .unwrap_or_else(|| panic!("no {name} in the models fixture"));
    let value = &MODELS[at + name.len() + 2..];
    let value = value[..value.find(';').expect("a closing semicolon")].trim();
    match value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')) {
        Some(id) => id,
        None => constant(value),
    }
}

/// The constant names inside `VALID_GEMINI_MODELS = new Set([ ... ]);`.
fn valid_model_names() -> Vec<&'static str> {
    let at = MODELS
        .find("export const VALID_GEMINI_MODELS = new Set([")
        .expect("VALID_GEMINI_MODELS");
    let body = &MODELS[at..];
    let body = &body[body.find('[').unwrap() + 1..body.find("]);").unwrap()];
    body.split(',')
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .collect()
}

fn shipped(tier: Tier) -> &'static str {
    Table::shipped()
        .entry("gemini", tier)
        .and_then(|e| e.model.as_deref())
        .unwrap_or_else(|| panic!("no gemini model for {}", tier.as_str()))
}

#[test]
fn every_shipped_gemini_id_is_a_model_gemini_cli_accepts() {
    let valid: Vec<&str> = valid_model_names().into_iter().map(constant).collect();
    for tier in Tier::ALL {
        let id = shipped(tier);
        assert!(
            valid.contains(&id),
            "gemini/{}: {id} is not in Gemini CLI 0.74.0's VALID_GEMINI_MODELS {valid:?}",
            tier.as_str()
        );
    }
}

#[test]
fn each_tier_is_gemini_clis_own_stable_default_for_its_class() {
    assert_eq!(shipped(Tier::Strong), constant("DEFAULT_GEMINI_MODEL"));
    assert_eq!(shipped(Tier::Standard), constant("BASE_GEMINI_FLASH_MODEL"));
    assert_eq!(
        shipped(Tier::Fast),
        constant("BASE_GEMINI_FLASH_LITE_MODEL")
    );
}

#[test]
fn every_newer_pro_model_in_gemini_cli_is_a_preview() {
    // Why `strong` is a generation behind `standard`: in 0.74.0 every pro
    // model newer than its default is a preview, which an account reaches
    // only with preview access, so naming one would fail the step elsewhere.
    let strong = shipped(Tier::Strong);
    let pro: Vec<&str> = valid_model_names()
        .into_iter()
        .map(constant)
        .filter(|id| id.contains("-pro"))
        .collect();
    assert!(pro.contains(&strong), "{pro:?}");
    for id in pro.iter().filter(|id| **id != strong) {
        assert!(
            id.contains("-preview"),
            "{id} is a pro model that is not a preview"
        );
    }
}
