//! Note-based representation (EDT1).
//!
//! A piece is encoded as a flat, time-ordered list of note rows
//! `(onset, duration, pitch, velocity)`, where `onset` and `duration` are
//! integer time steps and `resolution` is the number of time steps per
//! quarter note. This mirrors `muspy`'s note representation.
//!
//! `to_note_array` flattens a [`Score`] to absolute time, unfolding repeats
//! and resolving simultaneity, grace notes, tuplets and ties. `from_note_array`
//! reconstructs a [`Score`] whose flattening reproduces the same rows exactly.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::adapters::dynamics_velocity::{
    lilypond_dynamic, lilypond_velocity, LILYPOND_DEFAULT_VELOCITY,
};
use crate::ir::articulation::{DynamicMark, Placement, StartStop, TieEvent};
use crate::ir::duration::{Duration, Frac};
use crate::ir::note::{Note, VoiceElement};
use crate::ir::part::Part;
use crate::ir::pitch::Pitch;
use crate::ir::score::{PlayedBars, Score, ScoreChild};
use crate::ir::timeline::{split_tied, Grid, Timeline};

/// Default time steps per quarter note. High enough that standard note values
/// (down to 128th notes and simple tuplets) land on integer ticks.
pub const DEFAULT_RESOLUTION: u16 = 480;

/// Default note velocity (MIDI), used when no dynamic is in effect: what
/// lytk's MIDI export plays (LilyPond's default volume).
pub(crate) const DEFAULT_VELOCITY: u8 = LILYPOND_DEFAULT_VELOCITY;

/// A single note in the note-based representation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteRow {
    /// Absolute start time in time steps.
    pub onset: u32,
    /// Duration in time steps.
    pub duration: u32,
    /// MIDI pitch number (0–127).
    pub pitch: u8,
    /// MIDI velocity (1–127).
    pub velocity: u8,
}

/// The note-based representation of a piece.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteArray {
    /// Time steps per quarter note.
    pub resolution: u16,
    /// Note rows, sorted by `(onset, pitch, duration, velocity)`.
    pub notes: Vec<NoteRow>,
}

impl NoteArray {
    /// The total length of the piece in time steps (end of the last note).
    ///
    /// Uses saturating addition so adversarial `onset`/`duration` values from a
    /// user-supplied note array (`from_note_array`) can't overflow `u32`.
    pub fn length(&self) -> u32 {
        self.notes
            .iter()
            .map(|n| n.onset.saturating_add(n.duration))
            .max()
            .unwrap_or(0)
    }
}

/// A note collected during the walk, timed in whole-note `Frac` units.
struct FlatNote {
    onset: Frac,
    duration: Frac,
    pitch: i32,
    velocity: u8,
}

/// Convert a whole-note `Frac` time to integer time steps for the given
/// resolution (time steps per quarter note). Rounds to nearest.
fn frac_to_steps(t: Frac, resolution: u16) -> u32 {
    let resolution = resolution.max(1);
    let num = i128::from(*t.numer()) * 4 * i128::from(resolution);
    let den = i128::from(*t.denom());
    ((num * 2 + den) / (den * 2)).clamp(0, i128::from(u32::MAX)) as u32
}

/// Inverse of [`frac_to_steps`].
fn steps_to_frac(steps: u32, resolution: u16) -> Frac {
    Frac::new(steps as i64, 4 * resolution.max(1) as i64)
}

fn has_tie_start(ties: &[TieEvent]) -> bool {
    ties.iter().any(|t| t.tie_type == StartStop::Start)
}

/// Emit a note row, collapsing tie chains into a single sounding note.
///
/// Forward-looking fusion: a pitch with an open tie is extended by the next
/// same-pitch note starting where it ended, regardless of whether that note
/// carries `TieStop`. `open` is scoped per voice so ties never cross voices.
fn emit_or_fuse(
    pitch: i32,
    dur: Frac,
    velocity: u8,
    time: Frac,
    tie_starts: bool,
    open: &mut HashMap<i32, usize>,
    out: &mut Vec<FlatNote>,
) {
    let held = open
        .get(&pitch)
        .copied()
        .filter(|&idx| out[idx].onset + out[idx].duration == time);
    if let Some(idx) = held {
        out[idx].duration += dur;
        if !tie_starts {
            open.remove(&pitch);
        }
    } else {
        let idx = out.len();
        out.push(FlatNote {
            onset: time,
            duration: dur,
            pitch,
            velocity,
        });
        if tie_starts {
            open.insert(pitch, idx);
        } else {
            open.remove(&pitch);
        }
    }
}

