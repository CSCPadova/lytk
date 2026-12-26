//! Transpose transform — shift all pitches by N semitones.
//!
//! Also updates key signatures on the circle of fifths.
//!
//! # Idempotency
//! `Transpose(n)` applied twice equals one application of `Transpose(n)` only
//! when `n == 0`. For non-zero values, Transpose is *invertible* instead:
//! `Transpose(-n)(Transpose(n)(x)) == x`.

use crate::ir::interval::Interval;
use crate::ir::measure::KeySignature;
use crate::ir::pitch::{respell, Alter, Pitch};
use crate::ir::score::Score;

/// How to transpose: a fixed chromatic distance, or a spelling-correct interval.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransposeMode {
    /// Shift every pitch by a fixed number of semitones (nearest-natural spelling).
    Chromatic(i32),
    /// Shift by a named/diatonic interval, preserving correct enharmonic spelling.
    Diatonic(Interval),
}

impl TransposeMode {
    fn is_identity(self) -> bool {
        match self {
            TransposeMode::Chromatic(n) => n == 0,
            TransposeMode::Diatonic(iv) => iv.diatonic == 0 && iv.chromatic == 0,
        }
    }

    /// Transpose a pitch. `fifths` is the *target* key's circle-of-fifths
    /// position, used to respell chromatic results (C major +3 must yield
    /// e-flat under the E-flat signature, not d-sharp). Microtonal pitches
    /// are exempt from respelling (it would round them to semitones).
    fn apply_pitch(self, p: Pitch, fifths: i32, wrapped: bool) -> Pitch {
        match self {
            TransposeMode::Chromatic(n) => {
                let t = p.transposed(n);
                if p.alter.is_integer() {
                    respell(t, fifths)
                } else {
                    t
                }
            }
            TransposeMode::Diatonic(iv) => {
                let t = p.transpose_diatonic(iv.diatonic, iv.chromatic);
                if wrapped && t.alter.is_integer() {
                    respell(t, fifths)
                } else {
                    t
                }
            }
        }
    }

    /// Transpose a key signature, returning `(new_key, enharmonically_wrapped)`.
    fn apply_key(self, key: KeySignature) -> (KeySignature, bool) {
        match self {
            TransposeMode::Chromatic(n) => (transpose_key(key, n), false),
            TransposeMode::Diatonic(iv) => {
                let delta = 7 * iv.chromatic - 12 * iv.diatonic;
                let mut fifths = key.fifths as i32 + delta;
                let mut wrapped = false;
                while fifths > 7 {
                    fifths -= 12;
                    wrapped = true;
                }
                while fifths < -7 {
                    fifths += 12;
                    wrapped = true;
                }
                (
                    KeySignature {
                        fifths: fifths as i8,
                        mode: key.mode,
                    },
                    wrapped,
                )
            }
        }
    }

    fn default_target_fifths(self) -> i32 {
        self.apply_key(KeySignature {
            fifths: 0,
            mode: crate::ir::measure::KeyMode::Major,
        })
        .0
        .fifths as i32
    }
}

fn apply_transpose(score: &Score, mode: TransposeMode) -> Score {
    if mode.is_identity() {
        return score.clone();
    }

    let mut result = score.clone();

    for part in result.parts_mut() {
        let mut cur_fifths = mode.default_target_fifths();
        let mut wrapped = false;
        for measure in &mut part.measures {
            if let Some(attrs) = &mut measure.attributes {
                if let Some(key) = &mut attrs.key {
                    let (new_key, did_wrap) = mode.apply_key(*key);
                    *key = new_key;
                    cur_fifths = key.fifths as i32;
                    wrapped = did_wrap;
                }
            }

            for harmony in &mut measure.harmonies {
                transpose_harmony(harmony, mode, cur_fifths, wrapped);
            }

            for voice in &mut measure.voices {
                for elem in &mut voice.elements {
                    for n in elem.notes_mut() {
                        n.pitch = mode.apply_pitch(n.pitch, cur_fifths, wrapped);
                    }
                }
            }
        }
    }

    result
}

/// Transpose a chord symbol's root and bass by the same rule as the notes.
fn transpose_harmony(
    h: &mut crate::ir::harmony::Harmony,
    mode: TransposeMode,
    fifths: i32,
    wrapped: bool,
) {
    transpose_chord_pitch(&mut h.root, mode, fifths, wrapped);
    if let Some(bass) = &mut h.bass {
        transpose_chord_pitch(bass, mode, fifths, wrapped);
    }
}

