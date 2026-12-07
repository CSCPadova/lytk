//! Voice-level IR node.
//!
//! A voice groups note/rest/chord elements that share a single rhythmic
//! stream within a measure.
//!
//! # Influences
//! - From lytk-py's `Voice(IRNode)` (`lytk-py/ir/voice.py`).

use std::borrow::Cow;
use std::collections::HashMap;

use super::serde_defaults::is_default;
use serde::{Deserialize, Serialize};

use super::articulation::StartStop;
use super::duration::Frac;
use super::note::VoiceElement;
use super::part::Part;
use super::score::Score;
use super::timeline::set_staff;

/// A voice within a measure. Holds a sequence of [`VoiceElement`]s.
///
/// From lytk-py's `Voice(IRNode)`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Voice {
    /// Voice number (1-based, matches MusicXML `<voice>` element).
    pub number: u8,
    /// Ordered sequence of notes, rests, and chords.
    #[serde(default, skip_serializing_if = "is_default")]
    pub elements: Vec<VoiceElement>,
}

impl Voice {
    pub fn new(number: u8) -> Self {
        Self {
            number,
            elements: Vec::new(),
        }
    }

    /// How long the voice's music is in its bar (grace notes take no time).
    pub fn length(&self) -> super::duration::Frac {
        self.elements
            .iter()
            .map(VoiceElement::metric_duration)
            .sum()
    }

    /// The staff the voice is on: the one most of its sounding time is
    /// written on, since a cross-staff voice writes some notes on another
    /// staff (the first such staff on a tie). A voice of spacers or grace
    /// notes only is on its first element's staff. `None` when no element
    /// names a staff (0).
    pub fn staff(&self) -> Option<u8> {
        main_staff(self.elements.iter())
    }
}

fn main_staff<'a>(elements: impl Iterator<Item = &'a VoiceElement> + Clone) -> Option<u8> {
    let mut time: Vec<(u8, Frac)> = Vec::new();
    for e in elements.clone() {
        let staff = e.staff();
        if staff == 0 || is_spacer(e) {
            continue;
        }
        match time.iter_mut().find(|(s, _)| *s == staff) {
            Some((_, t)) => *t += e.metric_duration(),
            None => time.push((staff, e.metric_duration())),
        }
    }
    let most = time
        .iter()
        .fold(None, |best: Option<&(u8, _)>, st| match best {
            Some(b) if b.1 >= st.1 => Some(b),
            _ => Some(st),
        })
        .filter(|(_, t)| *t > Frac::from_integer(0));
    most.map(|(s, _)| *s)
        .or_else(|| elements.map(VoiceElement::staff).find(|&s| s != 0))
}

fn is_spacer(e: &VoiceElement) -> bool {
    matches!(e, VoiceElement::Rest(r) if r.is_spacer)
}