/// Encode a [`Score`] as a [`NoteArray`] at the given resolution (time steps
/// per quarter note). Pitches are sounding pitches: a B♭ clarinet's written D
/// is a C.
pub fn to_note_array(score: &Score, resolution: u16) -> NoteArray {
    to_note_array_pitched(score, resolution, true)
}

/// [`to_note_array`], with written pitches when `sounding` is false.
pub fn to_note_array_pitched(score: &Score, resolution: u16, sounding: bool) -> NoteArray {
    let resolution = resolution.max(1);
    let score = crate::ir::voice::settled(crate::ir::marks::sunk(score));
    let parts = score.parts();
    let bars = PlayedBars::new(&parts, true);
    let mut flat: Vec<FlatNote> = Vec::new();
    let zero = Frac::from_integer(0);

    for part in &parts {
        let staves = part.staves.max(1);
        let mut transpose = 0i32;
        // Staff-level running dynamics from unvoiced Measure.directions.
        let mut staff_vel: HashMap<u8, u8> = HashMap::new();
        // Voice-level running dynamics (updated by both unvoiced staff
        // directions and voiced dynamics sunk onto notes/rests).
        let mut voice_vel: HashMap<u8, u8> = HashMap::new();
        // Open ties per voice number.
        let mut voice_open: HashMap<u8, HashMap<i32, usize>> = HashMap::new();
        // Consecutive grace notes anchored at the same onset (including across
        // a measure boundary) step sequentially from that onset.
        let mut voice_grace: HashMap<u8, (Frac, Frac)> = HashMap::new();

        for (step, &mi) in bars.order.iter().enumerate() {
            let Some(m) = part.measures.get(mi) else {
                continue;
            };
            let bar_start = bars.start[step];
            if sounding {
                if let Some(t) = m.attributes.as_ref().and_then(|a| a.transpose.as_ref()) {
                    transpose = t.semitones();
                }
            }

            // Unvoiced dynamic directions in this bar, sorted by offset.
            let mut unvoiced: Vec<(Frac, u8, u8)> = m
                .directions
                .iter()
                .filter(|d| d.voice.is_none())
                .filter_map(|d| {
                    d.dynamic
                        .as_ref()
                        .map(|dm| (d.offset, d.staff, lilypond_velocity(&dm.sign)))
                })
                .collect();
            unvoiced.sort_by_key(|(off, _, _)| *off);

            for v in &m.voices {
                let v_staff = v.staff().unwrap_or(1);
                let mut vel = voice_vel
                    .get(&v.number)
                    .copied()
                    .or_else(|| staff_vel.get(&v_staff).copied())
                    .or_else(|| staff_vel.get(&0).copied())
                    .unwrap_or(DEFAULT_VELOCITY);
                let open = voice_open.entry(v.number).or_default();

                // Directions applying to this voice's staff.
                let staff_dyns: Vec<(Frac, u8)> = unvoiced
                    .iter()
                    .filter(|(_, s, _)| staves <= 1 || *s == 0 || *s == v_staff)
                    .map(|(off, _, vel)| (*off, *vel))
                    .collect();
                let mut di = 0usize;
                let mut cursor = zero;

                for elem in &v.elements {
                    while di < staff_dyns.len() && staff_dyns[di].0 <= cursor {
                        vel = staff_dyns[di].1;
                        di += 1;
                    }
                    let at = bar_start + cursor;
                    if !elem.is_grace() {
                        voice_grace.remove(&v.number);
                    }
                    match elem {
                        VoiceElement::Note(n) => {
                            for dm in &n.dynamics {
                                vel = lilypond_velocity(&dm.sign);
                            }
                            let dur = n.duration.actual_duration();
                            let v_out = n.velocity.unwrap_or(vel);
                            if n.is_grace {
                                let g_at = match voice_grace.get(&v.number) {
                                    Some(&(anchor, next)) if anchor == at => next,
                                    _ => at,
                                };
                                emit_or_fuse(
                                    n.pitch.midi_number() + transpose,
                                    dur,
                                    v_out,
                                    g_at,
                                    has_tie_start(&n.ties),
                                    open,
                                    &mut flat,
                                );
                                voice_grace.insert(v.number, (at, g_at + dur));
                            } else {
                                emit_or_fuse(
                                    n.pitch.midi_number() + transpose,
                                    dur,
                                    v_out,
                                    at,
                                    has_tie_start(&n.ties),
                                    open,
                                    &mut flat,
                                );
                                cursor += dur;
                            }
                        }
                        VoiceElement::Chord(c) => {
                            let is_grace = c.notes.iter().any(|n| n.is_grace);
                            for n in &c.notes {
                                for dm in &n.dynamics {
                                    vel = lilypond_velocity(&dm.sign);
                                }
                            }
                            let dur = c.duration.actual_duration();
                            let chord_own_vel = c.notes.iter().find_map(|n| n.velocity);
                            let g_at = if is_grace {
                                match voice_grace.get(&v.number) {
                                    Some(&(anchor, next)) if anchor == at => next,
                                    _ => at,
                                }
                            } else {
                                at
                            };
                            for n in &c.notes {
                                let v_out = n.velocity.or(chord_own_vel).unwrap_or(vel);
                                emit_or_fuse(
                                    n.pitch.midi_number() + transpose,
                                    dur,
                                    v_out,
                                    if is_grace { g_at } else { at },
                                    has_tie_start(&n.ties),
                                    open,
                                    &mut flat,
                                );
                            }
                            if is_grace {
                                voice_grace.insert(v.number, (at, g_at + dur));
                            } else {
                                cursor += dur;
                            }
                        }
                        VoiceElement::Rest(r) => {
                            for dm in &r.dynamics {
                                vel = lilypond_velocity(&dm.sign);
                            }
                            cursor += r.duration.actual_duration();
                        }
                    }
                }
                while di < staff_dyns.len() {
                    vel = staff_dyns[di].1;
                    di += 1;
                }
                voice_vel.insert(v.number, vel);
            }

            // Advance staff-level velocity for any voices that didn't appear
            // in this bar (or enter in a later bar).
            for &(_, s, vel) in &unvoiced {
                if s == 0 || staves <= 1 {
                    staff_vel.insert(0, vel);
                    for st in 1..=staves {
                        staff_vel.insert(st, vel);
                    }
                } else {
                    staff_vel.insert(s, vel);
                }
            }
        }
    }

    let mut notes: Vec<NoteRow> = flat
        .iter()
        .map(|f| NoteRow {
            onset: frac_to_steps(f.onset, resolution),
            duration: frac_to_steps(f.duration, resolution),
            pitch: f.pitch.clamp(0, 127) as u8,
            velocity: f.velocity.clamp(1, 127),
        })
        .collect();
    notes.sort_by_key(|n| (n.onset, n.pitch, n.duration, n.velocity));

    NoteArray { resolution, notes }
}