fn transpose_chord_pitch(
    cp: &mut crate::ir::harmony::ChordPitch,
    mode: TransposeMode,
    fifths: i32,
    wrapped: bool,
) {
    if cp.alter.fract() != 0.0 {
        return; // microtonal chord root — leave untouched
    }
    let p = Pitch::with_alter(cp.step, Alter::from_integer(cp.alter as i32), 4);
    let t = mode.apply_pitch(p, fifths, wrapped);
    cp.step = t.step;
    cp.alter = *t.alter.numer() as f64 / *t.alter.denom() as f64;
}

/// Functional API: chromatic transposition by `semitones`.
pub fn transpose(score: &Score, semitones: i32) -> Score {
    apply_transpose(score, TransposeMode::Chromatic(semitones))
}

/// Functional API: spelling-correct transposition by a diatonic interval.
pub fn transpose_interval(score: &Score, interval: Interval) -> Score {
    apply_transpose(score, TransposeMode::Diatonic(interval))
}

/// Transpose a score so its tonic becomes `target_tonic`, choosing the nearest
/// direction (≤ a tritone). The interval is computed from the score's first key
/// signature (respecting its mode — e.g. A minor's tonic is A, not C); key
/// signatures shift with it, and any internal key changes move by the same
/// interval. Mode is preserved.
pub fn transpose_to_key(score: &Score, target_tonic: Pitch) -> Score {
    let source = first_key(score).unwrap_or_default();
    let iv = to_key_interval(source, target_tonic);
    transpose_interval(score, iv)
}

/// The nearest-direction (at most a tritone) interval from `source`'s tonic
/// (mode-aware) to `target_tonic`.
fn to_key_interval(source: KeySignature, target_tonic: Pitch) -> Interval {
    let (step, alter) = source.tonic();
    let from = Pitch::with_alter(step, Alter::from_integer(alter), 4);
    let to = Pitch::with_alter(target_tonic.step, target_tonic.alter, 4);
    let mut iv = Interval::between(&from, &to);
    while iv.chromatic > 6 {
        iv = Interval::new(iv.diatonic - 7, iv.chromatic - 12);
    }
    while iv.chromatic < -6 {
        iv = Interval::new(iv.diatonic + 7, iv.chromatic + 12);
    }
    iv
}

/// The first key signature found in the score, if any.
fn first_key(score: &Score) -> Option<KeySignature> {
    score.parts().iter().find_map(|part| {
        part.measures
            .iter()
            .find_map(|m| m.attributes.as_ref().and_then(|a| a.key))
    })
}

/// Transpose a key signature on the circle of fifths.
///
/// Each semitone maps to a number of fifths steps; every entry in the table
/// below is already within the valid -7..=7 range, so no clamping is needed.
fn transpose_key(key: KeySignature, semitones: i32) -> KeySignature {
    // Semitone-to-fifths mapping, the key with fewer accidentals: C→0,
    // Db→-5 (not C#, 7), D→2, Eb→-3, E→4, F→-1, F#→6 (as many as Gb),
    // G→1, Ab→-4, A→3, Bb→-2, B→5 (not Cb, -7).
    const SEMITONE_TO_FIFTHS: [i32; 12] = [0, -5, 2, -3, 4, -1, 6, 1, -4, 3, -2, 5];

    // Current root pitch in semitones from C (based on fifths position).
    let current_semitones = fifths_to_semitones(key.fifths as i32);
    let target_semitones = (current_semitones + semitones).rem_euclid(12) as usize;

    KeySignature {
        fifths: SEMITONE_TO_FIFTHS[target_semitones] as i8,
        mode: key.mode,
    }
}