/// `score` with each bar of a voice on one staff, for what writes or plays a
/// staff at a time (a copy only when a voice crosses staves). A bar that
/// crosses is on the voice's home, the staff most of its time in the part is
/// on; one tied into stays where the tie began, since a tie holds no note on
/// another staff.
pub(crate) fn settled(mut score: Cow<'_, Score>) -> Cow<'_, Score> {
    let moves: Vec<_> = score.parts().into_iter().map(moves).collect();
    if moves.iter().any(|m| !m.is_empty()) {
        for (part, moves) in score.to_mut().parts_mut().into_iter().zip(moves) {
            for (bar, voice, staff) in moves {
                for e in &mut part.measures[bar].voices[voice].elements {
                    set_staff(e, staff);
                }
            }
        }
    }
    score
}

/// The bars of `part`'s voices to move: (bar, voice, staff), by index.
fn moves(part: &Part) -> Vec<(usize, usize, u8)> {
    let mut moves = Vec::new();
    if part.staves < 2 {
        return moves;
    }
    let mut homes: HashMap<u8, Option<u8>> = HashMap::new();
    let mut before: HashMap<u8, u8> = HashMap::new(); // each voice's staff, a bar ago
    for (bar, m) in part.measures.iter().enumerate() {
        let mut now = HashMap::new();
        for (i, v) in m.voices.iter().enumerate() {
            let Some(main) = v.staff() else {
                continue;
            };
            let tied_into = v
                .elements
                .iter()
                .find(|e| e.metric_duration() > Frac::from_integer(0))
                .into_iter()
                .flat_map(VoiceElement::notes)
                .flat_map(|n| &n.ties)
                .any(|t| t.tie_type == StartStop::Stop);
            let crosses = v
                .elements
                .iter()
                .any(|e| !is_spacer(e) && e.staff() != 0 && e.staff() != main);
            let staff = match before.get(&v.number) {
                Some(&staff) if tied_into => staff,
                _ if crosses => homes
                    .entry(v.number)
                    .or_insert_with(|| {
                        let bars = part.measures.iter().flat_map(|m| &m.voices);
                        let own = bars.filter(|b| b.number == v.number);
                        main_staff(own.flat_map(|b| &b.elements))
                    })
                    .unwrap_or(main),
                _ => main,
            };
            now.insert(v.number, staff);
            if v.elements.iter().any(|e| e.staff() != staff) {
                moves.push((bar, i, staff));
            }
        }
        before = now;
    }
    moves
}

impl std::fmt::Display for Voice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "<Voice {} elements={}>",
            self.number,
            self.elements.len()
        )
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use super::{settled, Voice};
    use crate::ir::articulation::{StartStop, TieEvent};
    use crate::ir::duration::{Duration, Frac};
    use crate::ir::measure::Measure;
    use crate::ir::note::{Note, VoiceElement};
    use crate::ir::part::Part;
    use crate::ir::pitch::{Pitch, PitchStep};
    use crate::ir::score::{Score, ScoreChild};

    fn note(quarters: i64, staff: u8) -> VoiceElement {
        let mut n = Note::new(
            Pitch::new(PitchStep::C, 4),
            Duration::new(Frac::new(quarters, 4)),
        );
        n.staff = staff;
        VoiceElement::Note(Box::new(n))
    }

    fn voice(elements: Vec<VoiceElement>) -> Voice {
        Voice {
            number: 1,
            elements,
        }
    }

    #[test]
    fn a_voice_is_on_the_staff_most_of_its_time_is_on() {
        // It starts on the other staff, as a cross-staff run does.
        let v = voice(vec![note(1, 2), note(1, 1), note(2, 1)]);
        assert_eq!(v.staff(), Some(1));
    }

    #[test]
    fn a_tie_goes_to_the_first_staff() {
        assert_eq!(voice(vec![note(2, 2), note(2, 1)]).staff(), Some(2));
    }

    #[test]
    fn spacers_count_only_when_nothing_else_is_there() {
        let spacer = VoiceElement::spacer(Frac::new(3, 4), 1, 2);
        assert_eq!(voice(vec![spacer.clone(), note(1, 1)]).staff(), Some(1));
        assert_eq!(voice(vec![spacer]).staff(), Some(2));
    }

    #[test]
    fn each_bar_of_a_voice_is_settled_on_one_staff() {
        let tied = |kind, quarters, staff| {
            let mut e = note(quarters, staff);
            e.notes_mut()[0].ties.push(TieEvent { tie_type: kind });
            e
        };
        let bars = [
            vec![note(4, 1)],
            // Crossing staves: its home.
            vec![note(2, 2), note(2, 1)],
            // All on the other staff: there.
            vec![tied(StartStop::Start, 4, 2)],
            // Crossing, but tied over the bar line: where the tie began.
            vec![tied(StartStop::Stop, 1, 2), note(3, 1)],
            vec![note(4, 1)],
        ];
        let mut part = Part::new("P1");
        part.staves = 2;
        part.measures = bars
            .map(|elements| {
                let mut m = Measure::new(1);
                m.voices.push(voice(elements));
                m
            })
            .into();
        let mut score = Score::new();
        score.children.push(ScoreChild::Part(part));
        let settled = settled(Cow::Borrowed(&score));
        let staves: Vec<Vec<u8>> = settled.parts()[0]
            .measures
            .iter()
            .map(|m| {
                m.voices[0]
                    .elements
                    .iter()
                    .map(VoiceElement::staff)
                    .collect()
            })
            .collect();
        assert_eq!(staves, [vec![1], vec![1, 1], vec![2], vec![2, 2], vec![1]]);
    }

    #[test]
    fn no_staff_named_is_none() {
        assert_eq!(voice(vec![note(4, 0)]).staff(), None);
        assert_eq!(voice(vec![]).staff(), None);
    }
}