/// Reconstruct a [`Score`] from a [`NoteArray`].
///
/// Notes are placed at their exact fractional onsets on a positioned
/// [`Timeline`] and split into 4/4 bars (tying notes across barlines), so
/// `to_note_array` recovers the exact same rows. Each velocity is kept on
/// `Note.velocity`, and notes away from the default also carry the nearest
/// dynamic mark for notation.
pub fn from_note_array(arr: &NoteArray) -> Score {
    let resolution = arr.resolution.max(1);
    if arr.notes.is_empty() {
        return Score::new();
    }
    let mut tl = Timeline::default();
    let mut sorted = arr.notes.clone();
    sorted.sort_by_key(|n| (n.onset, n.pitch, n.duration, n.velocity));

    let has_non_default_vel = sorted.iter().any(|n| n.velocity != DEFAULT_VELOCITY);
    for n in &sorted {
        let on = steps_to_frac(n.onset, resolution);
        let dur = Duration::new(steps_to_frac(n.duration, resolution));
        let mut note = Note::new(Pitch::from_midi(n.pitch, true), dur);
        if has_non_default_vel {
            note.velocity = Some(n.velocity);
        }
        if n.velocity != DEFAULT_VELOCITY {
            note.dynamics.push(DynamicMark {
                sign: lilypond_dynamic(n.velocity),
                placement: Placement::Unspecified,
            });
        }
        tl.place_run(1, on, vec![VoiceElement::Note(Box::new(note))]);
    }

    let grid = Grid::build_tied(std::iter::once(&tl));
    let mut part = Part::new("P1");
    part.name = "Part 1".to_string();
    part.measures = split_tied(tl, &grid);

    let mut score = Score::new();
    score.children.push(ScoreChild::Part(part));
    crate::ir::marks::hoist(&mut score);
    score
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::articulation::DynamicType;
    use crate::ir::direction::{
        Barline, BarlineLocation, BarlineType, EndingType, RepeatDirection,
    };
    use crate::ir::measure::Measure;
    use crate::ir::note::{Chord, Rest};
    use crate::ir::pitch::PitchStep;
    use crate::ir::voice::Voice;

    fn note_elem(step: PitchStep, octave: i32, dur: Duration) -> VoiceElement {
        VoiceElement::Note(Box::new(Note::new(Pitch::new(step, octave), dur)))
    }

    fn single_bar(voices: Vec<Voice>) -> Score {
        let mut m = Measure::new(1);
        m.voices = voices;
        let mut p = Part::new("P1");
        p.measures.push(m);
        let mut s = Score::new();
        s.children.push(ScoreChild::Part(p));
        crate::ir::marks::hoist(&mut s);
        s
    }

    fn voice_score(elems: Vec<VoiceElement>) -> Score {
        let mut v = Voice::new(1);
        v.elements = elems;
        single_bar(vec![v])
    }

    #[test]
    fn test_simple_melody_onsets_and_durations() {
        let s = voice_score(vec![
            note_elem(PitchStep::C, 4, Duration::quarter()),
            note_elem(PitchStep::D, 4, Duration::quarter()),
            note_elem(PitchStep::E, 4, Duration::quarter()),
            note_elem(PitchStep::F, 4, Duration::quarter()),
        ]);

        let arr = to_note_array(&s, 480);
        assert_eq!(arr.notes.len(), 4);
        let onsets: Vec<u32> = arr.notes.iter().map(|n| n.onset).collect();
        assert_eq!(onsets, vec![0, 480, 960, 1440]);
        assert!(arr.notes.iter().all(|n| n.duration == 480));
        let pitches: Vec<u8> = arr.notes.iter().map(|n| n.pitch).collect();
        assert_eq!(pitches, vec![60, 62, 64, 65]);
        assert_eq!(arr.length(), 1920);
    }

    #[test]
    fn test_rest_and_skip_advance_time() {
        let s = voice_score(vec![
            note_elem(PitchStep::C, 4, Duration::quarter()),
            VoiceElement::Rest(Rest::new(Duration::quarter())),
            note_elem(PitchStep::E, 4, Duration::quarter()),
        ]);
        let arr = to_note_array(&s, 480);
        assert_eq!(arr.notes.len(), 2);
        assert_eq!(arr.notes[0].onset, 0);
        assert_eq!(arr.notes[1].onset, 960);
    }

    #[test]
    fn test_chord_notes_share_onset() {
        let chord = Chord::new(
            Duration::half(),
            vec![
                Note::new(Pitch::new(PitchStep::C, 4), Duration::half()),
                Note::new(Pitch::new(PitchStep::E, 4), Duration::half()),
                Note::new(Pitch::new(PitchStep::G, 4), Duration::half()),
            ],
        );
        let s = voice_score(vec![VoiceElement::Chord(chord)]);
        let arr = to_note_array(&s, 480);
        assert_eq!(arr.notes.len(), 3);
        assert!(arr.notes.iter().all(|n| n.onset == 0));
        assert!(arr.notes.iter().all(|n| n.duration == 960));
        let pitches: Vec<u8> = arr.notes.iter().map(|n| n.pitch).collect();
        assert_eq!(pitches, vec![60, 64, 67]);
    }

    #[test]
    fn test_simultaneous_voices_overlap() {
        let mut v1 = Voice::new(1);
        v1.elements = vec![note_elem(PitchStep::C, 4, Duration::half())];
        let mut v2 = Voice::new(2);
        v2.elements = vec![
            note_elem(PitchStep::E, 4, Duration::quarter()),
            note_elem(PitchStep::G, 4, Duration::quarter()),
        ];
        let s = single_bar(vec![v1, v2]);
        let arr = to_note_array(&s, 480);
        assert_eq!(arr.notes.len(), 3);
        let rows: Vec<(u32, u32, u8)> = arr
            .notes
            .iter()
            .map(|n| (n.onset, n.duration, n.pitch))
            .collect();
        assert!(rows.contains(&(0, 960, 60)));
        assert!(rows.contains(&(0, 480, 64)));
        assert!(rows.contains(&(480, 480, 67)));
    }

    #[test]
    fn test_tuplet_durations() {
        let mut e = Duration::eighth();
        e.tuplet_actual = 3;
        e.tuplet_normal = 2;
        let s = voice_score(vec![
            note_elem(PitchStep::C, 4, e.clone()),
            note_elem(PitchStep::D, 4, e.clone()),
            note_elem(PitchStep::E, 4, e),
        ]);
        let arr = to_note_array(&s, 480);
        assert_eq!(arr.notes.len(), 3);
        assert!(arr.notes.iter().all(|n| n.duration == 160));
        assert_eq!(arr.length(), 480);
    }

    #[test]
    fn test_grace_note_shares_onset_no_time() {
        let mut grace = Note::new(Pitch::new(PitchStep::C, 5), Duration::eighth());
        grace.is_grace = true;
        grace.grace_slash = true;
        let s = voice_score(vec![
            VoiceElement::Note(Box::new(grace)),
            note_elem(PitchStep::D, 4, Duration::quarter()),
            note_elem(PitchStep::E, 4, Duration::quarter()),
        ]);
        let arr = to_note_array(&s, 480);
        assert_eq!(arr.notes.len(), 3);
        let onsets: Vec<u32> = arr.notes.iter().map(|n| n.onset).collect();
        assert_eq!(onsets, vec![0, 0, 480]);
    }

    #[test]
    fn test_dynamics_set_velocity() {
        let mut soft = Note::new(Pitch::new(PitchStep::C, 4), Duration::quarter());
        soft.dynamics.push(DynamicMark {
            sign: DynamicType::Ppp,
            placement: Default::default(),
        });
        let mut loud = Note::new(Pitch::new(PitchStep::D, 4), Duration::quarter());
        loud.dynamics.push(DynamicMark {
            sign: DynamicType::Fff,
            placement: Default::default(),
        });
        let plain = Note::new(Pitch::new(PitchStep::E, 4), Duration::quarter());
        let s = voice_score(vec![
            VoiceElement::Note(Box::new(soft)),
            VoiceElement::Note(Box::new(loud)),
            VoiceElement::Note(Box::new(plain)),
        ]);

        let arr = to_note_array(&s, 480);
        assert_eq!(arr.notes.len(), 3);
        assert!(arr.notes[0].velocity < arr.notes[1].velocity);
        assert_eq!(arr.notes[1].velocity, arr.notes[2].velocity);
    }

    #[test]
    fn test_repeat_unfolds() {
        let mut m = Measure::new(1);
        m.left_barline = Some(Barline {
            style: BarlineType::RepeatForward,
            location: BarlineLocation::Left,
            repeat_direction: Some(RepeatDirection::Forward),
            repeat_times: Some(3),
            ..Default::default()
        });
        m.right_barline = Some(Barline {
            style: BarlineType::RepeatBackward,
            location: BarlineLocation::Right,
            repeat_direction: Some(RepeatDirection::Backward),
            ..Default::default()
        });
        let mut v = Voice::new(1);
        v.elements
            .push(note_elem(PitchStep::C, 4, Duration::quarter()));
        m.voices.push(v);
        let mut p = Part::new("P1");
        p.measures.push(m);
        let mut s = Score::new();
        s.children.push(ScoreChild::Part(p));

        let arr = to_note_array(&s, 480);
        assert_eq!(arr.notes.len(), 3);
        let onsets: Vec<u32> = arr.notes.iter().map(|n| n.onset).collect();
        assert_eq!(onsets, vec![0, 480, 960]);
    }

    #[test]
    fn test_repeat_with_alternatives_unfolds() {
        // \repeat volta 3 { c'4 } \alternative { { d'4 } { e'4 } }
        // Extra pass plays ending 1 (LilyPond rule): C-D, C-D, C-E.
        let bar = |num: u32, step: PitchStep| {
            let mut m = Measure::new(num);
            let mut v = Voice::new(1);
            v.elements.push(note_elem(step, 4, Duration::quarter()));
            m.voices.push(v);
            m
        };
        let mut m1 = bar(1, PitchStep::C);
        m1.left_barline = Some(Barline {
            style: BarlineType::RepeatForward,
            location: BarlineLocation::Left,
            repeat_direction: Some(RepeatDirection::Forward),
            repeat_times: Some(3),
            ..Default::default()
        });
        let mut m2 = bar(2, PitchStep::D);
        m2.left_barline = Some(Barline {
            location: BarlineLocation::Left,
            ending_number: Some(1),
            ending_type: Some(EndingType::Start),
            ..Default::default()
        });
        m2.right_barline = Some(Barline {
            style: BarlineType::RepeatBackward,
            location: BarlineLocation::Right,
            repeat_direction: Some(RepeatDirection::Backward),
            ending_number: Some(1),
            ending_type: Some(EndingType::Stop),
            ..Default::default()
        });
        let mut m3 = bar(3, PitchStep::E);
        m3.left_barline = Some(Barline {
            location: BarlineLocation::Left,
            ending_number: Some(2),
            ending_type: Some(EndingType::Start),
            ..Default::default()
        });
        m3.right_barline = Some(Barline {
            location: BarlineLocation::Right,
            ending_number: Some(2),
            ending_type: Some(EndingType::Stop),
            ..Default::default()
        });
        let mut p = Part::new("P1");
        p.measures = vec![m1, m2, m3];
        let mut s = Score::new();
        s.children.push(ScoreChild::Part(p));

        let arr = to_note_array(&s, 480);
        let pitches: Vec<u8> = arr.notes.iter().map(|n| n.pitch).collect();
        assert_eq!(pitches, vec![60, 62, 60, 62, 60, 64]);
    }

    #[test]
    fn test_roundtrip_onset_duration_pitch_exact() {
        let s = voice_score(vec![
            note_elem(PitchStep::C, 4, Duration::quarter()),
            note_elem(PitchStep::E, 4, Duration::half()),
            note_elem(PitchStep::G, 4, Duration::eighth()),
        ]);
        let arr = to_note_array(&s, 480);
        let arr2 = to_note_array(&from_note_array(&arr), 480);
        assert_eq!(arr, arr2);
    }

    #[test]
    fn test_roundtrip_across_barline_and_polyphony_exact() {
        let arr = NoteArray {
            resolution: 480,
            notes: vec![
                NoteRow {
                    onset: 0,
                    duration: 480,
                    pitch: 60,
                    velocity: 75,
                },
                NoteRow {
                    onset: 480,
                    duration: 480,
                    pitch: 60,
                    velocity: 90,
                },
                // Crosses 4/4 barline (onset 1440 = beat 4, dur 960 = 2 beats).
                NoteRow {
                    onset: 1440,
                    duration: 960,
                    pitch: 64,
                    velocity: 110,
                },
                // Overlapping note with odd un-notatable duration.
                NoteRow {
                    onset: 1440,
                    duration: 37,
                    pitch: 67,
                    velocity: 60,
                },
            ],
        };
        let back = to_note_array(&from_note_array(&arr), 480);
        assert_eq!(arr, back);
    }

    fn tied(step: PitchStep, octave: i32, dur: Duration, ties: &[StartStop]) -> VoiceElement {
        let mut n = Note::new(Pitch::new(step, octave), dur);
        n.ties = ties.iter().map(|&tie_type| TieEvent { tie_type }).collect();
        VoiceElement::Note(Box::new(n))
    }

    #[test]
    fn a_tie_into_a_multi_voice_bar_closes_there() {
        let q = || Duration::new(Frac::new(1, 4));
        let mut m1 = Measure::new(1);
        let mut v1 = Voice::new(1);
        v1.elements
            .push(tied(PitchStep::E, 4, q(), &[StartStop::Start]));
        m1.voices.push(v1);

        let mut m2 = Measure::new(2);
        let mut v2a = Voice::new(1);
        v2a.elements
            .push(tied(PitchStep::E, 4, q(), &[StartStop::Stop]));
        let mut v2b = Voice::new(2);
        v2b.elements.push(VoiceElement::Rest(Rest::new(q())));
        m2.voices = vec![v2a, v2b];

        let mut m3 = Measure::new(3);
        let mut v3 = Voice::new(1);
        v3.elements.push(note_elem(PitchStep::E, 4, q()));
        m3.voices.push(v3);

        let mut p = Part::new("P1");
        p.measures = vec![m1, m2, m3];
        let mut s = Score::new();
        s.children.push(ScoreChild::Part(p));

        let arr = to_note_array(&s, 480);
        let got: Vec<(u32, u32)> = arr.notes.iter().map(|n| (n.onset, n.duration)).collect();
        assert_eq!(got, vec![(0, 960), (960, 480)]);
    }

    #[test]
    fn test_tie_collapses_to_single_note() {
        let s = voice_score(vec![
            tied(PitchStep::C, 4, Duration::half(), &[StartStop::Start]),
            tied(PitchStep::C, 4, Duration::quarter(), &[StartStop::Stop]),
        ]);
        let arr = to_note_array(&s, 480);
        assert_eq!(arr.notes.len(), 1);
        assert_eq!(arr.notes[0].onset, 0);
        assert_eq!(arr.notes[0].duration, 960 + 480);
        assert_eq!(arr.notes[0].pitch, 60);
    }

    #[test]
    fn test_tie_chain_of_three_collapses() {
        let s = voice_score(vec![
            tied(PitchStep::C, 4, Duration::quarter(), &[StartStop::Start]),
            tied(
                PitchStep::C,
                4,
                Duration::quarter(),
                &[StartStop::Stop, StartStop::Start],
            ),
            tied(PitchStep::C, 4, Duration::quarter(), &[StartStop::Stop]),
        ]);
        let arr = to_note_array(&s, 480);
        assert_eq!(arr.notes.len(), 1);
        assert_eq!(arr.notes[0].duration, 1440);
    }

    #[test]
    fn test_tie_forward_only_collapses_abc_style() {
        let s = voice_score(vec![
            tied(PitchStep::G, 4, Duration::quarter(), &[StartStop::Start]),
            note_elem(PitchStep::G, 4, Duration::quarter()),
        ]);
        let arr = to_note_array(&s, 480);
        assert_eq!(arr.notes.len(), 1);
        assert_eq!(arr.notes[0].duration, 960);
    }

    #[test]
    fn test_untied_repeated_pitch_stays_separate() {
        let s = voice_score(vec![
            note_elem(PitchStep::C, 4, Duration::quarter()),
            note_elem(PitchStep::C, 4, Duration::quarter()),
        ]);
        let arr = to_note_array(&s, 480);
        assert_eq!(arr.notes.len(), 2);
        assert_eq!(arr.notes[0].onset, 0);
        assert_eq!(arr.notes[1].onset, 480);
    }

    #[test]
    fn test_tie_does_not_cross_simultaneous_voices() {
        let mut v1 = Voice::new(1);
        v1.elements = vec![
            tied(PitchStep::C, 4, Duration::quarter(), &[StartStop::Start]),
            tied(PitchStep::C, 4, Duration::quarter(), &[StartStop::Stop]),
        ];
        let mut v2 = Voice::new(2);
        v2.elements = vec![note_elem(PitchStep::C, 4, Duration::half())];
        let s = single_bar(vec![v1, v2]);
        let arr = to_note_array(&s, 480);
        assert_eq!(arr.notes.len(), 2);
        assert!(arr.notes.iter().all(|n| n.pitch == 60 && n.duration == 960));
    }
}
