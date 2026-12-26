//! Event-based representation (EDT2).
//!
//! A piece is encoded as a flat sequence of integer event codes, mirroring
//! `muspy`'s event representation (and the "Performance RNN" style encoding).
//! The vocabulary, with `S = max_time_shift` and `V = velocity_bins`:
//!
//! | code range            | event        | meaning                              |
//! |-----------------------|--------------|--------------------------------------|
//! | `0 .. 128`            | note-on      | `code` = MIDI pitch                  |
//! | `128 .. 256`          | note-off     | `code - 128` = MIDI pitch            |
//! | `256 .. 256+S`        | time-shift   | advance `code - 256 + 1` time steps  |
//! | `256+S .. 256+S+V`    | velocity-set | set running velocity to bin `code-256-S` |
//!
//! Time shifts larger than `S` steps decompose into several time-shift events.
//! Velocity is quantised into `V` bins (`bin = velocity * V / 128`); decoding
//! is therefore banded. Encoding/decoding go through a [`NoteArray`], so the
//! resolution (time steps per quarter note) is inherited from it.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::note_array::{NoteArray, NoteRow, DEFAULT_VELOCITY};

/// Default maximum time-shift, in time steps, encodable as a single event.
pub const DEFAULT_MAX_TIME_SHIFT: u32 = 100;

/// Default number of velocity bins.
pub const DEFAULT_VELOCITY_BINS: u8 = 32;

const OFFSET_NOTE_ON: u32 = 0;
const OFFSET_NOTE_OFF: u32 = 128;
const OFFSET_TIME_SHIFT: u32 = 256;

/// Options controlling the event vocabulary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EventOptions {
    /// Largest single time-shift, in time steps.
    pub max_time_shift: u32,
    /// Number of velocity bins.
    pub velocity_bins: u8,
    /// Whether to emit velocity-set events (when false, velocity is dropped and
    /// decoding uses the default velocity).
    pub encode_velocity: bool,
}

impl Default for EventOptions {
    fn default() -> Self {
        Self {
            max_time_shift: DEFAULT_MAX_TIME_SHIFT,
            velocity_bins: DEFAULT_VELOCITY_BINS,
            encode_velocity: true,
        }
    }
}

/// An event-based encoding of a piece. Carries the vocabulary parameters so it
/// can be decoded without external context.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventSequence {
    /// Event codes.
    pub codes: Vec<u32>,
    /// Time steps per quarter note (inherited from the source note-array).
    pub resolution: u16,
    /// Largest single time-shift, in time steps.
    pub max_time_shift: u32,
    /// Number of velocity bins.
    pub velocity_bins: u8,
    /// Whether velocity-set events are present.
    pub encode_velocity: bool,
}

impl EventSequence {
    /// First code of the velocity-set range.
    fn offset_velocity(&self) -> u32 {
        OFFSET_TIME_SHIFT.saturating_add(self.max_time_shift)
    }

    /// The size of the event vocabulary.
    pub fn vocab_size(&self) -> u32 {
        let mut v = OFFSET_TIME_SHIFT.saturating_add(self.max_time_shift);
        if self.encode_velocity {
            v = v.saturating_add(self.velocity_bins as u32);
        }
        v
    }

    /// A human-readable name for an event code (for inspection/debugging).
    pub fn event_name(&self, code: u32) -> String {
        let off_vel = self.offset_velocity();
        if code < OFFSET_NOTE_OFF {
            format!("note-on:{code}")
        } else if code < OFFSET_TIME_SHIFT {
            format!("note-off:{}", code - OFFSET_NOTE_OFF)
        } else if code < off_vel {
            format!("time-shift:{}", code - OFFSET_TIME_SHIFT + 1)
        } else if self.encode_velocity && code < off_vel.saturating_add(self.velocity_bins as u32) {
            format!("velocity:{}", code - off_vel)
        } else {
            format!("unknown:{code}")
        }
    }
}

