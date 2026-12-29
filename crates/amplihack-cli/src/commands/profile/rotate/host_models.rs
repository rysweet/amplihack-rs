//! Issue #3818 (#3295, Wanted 1): the models this host's sessions use, as
//! `--models MODEL[,MODEL]` or `AMPLIHACK_ROTATE_MODELS`.
//!
//! The flag, then its variable (an empty variable counts as unset), then
//! the empty set. Each comma-separated label is trimmed and must name a
//! model the rotator knows (`LimitModel::parse`: Fable, Opus or Sonnet,
//! without regard to ASCII case), because the records and calls that read
//! this setting are keyed by that model. An empty label, one over 64
//! characters, one with a control character or one naming no known model
//! fails, naming the flag or variable and showing the value escaped and cut.
//!
//! The set is held in `LimitModel::ALL` order with duplicates folded, so
//! `Settings` stays `Copy` and `Settings::to_args` gives back the same set.
//! With the set empty, every rule that reads it behaves as it did before.

use super::shown;
use crate::commands::profile::ProfileError;
use amplihack_utils::limit_model::LimitModel;
use std::ffi::OsString;

/// `--models` and its variable.
pub(super) const MODELS: (&str, &str) = ("--models", "AMPLIHACK_ROTATE_MODELS");

/// The longest label accepted, in characters, as for
/// `--overflow-ignores-model-week`.
const MAX_LABEL: usize = 64;

/// A set of [`LimitModel`], one bit per entry of `LimitModel::ALL`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HostModels(u8);

/// The bit of `model`: its place in `LimitModel::ALL`.
fn bit(model: LimitModel) -> u8 {
    let at = LimitModel::ALL.iter().position(|m| *m == model);
    at.map_or(0, |i| 1 << i)
}

impl HostModels {
    /// The set naming `models`, duplicates folded.
    pub fn of(models: &[LimitModel]) -> Self {
        Self(models.iter().fold(0, |set, m| set | bit(*m)))
    }

    /// The flag, then its variable, then the empty set.
    pub(super) fn resolve(
        flag: Option<&str>,
        env: &dyn Fn(&str) -> Option<OsString>,
    ) -> Result<Self, ProfileError> {
        let var = env(MODELS.1).filter(|v| !v.is_empty());
        let (name, raw) = match (flag, &var) {
            (Some(raw), _) => (MODELS.0, raw.to_string()),
            (None, Some(v)) => (MODELS.1, v.to_string_lossy().into_owned()),
            (None, None) => return Ok(Self::default()),
        };
        let fail = || {
            ProfileError::RotateConfig(format!(
                "invalid rotate setting {name} {}: expected Fable, Opus or Sonnet, separated by commas",
                shown(&raw)
            ))
        };
        let mut models = Vec::new();
        for label in raw.split(',').map(str::trim) {
            let bad = label.is_empty()
                || label.chars().count() > MAX_LABEL
                || label.chars().any(char::is_control);
            if bad {
                return Err(fail());
            }
            models.push(LimitModel::parse(label).ok_or_else(fail)?);
        }
        Ok(Self::of(&models))
    }

    /// Whether no model is named.
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Whether `model` is named.
    pub fn contains(self, model: LimitModel) -> bool {
        self.0 & bit(model) != 0
    }

    /// Issue #4153: without a list every observed week counts, including
    /// labels unknown to this build. With a list only a named week counts.
    pub fn counts_week(self, label: &str) -> bool {
        self.is_empty() || LimitModel::parse(label).is_some_and(|m| self.contains(m))
    }

    /// The named models, in `LimitModel::ALL` order.
    pub fn iter(self) -> impl Iterator<Item = LimitModel> {
        LimitModel::ALL
            .into_iter()
            .filter(move |m| self.contains(*m))
    }
}

impl std::fmt::Display for HostModels {
    /// The nouns joined with commas, as `--models` takes them.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let nouns: Vec<&str> = self.iter().map(LimitModel::noun).collect();
        f.write_str(&nouns.join(","))
    }
}

#[cfg(test)]
#[path = "tests_issue_3818_settings.rs"]
mod tests_issue_3818_settings;
