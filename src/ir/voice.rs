//! Voice-level IR node.
//!
//! A voice groups note/rest/chord elements that share a single rhythmic
//! stream within a measure.
//!
//! # Influences
//! - From lytk-py's `Voice(IRNode)` (`lytk-py/ir/voice.py`).

use super::serde_defaults::is_default;
use serde::{Deserialize, Serialize};

use super::note::VoiceElement;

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
        let mut time: Vec<(u8, super::duration::Frac)> = Vec::new();
        for e in &self.elements {
            let staff = e.staff();
            if staff == 0 || matches!(e, VoiceElement::Rest(r) if r.is_spacer) {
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
            .filter(|(_, t)| *t > super::duration::Frac::from_integer(0));
        most.map(|(s, _)| *s).or_else(|| {
            self.elements
                .iter()
                .map(VoiceElement::staff)
                .find(|&s| s != 0)
        })
    }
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
    use super::Voice;
    use crate::ir::duration::{Duration, Frac};
    use crate::ir::note::{Note, VoiceElement};
    use crate::ir::pitch::{Pitch, PitchStep};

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
    fn no_staff_named_is_none() {
        assert_eq!(voice(vec![note(4, 0)]).staff(), None);
        assert_eq!(voice(vec![]).staff(), None);
    }
}
