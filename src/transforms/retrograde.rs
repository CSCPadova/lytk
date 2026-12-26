//! Retrograde transform — reverse the order of voice elements within each voice.
//!
//! This reverses the temporal ordering of notes, rests, and chords in every
//! voice of every measure, producing a time-reversed version of the music.
//!
//! # Idempotency
//! Retrograde is self-inverse: `R(R(x)) == x`.

use crate::ir::articulation::{BeamValue, StartStop, SyllabicType};
use crate::ir::direction::{OctaveShiftType, PedalType};
use crate::ir::duration::Frac;
use crate::ir::note::VoiceElement;
use crate::ir::score::Score;

/// Functional API: reverse all voice elements and measure order.
pub fn retrograde(score: &Score) -> Score {
    let mut result = score.clone();
    // A note's marks travel with it.
    crate::ir::marks::sink(&mut result);

    for part in result.parts_mut() {
        let forces = in_force(&part.measures);
        let mut contents: Vec<_> = part
            .measures
            .iter_mut()
            .map(|m| {
                (
                    std::mem::take(&mut m.voices),
                    std::mem::take(&mut m.directions),
                    std::mem::take(&mut m.harmonies),
                    std::mem::take(&mut m.figured_bass),
                    m.implicit,
                    m.senza_misura,
                    m.multi_measure_rest,
                    m.measure_repeat,
                )
            })
            .collect();
        contents.reverse();
        for (
            measure,
            (
                voices,
                directions,
                harmonies,
                figured_bass,
                implicit,
                senza_misura,
                multi_measure_rest,
                measure_repeat,
            ),
        ) in part.measures.iter_mut().zip(contents)
        {
            measure.voices = voices;
            measure.directions = directions;
            measure.harmonies = harmonies;
            measure.figured_bass = figured_bass;
            measure.implicit = implicit;
            measure.senza_misura = senza_misura;
            measure.multi_measure_rest = multi_measure_rest;
            measure.measure_repeat = measure_repeat;
        }

        for measure in &mut part.measures {
            let zero = Frac::from_integer(0);
            let len = measure.content_length();
            for d in &mut measure.directions {
                if d.clef.is_none() && d.offset > zero {
                    d.offset = (len - d.offset).max(zero);
                }
                if let Some(p) = &mut d.pedal {
                    p.pedal_type = match p.pedal_type {
                        PedalType::Start => PedalType::Stop,
                        PedalType::Stop => PedalType::Start,
                        other => other,
                    };
                }
                if let Some(o) = &mut d.octave_shift {
                    o.shift_type = match o.shift_type {
                        OctaveShiftType::Up | OctaveShiftType::Down => OctaveShiftType::Stop,
                        other => other,
                    };
                }
            }
            for h in &mut measure.harmonies {
                if h.offset > zero {
                    h.offset = (len - h.offset).max(zero);
                }
            }
            for fb in &mut measure.figured_bass {
                if fb.offset > zero {
                    fb.offset = (len - fb.offset).max(zero);
                }
            }
            for voice in &mut measure.voices {
                voice.elements.reverse();
                reanchor_graces(&mut voice.elements);
                for elem in &mut voice.elements {
                    swap_pairings(elem);
                }
            }
        }
        reattribute(&mut part.measures, forces);
        // Update pickup status: if the new first bar is shorter than its meter
        // (and there are multiple bars), it becomes the pickup; the old pickup
        // (now last) is no longer implicit.
        if part.measures.len() > 1 {
            if let Some(meter) = part.measures[0]
                .attributes
                .as_ref()
                .and_then(|a| a.time.as_ref())
                .map(|t| t.beats_fraction())
            {
                let first_len = part.measures[0].content_length();
                part.measures[0].implicit = first_len > Frac::from_integer(0)
                    && first_len < meter
                    && !part.measures[0].senza_misura;
                if let Some(last) = part.measures.last_mut() {
                    last.implicit = false;
                }
            }
        }
    }
    // Keep score.metadata.partial_duration in sync with the new first bar.
    let new_partial = result.parts().first().and_then(|part| {
        if part.measures.len() <= 1 {
            return None;
        }
        let m0 = &part.measures[0];
        if !m0.implicit || m0.senza_misura {
            return None;
        }
        let len = m0.content_length();
        (len > Frac::from_integer(0)).then(|| crate::ir::duration::Duration::new(len))
    });
    if result.metadata.partial_duration.is_some() || new_partial.is_some() {
        result.metadata.partial_duration = new_partial;
    }
    crate::ir::marks::hoist(&mut result);
    result
}