/// Convert fifths position to semitones from C.
fn fifths_to_semitones(fifths: i32) -> i32 {
    // Each fifth = 7 semitones (mod 12)
    (fifths * 7).rem_euclid(12)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::duration::Duration;
    use crate::ir::interval::Interval;
    use crate::ir::measure::{KeyMode, KeySignature, Measure, MeasureAttributes};
    use crate::ir::note::{Note, VoiceElement};
    use crate::ir::pitch::{Alter, Pitch, PitchStep};
    use crate::ir::score::{Score, ScoreChild};
    use crate::ir::voice::Voice;
    use crate::ir::Part;
    use std::collections::HashMap;

    fn make_test_score() -> Score {
        let attrs = MeasureAttributes {
            divisions: 4,
            key: Some(KeySignature {
                fifths: 0,
                mode: KeyMode::Major,
            }),
            time: None,
            clefs: HashMap::new(),
            transpose: None,
            staves: None,
            staff_lines: None,
        };
        let n1 = Note::new(Pitch::new(PitchStep::C, 4), Duration::quarter());
        let n2 = Note::new(Pitch::new(PitchStep::E, 4), Duration::quarter());
        let n3 = Note::new(Pitch::new(PitchStep::G, 4), Duration::quarter());
        let voice = Voice {
            number: 1,
            elements: vec![
                VoiceElement::Note(Box::new(n1)),
                VoiceElement::Note(Box::new(n2)),
                VoiceElement::Note(Box::new(n3)),
            ],
        };
        let measure = Measure {
            number: 1,
            number_label: None,
            implicit: false,
            senza_misura: false,
            width: None,
            attributes: Some(attrs),
            left_barline: None,
            right_barline: None,
            directions: vec![],
            harmonies: vec![],
            figured_bass: vec![],
            print_object: true,
            multi_measure_rest: None,
            measure_repeat: None,
            voices: vec![voice],
        };
        let mut part = Part::new("P1");
        part.measures.push(measure);
        let mut score = Score::new();
        score.children.push(ScoreChild::Part(part));
        score
    }

    #[test]
    fn transpose_basic() {
        let score = make_test_score();
        let result = transpose(&score, 2); // up major 2nd

        let parts = result.parts();
        let notes: Vec<_> = parts[0].measures[0].voices[0]
            .elements
            .iter()
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(&n.pitch),
                _ => None,
            })
            .collect();

        assert_eq!(notes[0].step, PitchStep::D);
        assert_eq!(notes[1].step, PitchStep::F); // E + 2 semitones -> F# actually
        assert_eq!(notes[2].step, PitchStep::A);
    }

    #[test]
    fn transpose_no_mutation() {
        let score = make_test_score();
        let original = score.clone();
        let _ = transpose(&score, 5);
        assert_eq!(score, original, "input must not be mutated");
    }

    #[test]
    fn transpose_zero_is_identity() {
        let score = make_test_score();
        let result = transpose(&score, 0);
        assert_eq!(result, score);
    }

    #[test]
    fn transpose_roundtrip() {
        let score = make_test_score();
        let up = transpose(&score, 5);
        let restored = transpose(&up, -5);

        let orig_parts = score.parts();
        let rest_parts = restored.parts();
        let orig_notes: Vec<_> = orig_parts[0].measures[0].voices[0]
            .elements
            .iter()
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(n.pitch.midi_number()),
                _ => None,
            })
            .collect();
        let rest_notes: Vec<_> = rest_parts[0].measures[0].voices[0]
            .elements
            .iter()
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(n.pitch.midi_number()),
                _ => None,
            })
            .collect();

        assert_eq!(
            orig_notes, rest_notes,
            "transpose roundtrip must preserve MIDI numbers"
        );
    }

    #[test]
    fn transpose_key_c_to_d() {
        let key = KeySignature {
            fifths: 0,
            mode: KeyMode::Major,
        };
        let result = transpose_key(key, 2); // C → D = 2 sharps
        assert_eq!(result.fifths, 2);
        assert_eq!(result.mode, KeyMode::Major);
    }

    #[test]
    fn transposition_picks_the_key_with_fewer_accidentals() {
        // G major up a tritone: D-flat (5 flats), not C-sharp (7 sharps).
        let g = KeySignature {
            fifths: 1,
            mode: KeyMode::Major,
        };
        assert_eq!(transpose_key(g, 6).fifths, -5);
        // E minor (one sharp) up a semitone: F minor (4 flats).
        let e_minor = KeySignature {
            fifths: 1,
            mode: KeyMode::Minor,
        };
        assert_eq!(transpose_key(e_minor, 1).fifths, -4);
    }

    #[test]
    fn transpose_key_wraps() {
        let key = KeySignature {
            fifths: 6,
            mode: KeyMode::Major,
        };
        // F# major (6 sharps) + 1 semitone = G major (1 sharp)
        let result = transpose_key(key, 1);
        assert_eq!(result.fifths, 1);
    }

    #[test]
    fn transpose_to_key_minor_uses_minor_tonic() {
        // A minor (fifths = 0, mode = Minor) transposed to D → D minor (fifths = -1).
        let mut score = make_test_score();
        score.parts_mut()[0].measures[0]
            .attributes
            .as_mut()
            .unwrap()
            .key = Some(KeySignature {
            fifths: 0,
            mode: KeyMode::Minor,
        });
        let result = transpose_to_key(&score, Pitch::new(PitchStep::D, 4));
        let key = result.parts()[0].measures[0]
            .attributes
            .as_ref()
            .unwrap()
            .key
            .unwrap();
        assert_eq!(key.fifths, -1, "A minor → D minor has 1 flat");
        assert_eq!(key.mode, KeyMode::Minor);
    }

    #[test]
    fn transpose_diatonic_wrap_respells_notes_to_wrapped_key() {
        // F# major (6 sharps) + M2 wraps to Ab major (-4 flats): notes respell to flats.
        let mut score = make_test_score();
        score.parts_mut()[0].measures[0]
            .attributes
            .as_mut()
            .unwrap()
            .key = Some(KeySignature {
            fifths: 6,
            mode: KeyMode::Major,
        });
        score.parts_mut()[0].measures[0].voices[0].elements =
            vec![VoiceElement::Note(Box::new(Note::new(
                Pitch::with_alter(PitchStep::F, Alter::from_integer(1), 4),
                Duration::quarter(),
            )))];
        let result = transpose_interval(&score, Interval::from_name("M2").unwrap());
        let m = &result.parts()[0].measures[0];
        assert_eq!(m.attributes.as_ref().unwrap().key.unwrap().fifths, -4);
        let p = m.voices[0].elements[0].notes()[0].pitch;
        assert_eq!((p.step, p.alter.to_integer()), (PitchStep::A, -1));
    }

    #[test]
    fn transpose_chromatic_preserves_microtones() {
        let mut score = make_test_score();
        score.parts_mut()[0].measures[0].voices[0].elements =
            vec![VoiceElement::Note(Box::new(Note::new(
                Pitch::with_alter(PitchStep::C, Alter::new(1, 2), 4),
                Duration::quarter(),
            )))];
        let result = transpose(&score, 2);
        let p = result.parts()[0].measures[0].voices[0].elements[0].notes()[0].pitch;
        assert_eq!(p.step, PitchStep::D);
        assert_eq!(p.alter, Alter::new(1, 2));
    }

    #[test]
    fn transpose_by_interval_spelling() {
        // C E G in C major, up a major third → E G# B in E major.
        let score = make_test_score();
        let result = transpose_interval(&score, Interval::from_name("M3").unwrap());
        let parts = result.parts();
        let notes: Vec<_> = parts[0].measures[0].voices[0]
            .elements
            .iter()
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(n.pitch),
                _ => None,
            })
            .collect();
        assert_eq!(notes[0].step, PitchStep::E);
        assert_eq!(notes[0].alter, Alter::from_integer(0));
        assert_eq!(notes[1].step, PitchStep::G);
        assert_eq!(notes[1].alter, Alter::from_integer(1)); // G#, not Ab
        assert_eq!(notes[2].step, PitchStep::B);
        // Key C major → E major (4 sharps).
        let key = parts[0].measures[0]
            .attributes
            .as_ref()
            .unwrap()
            .key
            .unwrap();
        assert_eq!(key.fifths, 4);
    }

    #[test]
    fn transpose_to_key_c_to_d() {
        let score = make_test_score(); // C major
        let result = transpose_to_key(&score, crate::ir::pitch::major_tonic(2)); // → D
        let parts = result.parts();
        let key = parts[0].measures[0]
            .attributes
            .as_ref()
            .unwrap()
            .key
            .unwrap();
        assert_eq!(key.fifths, 2); // D major
        let first = match &parts[0].measures[0].voices[0].elements[0] {
            VoiceElement::Note(n) => n.pitch,
            _ => panic!("expected note"),
        };
        assert_eq!(first.step, PitchStep::D); // C → D, up a major second (nearest)
    }
}

