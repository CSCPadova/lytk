//! Invert transform — mirror pitches around an axis pitch.
//!
//! # Idempotency
//! Invert is self-inverse: `invert(&invert(s, axis), axis) == s`.

use crate::ir::pitch::{Alter, Pitch};
use crate::ir::score::Score;

/// Invert all pitches around `axis` (reflecting the interval in semitones,
/// and negating any microtonal fractional alteration).
pub fn invert(score: &Score, axis: Pitch) -> Score {
    let mut result = score.clone();
    let axis_midi = axis.midi_number();

    for part in result.parts_mut() {
        for measure in &mut part.measures {
            for voice in &mut measure.voices {
                for elem in &mut voice.elements {
                    for n in elem.notes_mut() {
                        n.pitch = invert_pitch(n.pitch, axis_midi);
                    }
                }
            }
        }
    }

    result
}

/// Reflect a single pitch across `axis_midi`, negating any fractional alter so
/// microtonal pitches reflect symmetrically and remain self-inverse.
fn invert_pitch(pitch: Pitch, axis_midi: i32) -> Pitch {
    let int_alter = *pitch.alter.numer() / *pitch.alter.denom();
    let frac = pitch.alter - Alter::from_integer(int_alter);
    let mut reflected = pitch.transposed(2 * (axis_midi - pitch.midi_number()));
    if !frac.is_integer() {
        // `transposed` kept `+frac`; replace it with `-frac`.
        reflected.alter -= frac + frac;
    }
    reflected
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::duration::Duration;
    use crate::ir::measure::Measure;
    use crate::ir::note::{Note, VoiceElement};
    use crate::ir::pitch::{Pitch, PitchStep};
    use crate::ir::score::{Score, ScoreChild};
    use crate::ir::voice::Voice;
    use crate::ir::Part;

    fn make_score_with_pitches(pitches: &[Pitch]) -> Score {
        let mut voice = Voice::new(1);
        voice.elements = pitches
            .iter()
            .map(|p| VoiceElement::Note(Box::new(Note::new(*p, Duration::quarter()))))
            .collect();
        let mut measure = Measure::new(1);
        measure.voices.push(voice);
        let mut part = Part::new("P1");
        part.measures.push(measure);
        let mut score = Score::new();
        score.children.push(ScoreChild::Part(part));
        score
    }

    fn extract_midi(score: &Score) -> Vec<i32> {
        score.parts()[0].measures[0].voices[0]
            .elements
            .iter()
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(n.pitch.midi_number()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn invert_basic() {
        let score = make_score_with_pitches(&[
            Pitch::new(PitchStep::C, 4),
            Pitch::new(PitchStep::E, 4),
            Pitch::new(PitchStep::G, 4),
        ]);
        let result = invert(&score, Pitch::new(PitchStep::C, 4));
        assert_eq!(extract_midi(&result), vec![60, 56, 53]);
    }

    #[test]
    fn invert_self_inverse() {
        let score = make_score_with_pitches(&[
            Pitch::new(PitchStep::C, 4),
            Pitch::new(PitchStep::E, 4),
            Pitch::new(PitchStep::G, 4),
        ]);
        let axis = Pitch::new(PitchStep::C, 4);
        let doubled = invert(&invert(&score, axis), axis);
        assert_eq!(extract_midi(&score), extract_midi(&doubled));
    }

    #[test]
    fn invert_preserves_and_negates_microtones() {
        let p = Pitch::with_alter(PitchStep::C, Alter::new(1, 2), 4);
        let score = make_score_with_pitches(&[p]);
        let axis = Pitch::new(PitchStep::C, 4);
        let once = invert(&score, axis);
        let p_once = once.parts()[0].measures[0].voices[0].elements[0].notes()[0].pitch;
        assert_eq!(p_once.alter, Alter::new(-1, 2));
        let twice = invert(&once, axis);
        let p_twice = twice.parts()[0].measures[0].voices[0].elements[0].pitch_or_none();
        assert_eq!(p_twice.unwrap().alter, Alter::new(1, 2));
    }

    trait FirstPitch {
        fn pitch_or_none(&self) -> Option<Pitch>;
    }
    impl FirstPitch for VoiceElement {
        fn pitch_or_none(&self) -> Option<Pitch> {
            self.notes().first().map(|n| n.pitch)
        }
    }

    #[test]
    fn invert_no_mutation() {
        let score = make_score_with_pitches(&[Pitch::new(PitchStep::D, 5)]);
        let original = score.clone();
        let _ = invert(&score, Pitch::new(PitchStep::C, 4));
        assert_eq!(score, original);
    }

    #[test]
    fn invert_axis_note_unchanged() {
        let axis = Pitch::new(PitchStep::E, 4);
        let score = make_score_with_pitches(&[axis]);
        assert_eq!(
            extract_midi(&invert(&score, axis)),
            vec![axis.midi_number()]
        );
    }
}
