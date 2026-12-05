//! Student study ecosystem: FSRS-5 spaced repetition, Anki `.apkg`, Feynman mode, OCR line prep & CAS.
//!
//! Owned by Dev B (Süleyman). See `docs/specs/08_audio_ocr_ai_math_and_study.md` (`T-039`, `T-041`, `T-042`).

/// Learning states for an FSRS-5 spaced-repetition flashcard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardState {
    New,
    Learning,
    Review,
    Relearning,
    Suspended,
}

/// Minimal flashcard scheduling header expanded in `T-042`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FsrsCard {
    pub state: CardState,
    pub stability_days: f32,
    pub difficulty: f32,
}

impl Default for FsrsCard {
    fn default() -> Self {
        Self {
            state: CardState::New,
            stability_days: 0.0,
            difficulty: 5.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_fsrs_card_starts_in_new_state() {
        let card = FsrsCard::default();
        assert_eq!(card.state, CardState::New);
    }
}