/// Regression tests (review R3): key-aware spelling, interval-derived key
/// signatures, and chord-symbol transposition.
#[cfg(test)]
mod spelling_tests {
    use super::*;
    use crate::ir::duration::Duration;
    use crate::ir::harmony::{ChordPitch, Harmony};
    use crate::ir::interval::Interval;
    use crate::ir::measure::{KeyMode, KeySignature, Measure, MeasureAttributes};
    use crate::ir::note::{Note, VoiceElement};
    use crate::ir::pitch::{Alter, Pitch, PitchStep};
    use crate::ir::score::{Score, ScoreChild};
    use crate::ir::voice::Voice;
    use crate::ir::Part;

    fn score_in_c(notes: &[(PitchStep, i32)]) -> Score {
        let mut measure = Measure::new(1);
        measure.attributes = Some(MeasureAttributes {
            key: Some(KeySignature {
                fifths: 0,
                mode: KeyMode::Major,
            }),
            ..MeasureAttributes::default()
        });
        measure.voices.push(Voice {
            number: 1,
            elements: notes
                .iter()
                .map(|&(s, a)| {
                    VoiceElement::Note(Box::new(Note::new(
                        Pitch::with_alter(s, Alter::from_integer(a), 4),
                        Duration::quarter(),
                    )))
                })
                .collect(),
        });
        let mut part = Part::new("P1");
        part.measures.push(measure);
        let mut score = Score::new();
        score.children.push(ScoreChild::Part(part));
        score
    }

