//! ChangeLanguage transform — switch the pitch language used for LilyPond output.
//!
//! # Idempotency
//! `change_language(&change_language(s, L), L) == change_language(s, L)`.

use crate::ir::language::PitchLanguage;
use crate::ir::score::Score;

/// Change the pitch language stored in score metadata.
pub fn change_language(score: &Score, target: PitchLanguage) -> Score {
    let mut result = score.clone();
    result.metadata.pitch_language = Some(target);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::language::PitchLanguage;
    use crate::ir::score::Score;

    #[test]
    fn change_language_basic() {
        let score = Score::new();
        let result = change_language(&score, PitchLanguage::Italiano);
        assert_eq!(
            result.metadata.pitch_language,
            Some(PitchLanguage::Italiano)
        );
    }

    #[test]
    fn change_language_idempotent() {
        let score = Score::new();
        let once = change_language(&score, PitchLanguage::Deutsch);
        let twice = change_language(&once, PitchLanguage::Deutsch);
        assert_eq!(once, twice);
    }

    #[test]
    fn change_language_no_mutation() {
        let score = Score::new();
        let original = score.clone();
        let _ = change_language(&score, PitchLanguage::Espanol);
        assert_eq!(score, original, "input must not be mutated");
    }

    #[test]
    fn change_language_overwrite() {
        let mut score = Score::new();
        score.metadata.pitch_language = Some(PitchLanguage::English);
        let result = change_language(&score, PitchLanguage::Nederlands);
        assert_eq!(
            result.metadata.pitch_language,
            Some(PitchLanguage::Nederlands)
        );
    }
}