/// Quantise a MIDI velocity into a bin index `0 .. velocity_bins`.
/// `bins` is clamped to ≥ 1 so a degenerate `bins == 0` can't underflow.
fn velocity_to_bin(velocity: u8, bins: u8) -> u32 {
    let bins = (bins as u32).max(1);
    (velocity as u32 * bins / 128).min(bins - 1)
}

/// Inverse of [`velocity_to_bin`] (banded). `bins` is clamped to ≥ 1 so a
/// degenerate `bins == 0` can't divide by zero.
fn bin_to_velocity(bin: u32, bins: u8) -> u8 {
    let bins = (bins as u32).max(1);
    (bin * 128 / bins).clamp(1, 127) as u8
}

/// Encode a [`NoteArray`] as an [`EventSequence`].
pub fn to_event_sequence(arr: &NoteArray, opts: &EventOptions) -> EventSequence {
    // `max_time_shift == 0` would make the time-shift loop below never advance
    // (infinite loop + unbounded `codes` growth → OOM); `velocity_bins == 0`
    // would underflow in `velocity_to_bin`. Both are reachable from the PyO3
    // wrapper, which accepts arbitrary values. Clamp to a valid vocabulary and
    // record the effective values so decode stays consistent.
    let velocity_bins = opts.velocity_bins.max(1);
    let max_shift_cap = u32::MAX - OFFSET_TIME_SHIFT - velocity_bins as u32;
    let max_time_shift = opts.max_time_shift.clamp(1, max_shift_cap);
    let off_velocity = OFFSET_TIME_SHIFT + max_time_shift;

    // Build timed (time, code) events. Notes are already sorted by
    // (onset, pitch, duration, velocity) in the NoteArray.
    let mut timed: Vec<(u32, u32)> = Vec::with_capacity(arr.notes.len() * 3);
    let mut last_bin: i64 = -1;
    for n in &arr.notes {
        if opts.encode_velocity {
            let bin = velocity_to_bin(n.velocity, velocity_bins);
            if bin as i64 != last_bin {
                timed.push((n.onset, off_velocity + bin));
                last_bin = bin as i64;
            }
        }
        timed.push((n.onset, OFFSET_NOTE_ON + n.pitch as u32));
        timed.push((
            n.onset.saturating_add(n.duration),
            OFFSET_NOTE_OFF + n.pitch as u32,
        ));
    }

    // Stable sort by time keeps velocity-set before its note-on, and a note-off
    // before a same-time note-on of a following note.
    timed.sort_by_key(|(t, _)| *t);

    // Walk, inserting decomposed time-shifts between event times.
    let mut codes: Vec<u32> = Vec::with_capacity(timed.len());
    let mut cursor = 0u32;
    for (time, code) in timed {
        if time > cursor {
            let mut delta = time - cursor;
            while delta > max_time_shift {
                codes.push(OFFSET_TIME_SHIFT + max_time_shift - 1);
                delta -= max_time_shift;
            }
            if delta > 0 {
                codes.push(OFFSET_TIME_SHIFT + delta - 1);
            }
            cursor = time;
        }
        codes.push(code);
    }

    EventSequence {
        codes,
        resolution: arr.resolution,
        max_time_shift,
        velocity_bins,
        encode_velocity: opts.encode_velocity,
    }
}

