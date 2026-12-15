//! Issue #3689: the model labels of `--overflow-ignores-model-week`, moved
//! out of `settings.rs` to keep it within the line budget.

use super::shown;
use crate::commands::profile::ProfileError;
use std::ffi::OsString;

/// `--overflow-ignores-model-week` and its variable.
pub(super) const IGNORES: (&str, &str) = (
    "--overflow-ignores-model-week",
    "AMPLIHACK_ROTATE_OVERFLOW_IGNORES_MODEL_WEEK",
);

/// Issue #3689: the model labels `--overflow-ignores-model-week` names,
/// comma-separated, each compared with a per-model week's label without
/// regard to ASCII case. The labels are leaked once when the settings are
/// resolved, so [`Settings`] stays `Copy`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ModelSet(&'static [&'static str]);

impl ModelSet {
    /// The flag, then its variable, then the empty set. An empty label, one
    /// over 64 characters or one with a control character is an error that
    /// names the flag or variable.
    pub(super) fn resolve(
        flag: Option<&str>,
        env: &dyn Fn(&str) -> Option<OsString>,
    ) -> Result<Self, ProfileError> {
        let var = env(IGNORES.1).filter(|v| !v.is_empty());
        let (name, raw) = match (flag, &var) {
            (Some(raw), _) => (IGNORES.0, raw.to_string()),
            (None, Some(v)) => (IGNORES.1, v.to_string_lossy().into_owned()),
            (None, None) => return Ok(Self::default()),
        };
        let labels: Vec<&str> = raw.split(',').map(str::trim).collect();
        let bad =
            |l: &&str| l.is_empty() || l.chars().count() > 64 || l.chars().any(char::is_control);
        if labels.iter().any(bad) {
            return Err(ProfileError::RotateConfig(format!(
                "invalid rotate setting {name} {}: expected model names separated by commas",
                shown(&raw)
            )));
        }
        let leaked: Vec<&'static str> = labels
            .into_iter()
            .map(|l| &*Box::leak(l.to_owned().into_boxed_str()))
            .collect();
        Ok(Self(Box::leak(leaked.into_boxed_slice())))
    }

    /// Whether `label` is one of the named models.
    pub fn contains(self, label: &str) -> bool {
        self.0.iter().any(|l| l.eq_ignore_ascii_case(label))
    }

    /// Whether no model is named.
    pub fn is_empty(self) -> bool {
        self.0.is_empty()
    }

    /// A set naming `labels`, for tests.
    #[cfg(test)]
    pub fn of(labels: &'static [&'static str]) -> Self {
        Self(labels)
    }
}

impl std::fmt::Display for ModelSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0.join(","))
    }
}