    fn pitches(score: &Score) -> Vec<(PitchStep, i32)> {
        score.parts()[0].measures[0].voices[0]
            .elements
            .iter()
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some((n.pitch.step, n.pitch.alter.to_integer())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn chromatic_transpose_respells_for_flat_target_key() {
        // C major + 3 semitones = E-flat major: c e g → ees g bes,
        // NOT dis g ais (the canonical wrong-enharmonic case).
        let score = score_in_c(&[(PitchStep::C, 0), (PitchStep::E, 0), (PitchStep::G, 0)]);
        let result = transpose(&score, 3);
        let key = result.parts()[0].measures[0]
            .attributes
            .as_ref()
            .unwrap()
            .key
            .unwrap();
        assert_eq!(key.fifths, -3, "E-flat major");
        assert_eq!(
            pitches(&result),
            vec![(PitchStep::E, -1), (PitchStep::G, 0), (PitchStep::B, -1)],
            "black keys must follow the target key's flats"
        );
    }

    #[test]
    fn diatonic_key_signature_follows_the_interval() {
        // C major up a diminished fifth → G-flat major (6 flats), not F# (6 sharps).
        let score = score_in_c(&[(PitchStep::C, 0)]);
        let dim5 = Interval::from_name("d5").unwrap();
        let result = transpose_interval(&score, dim5);
        let key = result.parts()[0].measures[0]
            .attributes
            .as_ref()
            .unwrap()
            .key
            .unwrap();
        assert_eq!(key.fifths, -6, "d5 above C is G-flat, a flat key");
        // And the note spelling agrees with the signature.
        assert_eq!(pitches(&result), vec![(PitchStep::G, -1)]);

        // Augmented fourth → F-sharp major (6 sharps).
        let aug4 = Interval::from_name("A4").unwrap();
        let result = transpose_interval(&score, aug4);
        let key = result.parts()[0].measures[0]
            .attributes
            .as_ref()
            .unwrap()
            .key
            .unwrap();
        assert_eq!(key.fifths, 6, "A4 above C is F-sharp, a sharp key");
        assert_eq!(pitches(&result), vec![(PitchStep::F, 1)]);
    }

    #[test]
    fn transpose_moves_chord_symbols() {
        let mut score = score_in_c(&[(PitchStep::C, 0)]);
        if let ScoreChild::Part(part) = &mut score.children[0] {
            part.measures[0].harmonies.push(Harmony {
                root: ChordPitch {
                    step: crate::ir::pitch::PitchStep::C,
                    alter: 0.0,
                },
                kind: crate::ir::harmony::ChordKind::Major,
                bass: Some(ChordPitch {
                    step: crate::ir::pitch::PitchStep::E,
                    alter: 0.0,
                }),
                degrees: vec![],
                offset: crate::ir::duration::Frac::from_integer(0),
                function: None,
            });
        }
        // Chromatic +3 into E-flat major: C/E → Eb/G.
        let result = transpose(&score, 3);
        let h = &result.parts()[0].measures[0].harmonies[0];
        assert_eq!(
            (h.root.step.name(), h.root.alter),
            ("E", -1.0),
            "root C → Eb"
        );
        let bass = h.bass.as_ref().unwrap();
        assert_eq!((bass.step.name(), bass.alter), ("G", 0.0), "bass E → G");

        // Diatonic M2: C/E → D/F#.
        let result = transpose_interval(&score, Interval::from_name("M2").unwrap());
        let h = &result.parts()[0].measures[0].harmonies[0];
        assert_eq!((h.root.step.name(), h.root.alter), ("D", 0.0));
        let bass = h.bass.as_ref().unwrap();
        assert_eq!((bass.step.name(), bass.alter), ("F", 1.0));
    }
}