/// Decode an [`EventSequence`] back into a [`NoteArray`].
///
/// Note-offs are matched to the earliest open note-on of the same pitch (FIFO).
pub fn from_event_sequence(seq: &EventSequence) -> NoteArray {
    let off_velocity = seq.offset_velocity();
    let vocab = seq.vocab_size();

    let mut time = 0u32;
    let mut velocity = DEFAULT_VELOCITY;
    // pitch → queue of (onset, velocity) for open note-ons.
    let mut active: HashMap<u8, std::collections::VecDeque<(u32, u8)>> = HashMap::new();
    let mut notes: Vec<NoteRow> = Vec::new();

    for &code in &seq.codes {
        if code >= vocab {
            continue; // unknown / out of range
        }
        if code < OFFSET_NOTE_OFF {
            let pitch = code as u8;
            active.entry(pitch).or_default().push_back((time, velocity));
        } else if code < OFFSET_TIME_SHIFT {
            let pitch = (code - OFFSET_NOTE_OFF) as u8;
            if let Some(q) = active.get_mut(&pitch) {
                if !q.is_empty() {
                    let (onset, vel) = q.pop_front().unwrap(); // FIFO
                    notes.push(NoteRow {
                        onset,
                        duration: time.saturating_sub(onset),
                        pitch,
                        velocity: vel,
                    });
                }
            }
        } else if code < off_velocity {
            time = time.saturating_add(code - OFFSET_TIME_SHIFT + 1);
        } else if seq.encode_velocity {
            let bin = code - off_velocity;
            velocity = bin_to_velocity(bin, seq.velocity_bins);
        }
    }

    notes.sort_by_key(|n| (n.onset, n.pitch, n.duration, n.velocity));
    NoteArray {
        resolution: seq.resolution,
        notes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::articulation::{DynamicMark, DynamicType};
    use crate::ir::duration::Duration;
    use crate::ir::measure::Measure;
    use crate::ir::note::{Chord, Note, Rest, VoiceElement};
    use crate::ir::part::Part;
    use crate::ir::pitch::{Pitch, PitchStep};
    use crate::ir::score::{Score, ScoreChild};
    use crate::ir::voice::Voice;
    use crate::representations::note_array::to_note_array;

    fn note(step: PitchStep, octave: i32, dur: Duration) -> VoiceElement {
        VoiceElement::Note(Box::new(Note::new(Pitch::new(step, octave), dur)))
    }

    fn array_from(elems: Vec<VoiceElement>, resolution: u16) -> NoteArray {
        let mut m = Measure::new(1);
        let mut v = Voice::new(1);
        v.elements = elems;
        m.voices.push(v);
        let mut p = Part::new("P1");
        p.measures.push(m);
        let mut s = Score::new();
        s.children.push(ScoreChild::Part(p));
        crate::ir::marks::hoist(&mut s);
        to_note_array(&s, resolution)
    }

    #[test]
    fn test_single_note_event_codes() {
        let arr = array_from(vec![note(PitchStep::C, 4, Duration::quarter())], 24);
        let seq = to_event_sequence(&arr, &EventOptions::default());
        assert_eq!(seq.codes, vec![378, 60, 279, 188]);
        assert_eq!(seq.event_name(378), "velocity:22");
        assert_eq!(seq.event_name(60), "note-on:60");
        assert_eq!(seq.event_name(279), "time-shift:24");
        assert_eq!(seq.event_name(188), "note-off:60");
    }

    #[test]
    fn test_time_shift_decomposition() {
        let arr = array_from(vec![note(PitchStep::C, 4, Duration::quarter())], 480);
        let seq = to_event_sequence(&arr, &EventOptions::default());
        let shifts: Vec<u32> = seq
            .codes
            .iter()
            .copied()
            .filter(|&c| (OFFSET_TIME_SHIFT..OFFSET_TIME_SHIFT + 100).contains(&c))
            .collect();
        assert_eq!(shifts, vec![355, 355, 355, 355, 335]);
    }

    #[test]
    fn test_roundtrip_melody_exact() {
        let arr = array_from(
            vec![
                note(PitchStep::C, 4, Duration::quarter()),
                note(PitchStep::D, 4, Duration::quarter()),
                note(PitchStep::E, 4, Duration::half()),
            ],
            24,
        );
        let seq = to_event_sequence(&arr, &EventOptions::default());
        assert_same_but_velocity_bins(&arr, &from_event_sequence(&seq));
    }

    fn assert_same_but_velocity_bins(a: &NoteArray, b: &NoteArray) {
        let key = |n: &NoteRow| (n.onset, n.duration, n.pitch);
        assert_eq!(
            a.notes.iter().map(key).collect::<Vec<_>>(),
            b.notes.iter().map(key).collect::<Vec<_>>()
        );
        for (x, y) in a.notes.iter().zip(&b.notes) {
            assert!(x.velocity.abs_diff(y.velocity) < 4, "{x:?} vs {y:?}");
        }
    }

    #[test]
    fn test_roundtrip_chord_exact() {
        let chord = Chord::new(
            Duration::half(),
            vec![
                Note::new(Pitch::new(PitchStep::C, 4), Duration::half()),
                Note::new(Pitch::new(PitchStep::E, 4), Duration::half()),
                Note::new(Pitch::new(PitchStep::G, 4), Duration::half()),
            ],
        );
        let arr = array_from(vec![VoiceElement::Chord(chord)], 24);
        let seq = to_event_sequence(&arr, &EventOptions::default());
        assert_same_but_velocity_bins(&arr, &from_event_sequence(&seq));
    }

    #[test]
    fn test_velocity_change_roundtrips_banded() {
        let mut soft = Note::new(Pitch::new(PitchStep::C, 4), Duration::quarter());
        soft.dynamics.push(DynamicMark {
            sign: DynamicType::Mp,
            placement: Default::default(),
        });
        let mut loud = Note::new(Pitch::new(PitchStep::D, 4), Duration::quarter());
        loud.dynamics.push(DynamicMark {
            sign: DynamicType::F,
            placement: Default::default(),
        });
        let arr = array_from(
            vec![
                VoiceElement::Note(Box::new(soft)),
                VoiceElement::Note(Box::new(loud)),
            ],
            24,
        );
        let seq = to_event_sequence(&arr, &EventOptions::default());
        let vel_events: Vec<u32> = seq
            .codes
            .iter()
            .copied()
            .filter(|&c| c >= seq.offset_velocity())
            .collect();
        assert_eq!(vel_events.len(), 2);
        assert_same_but_velocity_bins(&arr, &from_event_sequence(&seq));
    }

    #[test]
    fn test_encode_velocity_false_has_no_velocity_events() {
        let arr = array_from(vec![note(PitchStep::C, 4, Duration::quarter())], 24);
        let opts = EventOptions {
            encode_velocity: false,
            ..Default::default()
        };
        let seq = to_event_sequence(&arr, &opts);
        assert!(seq
            .codes
            .iter()
            .all(|&c| c < OFFSET_TIME_SHIFT + opts.max_time_shift));
        let back = from_event_sequence(&seq);
        assert_eq!(back.notes.len(), 1);
        assert_eq!(back.notes[0].pitch, 60);
        assert_eq!(back.notes[0].duration, 24);
        assert_eq!(back.notes[0].velocity, DEFAULT_VELOCITY);
    }

    #[test]
    fn test_vocab_size() {
        let seq = to_event_sequence(
            &array_from(vec![note(PitchStep::C, 4, Duration::quarter())], 24),
            &EventOptions::default(),
        );
        assert_eq!(seq.vocab_size(), 388);
        let seq2 = to_event_sequence(
            &array_from(vec![note(PitchStep::C, 4, Duration::quarter())], 24),
            &EventOptions {
                encode_velocity: false,
                ..Default::default()
            },
        );
        assert_eq!(seq2.vocab_size(), 356);
    }

    #[test]
    fn test_zero_max_time_shift_terminates() {
        let arr = array_from(
            vec![
                VoiceElement::Rest(Rest::new(Duration::quarter())),
                note(PitchStep::C, 4, Duration::quarter()),
            ],
            480,
        );
        let opts = EventOptions {
            max_time_shift: 0,
            velocity_bins: 0,
            encode_velocity: true,
        };
        let seq = to_event_sequence(&arr, &opts);
        assert!(seq.max_time_shift >= 1);
        assert!(seq.velocity_bins >= 1);
        let _ = from_event_sequence(&seq);
    }

    #[test]
    fn test_extreme_u32_values_do_not_overflow() {
        let arr = NoteArray {
            resolution: 480,
            notes: vec![NoteRow {
                onset: u32::MAX - 10,
                duration: 100,
                pitch: 60,
                velocity: 90,
            }],
        };
        let opts = EventOptions {
            max_time_shift: u32::MAX,
            velocity_bins: 32,
            encode_velocity: true,
        };
        let seq = to_event_sequence(&arr, &opts);
        let _ = from_event_sequence(&seq);
    }
}