/// What is in force in a bar: key, meter, transposition, and each staff's
/// clef at the bar's start and at its end.
#[derive(Clone, Default, PartialEq)]
struct Force {
    key: Option<crate::ir::measure::KeySignature>,
    time: Option<crate::ir::measure::TimeSignature>,
    transpose: Option<crate::ir::measure::Transpose>,
    clefs_at_start: std::collections::BTreeMap<u8, crate::ir::measure::Clef>,
    clefs_at_end: std::collections::BTreeMap<u8, crate::ir::measure::Clef>,
}

fn in_force(measures: &[crate::ir::measure::Measure]) -> Vec<Force> {
    let mut now = Force::default();
    measures
        .iter()
        .map(|m| {
            if let Some(a) = &m.attributes {
                now.key = a.key.or(now.key);
                now.time = a.time.clone().or(now.time.take());
                now.transpose = a.transpose.or(now.transpose);
                now.clefs_at_end
                    .extend(a.clefs.iter().map(|(s, c)| (*s, *c)));
            }
            now.clefs_at_start = now.clefs_at_end.clone();
            let mut changes: Vec<_> = m
                .directions
                .iter()
                .filter_map(|d| Some((d.offset, d.staff.max(1), d.clef?)))
                .collect();
            changes.sort_by_key(|c| c.0);
            now.clefs_at_end
                .extend(changes.into_iter().map(|(_, s, c)| (s, c)));
            now.clone()
        })
        .collect()
}

/// Give each reversed bar (holding the music of bar `n - 1 - i`) what was in
/// force there, written where it changes: a bar starts with the clef its
/// music ended with, and a clef change inside it swaps places with the
/// music around it.
fn reattribute(measures: &mut [crate::ir::measure::Measure], forces: Vec<Force>) {
    let n = measures.len();
    let mut before: Option<Force> = None;
    for (i, m) in measures.iter_mut().enumerate() {
        let f = &forces[n - 1 - i];
        let len = m.content_length();
        // Clef changes inside the bar: at the mirrored place, back to the
        // clef before them.
        let mut changes: Vec<(Frac, u8, crate::ir::measure::Clef)> = m
            .directions
            .iter()
            .filter_map(|d| Some((d.offset, d.staff.max(1), d.clef?)))
            .collect();
        changes.sort_by_key(|c| c.0);
        let mut current = f.clefs_at_start.clone();
        let mut mirrored = Vec::new();
        for (at, staff, clef) in changes {
            // A staff with no clef yet is in the treble clef.
            let old = current.get(&staff).copied().unwrap_or_default();
            mirrored.push((len - at, staff, old));
            current.insert(staff, clef);
        }
        m.directions.retain(|d| d.clef.is_none());
        for (at, staff, clef) in mirrored {
            m.directions.push(crate::ir::direction::Direction {
                offset: at,
                staff,
                clef: Some(clef),
                ..Default::default()
            });
        }
        let prev = before.as_ref();
        let key = f.key.filter(|k| prev.is_none_or(|p| p.key != Some(*k)));
        let time = f
            .time
            .clone()
            .filter(|t| prev.is_none_or(|p| p.time.as_ref() != Some(t)));
        let transpose = f
            .transpose
            .filter(|t| prev.is_none_or(|p| p.transpose != Some(*t)));
        // The bar starts with the clef its music ended with; the bar before
        // ended (reversed) with the clef its music started with.
        let clefs: std::collections::HashMap<u8, crate::ir::measure::Clef> = f
            .clefs_at_end
            .iter()
            .filter(|(s, c)| prev.is_none_or(|p| p.clefs_at_start.get(s) != Some(c)))
            .map(|(s, c)| (*s, *c))
            .collect();
        let changes = key.is_some() || time.is_some() || transpose.is_some() || !clefs.is_empty();
        if changes || m.attributes.is_some() {
            let attrs = m.attributes.get_or_insert_with(Default::default);
            (attrs.key, attrs.time, attrs.transpose, attrs.clefs) = (key, time, transpose, clefs);
        }
        before = Some(f.clone());
    }
}

