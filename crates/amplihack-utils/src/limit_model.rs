//! The models whose own limit Claude Code names (issues #3537, #3706): one
//! definition for the step's limit reader in amplihack-cli, the rotator's
//! per-model record and the limit-resume hook.
//!
//! Claude Code names its limit windows in one table (`seven_day_opus` "Opus
//! limit", `seven_day_sonnet` "Sonnet limit", `seven_day_overage_included`
//! "Fable limit") and prints a stop on one of them as "You've hit your
//! <name> · resets <time>". A spend limit that names one model's reset reads
//! "... · your <name> resets <time>". The set is closed: a model is read
//! from a message's words and never copied from them, so every line, record
//! and decision that names a model takes its fixed noun from here.

/// One model whose own limit a message can state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LimitModel {
    Fable,
    Opus,
    Sonnet,
}

impl LimitModel {
    /// Every model, in the order a reader tries them.
    pub const ALL: [Self; 3] = [Self::Fable, Self::Opus, Self::Sonnet];

    /// The model's name as a log line, a record or a usage label writes it.
    pub fn noun(self) -> &'static str {
        match self {
            Self::Fable => "Fable",
            Self::Opus => "Opus",
            Self::Sonnet => "Sonnet",
        }
    }

    /// The model whose limit `text` names, in either of the two forms
    /// Claude Code prints: "hit your <model> limit", or "your <model> limit
    /// resets" after another limit's name, as a spend limit on one model
    /// reads. Matched without regard to case; `None` when it names none.
    ///
    /// This reads any text it is given. Which text may be read is the
    /// caller's rule: the step reader takes only the harness's own message
    /// at its fixed position, and the hook takes Claude Code's own stop
    /// record.
    pub fn of(text: &str) -> Option<Self> {
        let lower = text.to_ascii_lowercase();
        Self::ALL.into_iter().find(|m| {
            let name = m.noun().to_ascii_lowercase();
            lower.contains(&format!("hit your {name} limit"))
                || lower.contains(&format!("your {name} limit resets"))
        })
    }

    /// The model `word` names: a whole word or usage label equal to a
    /// model's noun, compared without regard to ASCII case, as
    /// `--overflow-ignores-model-week` compares labels. `None` for anything
    /// else, a label that only contains a noun included.
    pub fn parse(word: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|m| m.noun().eq_ignore_ascii_case(word))
    }
}

#[cfg(test)]
mod tests {
    use super::LimitModel;

    #[test]
    fn a_stop_on_one_model_reads_as_that_model() {
        for m in LimitModel::ALL {
            let stop = format!("You've hit your {} limit \u{b7} resets 5pm (UTC)", m.noun());
            assert_eq!(LimitModel::of(&stop), Some(m));
            let spend = format!(
                "You've hit your org's monthly spend limit \u{b7} 5 of 5 used \u{b7} your {} limit resets Dec 6, 5pm (UTC)",
                m.noun()
            );
            assert_eq!(LimitModel::of(&spend), Some(m));
        }
    }

    #[test]
    fn a_limit_on_the_login_names_no_model() {
        for text in [
            "You've hit your session limit \u{b7} resets 4pm (UTC)",
            "You've hit your weekly limit \u{b7} resets Dec 5, 11pm (UTC)",
            "You've hit your individual spend limit \u{b7} your weekly limit resets Dec 6",
            "Fable limit reached \u{b7} continuing on another model",
        ] {
            assert_eq!(LimitModel::of(text), None);
        }
    }

    #[test]
    fn parse_takes_only_a_whole_noun_in_any_case() {
        assert_eq!(LimitModel::parse("fable"), Some(LimitModel::Fable));
        assert_eq!(LimitModel::parse("SONNET"), Some(LimitModel::Sonnet));
        assert_eq!(LimitModel::parse("Opus"), Some(LimitModel::Opus));
        for word in ["", "Fable 1", "Haiku", " fable"] {
            assert_eq!(LimitModel::parse(word), None);
        }
    }
}