/// After reversal a grace run trails its principal; put it back in front
/// (in original order). Graces at the very start (a trailing grace forward,
/// e.g. `\afterGrace`) are left alone.
fn reanchor_graces(elements: &mut Vec<VoiceElement>) {
    let is_grace = |e: &VoiceElement| e.is_grace();
    let old = std::mem::take(elements);
    let mut out: Vec<VoiceElement> = Vec::with_capacity(old.len());
    let mut iter = old.into_iter().peekable();
    while let Some(e) = iter.next() {
        if is_grace(&e) {
            out.push(e); // leading grace: no principal before it
            continue;
        }
        let mut run: Vec<VoiceElement> = Vec::new();
        while iter.peek().is_some_and(is_grace) {
            run.push(iter.next().unwrap());
        }
        if run.is_empty() {
            out.push(e);
        } else {
            run.reverse();
            out.extend(run);
            out.push(e);
        }
    }
    *elements = out;
}

/// Swap Start↔Stop on paired events (ties, slurs, tuplet brackets, beams)
/// so every pair still opens before it closes in the reversed timeline; a
/// beam's hooks turn round too.
fn swap_pairings(elem: &mut VoiceElement) {
    let flip = |t: &mut StartStop| {
        *t = match *t {
            StartStop::Start => StartStop::Stop,
            StartStop::Stop => StartStop::Start,
            StartStop::Continue => StartStop::Continue,
        }
    };
    if let VoiceElement::Rest(r) = elem {
        if let Some(t) = &mut r.tuplet {
            flip(&mut t.tuplet_type);
        }
    }
    for n in elem.notes_mut() {
        for tie in &mut n.ties {
            flip(&mut tie.tie_type);
        }
        for slur in &mut n.slurs {
            flip(&mut slur.slur_type);
        }
        if let Some(t) = &mut n.tuplet {
            flip(&mut t.tuplet_type);
        }
        if let Some(g) = &mut n.glissando {
            flip(g);
        }
        if let Some(s) = &mut n.slide {
            flip(s);
        }
        if n.two_note_tremolo {
            n.tremolo_start = !n.tremolo_start;
        }
        // A word's last syllable now begins it.
        for l in &mut n.lyrics {
            l.syllabic = match l.syllabic {
                SyllabicType::Begin => SyllabicType::End,
                SyllabicType::End => SyllabicType::Begin,
                other => other,
            };
        }
        for b in &mut n.beams {
            b.beam_type = match b.beam_type {
                BeamValue::Begin => BeamValue::End,
                BeamValue::End => BeamValue::Begin,
                BeamValue::ForwardHook => BeamValue::BackwardHook,
                BeamValue::BackwardHook => BeamValue::ForwardHook,
                other => other,
            };
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn keys_and_clefs_go_with_their_music() {
        use crate::adapters::ly_to_ir::LyToIrAdapter;
        use crate::adapters::ToIrAdapter;
        use crate::ir::measure::ClefSign;
        let score = LyToIrAdapter::new()
            .convert_str(r"{ \key g \major g'1 | \key f \major f'2 \clef bass f2 }")
            .unwrap();
        let r = retrograde(&score);
        let m = &r.parts()[0].measures;
        let attrs = |i: usize| m[i].attributes.clone().unwrap_or_default();
        // Bar 1 holds the F-major bar, which ended in the bass clef; its
        // clef change comes back to the treble clef halfway.
        assert_eq!(attrs(0).key.map(|k| k.fifths), Some(-1));
        assert_eq!(attrs(0).clefs.get(&1).map(|c| c.sign), Some(ClefSign::F));
        let change: Vec<_> = m[0]
            .directions
            .iter()
            .filter_map(|d| Some((d.offset, d.clef?.sign)))
            .collect();
        assert_eq!(change, [(Frac::new(1, 2), ClefSign::G)]);
        // Bar 2 holds the G-major bar, in the treble clef already in force.
        assert_eq!(attrs(1).key.map(|k| k.fifths), Some(1));
        assert!(attrs(1).clefs.is_empty());
    }

    use super::*;
    use crate::ir::duration::Duration;
    use crate::ir::measure::Measure;
    use crate::ir::note::{Note, VoiceElement};
    use crate::ir::pitch::{Pitch, PitchStep};
    use crate::ir::score::{Score, ScoreChild};
    use crate::ir::voice::Voice;
    use crate::ir::Part;

    fn make_three_note_score() -> Score {
        let n1 = Note::new(Pitch::new(PitchStep::C, 4), Duration::quarter());
        let n2 = Note::new(Pitch::new(PitchStep::D, 4), Duration::quarter());
        let n3 = Note::new(Pitch::new(PitchStep::E, 4), Duration::quarter());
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
            attributes: None,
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

    fn extract_pitches(score: &Score) -> Vec<PitchStep> {
        let parts = score.parts();
        parts[0].measures[0].voices[0]
            .elements
            .iter()
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(n.pitch.step),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn retrograde_basic() {
        let score = make_three_note_score();
        let result = retrograde(&score);
        let pitches = extract_pitches(&result);
        assert_eq!(pitches, vec![PitchStep::E, PitchStep::D, PitchStep::C]);
    }

    #[test]
    fn retrograde_self_inverse() {
        let score = make_three_note_score();
        let doubled = retrograde(&retrograde(&score));
        let orig_pitches = extract_pitches(&score);
        let round_pitches = extract_pitches(&doubled);
        assert_eq!(orig_pitches, round_pitches, "retrograde is self-inverse");
    }

    #[test]
    fn retrograde_no_mutation() {
        let score = make_three_note_score();
        let original = score.clone();
        let _ = retrograde(&score);
        assert_eq!(score, original, "input must not be mutated");
    }

    #[test]
    fn retrograde_empty_score() {
        let score = Score::new();
        let result = retrograde(&score);
        assert_eq!(result, score);
    }
}

/// Regression tests (review R4): retrograde must keep the score playable —
/// attributes stay at the (new) start, tie/slur/tuplet pairing still opens
/// before it closes, grace notes still precede their principal.
#[cfg(test)]
mod structure_tests {
    use super::*;
    use crate::ir::articulation::{StartStop, TieEvent, TupletDisplay};
    use crate::ir::duration::Duration;
    use crate::ir::measure::{KeyMode, KeySignature, Measure, MeasureAttributes, TimeSignature};
    use crate::ir::note::{Note, VoiceElement};
    use crate::ir::pitch::{Pitch, PitchStep};
    use crate::ir::score::{Score, ScoreChild};
    use crate::ir::voice::Voice;
    use crate::ir::Part;

    fn note(step: PitchStep) -> Note {
        Note::new(Pitch::new(step, 4), Duration::quarter())
    }

    fn score_of(measures: Vec<Measure>) -> Score {
        let mut part = Part::new("P1");
        part.measures = measures;
        let mut score = Score::new();
        score.children.push(ScoreChild::Part(part));
        score
    }

    fn measure_of(number: u32, notes: Vec<Note>) -> Measure {
        let mut m = Measure::new(number);
        m.voices.push(Voice {
            number: 1,
            elements: notes
                .into_iter()
                .map(|n| VoiceElement::Note(Box::new(n)))
                .collect(),
        });
        m
    }

    #[test]
    fn attributes_stay_on_first_measure() {
        let mut m1 = measure_of(1, vec![note(PitchStep::C), note(PitchStep::D)]);
        m1.attributes = Some(MeasureAttributes {
            key: Some(KeySignature {
                fifths: 2,
                mode: KeyMode::Major,
            }),
            time: Some(TimeSignature::default()),
            ..MeasureAttributes::default()
        });
        let m2 = measure_of(2, vec![note(PitchStep::E), note(PitchStep::F)]);
        let result = retrograde(&score_of(vec![m1, m2]));
        let measures = &result.parts()[0].measures;
        assert!(
            measures[0].attributes.is_some(),
            "reversed score must still declare key/time up front"
        );
        assert!(measures[1].attributes.is_none());
        // Content is reversed: F E | D C.
        let steps: Vec<_> = measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(n.pitch.step),
                _ => None,
            })
            .collect();
        assert_eq!(
            steps,
            vec![PitchStep::F, PitchStep::E, PitchStep::D, PitchStep::C]
        );
    }

    #[test]
    fn tie_pairing_is_swapped() {
        let mut n1 = note(PitchStep::C);
        n1.ties.push(TieEvent {
            tie_type: StartStop::Start,
        });
        let mut n2 = note(PitchStep::C);
        n2.ties.push(TieEvent {
            tie_type: StartStop::Stop,
        });
        let result = retrograde(&score_of(vec![measure_of(1, vec![n1, n2])]));
        let elems = &result.parts()[0].measures[0].voices[0].elements;
        let tie_of = |e: &VoiceElement| match e {
            VoiceElement::Note(n) => n.ties[0].tie_type,
            _ => panic!("expected note"),
        };
        assert_eq!(tie_of(&elems[0]), StartStop::Start, "chain must open first");
        assert_eq!(tie_of(&elems[1]), StartStop::Stop);
    }

    #[test]
    fn tuplet_markers_are_swapped() {
        let mut n1 = note(PitchStep::C);
        n1.tuplet = Some(TupletDisplay {
            tuplet_type: StartStop::Start,
            bracket: true,
            show_number: Some(crate::ir::articulation::ShowNumber::Actual),
        });
        let mut n3 = note(PitchStep::E);
        n3.tuplet = Some(TupletDisplay {
            tuplet_type: StartStop::Stop,
            bracket: true,
            show_number: Some(crate::ir::articulation::ShowNumber::Actual),
        });
        let result = retrograde(&score_of(vec![measure_of(
            1,
            vec![n1, note(PitchStep::D), n3],
        )]));
        let elems = &result.parts()[0].measures[0].voices[0].elements;
        let tuplet_of = |e: &VoiceElement| match e {
            VoiceElement::Note(n) => n.tuplet.as_ref().map(|t| t.tuplet_type),
            _ => None,
        };
        assert_eq!(tuplet_of(&elems[0]), Some(StartStop::Start));
        assert_eq!(tuplet_of(&elems[2]), Some(StartStop::Stop));
    }

    #[test]
    fn grace_notes_stay_before_their_principal() {
        let mut g = note(PitchStep::B);
        g.is_grace = true;
        let result = retrograde(&score_of(vec![measure_of(
            1,
            vec![note(PitchStep::C), g, note(PitchStep::D)],
        )]));
        let elems = &result.parts()[0].measures[0].voices[0].elements;
        let flags: Vec<(PitchStep, bool)> = elems
            .iter()
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some((n.pitch.step, n.is_grace)),
                _ => None,
            })
            .collect();
        assert_eq!(
            flags,
            vec![
                (PitchStep::B, true),  // grace still precedes its principal
                (PitchStep::D, false), // reversed principal order: D then C
                (PitchStep::C, false),
            ]
        );
    }

    #[test]
    fn structural_retrograde_is_self_inverse() {
        let mut m1 = measure_of(1, vec![note(PitchStep::C), note(PitchStep::D)]);
        m1.attributes = Some(MeasureAttributes::default());
        let mut g = note(PitchStep::B);
        g.is_grace = true;
        let mut tied = note(PitchStep::E);
        tied.ties.push(TieEvent {
            tie_type: StartStop::Start,
        });
        let m2 = measure_of(2, vec![g, tied, note(PitchStep::F)]);
        let score = score_of(vec![m1, m2]);
        assert_eq!(retrograde(&retrograde(&score)), score);
    }
}
