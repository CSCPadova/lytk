//! Score-level IR nodes — the root of the IR tree.
//!
//! # Influences
//! - `Score`, `PartGroup`, `ScoreMetadata` from lytk-py (`lytk-py/ir/score.py`).
//! - PartGroup nesting model from lytk-py (ChoirStaff, PianoStaff, etc.).

use std::collections::HashMap;

use super::serde_defaults::{is_default, is_one, one};
use serde::{Deserialize, Serialize};

use super::direction::{BarlineType, EndingType, RepeatDirection};
use super::duration::{Duration, Frac};
use super::language::{PitchLanguage, PitchMode};
use super::measure::{KeySignature, Measure, TimeSignature};
use super::part::Part;

/// Score identification and metadata.
///
/// From lytk-py's `ScoreMetadata` dataclass.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ScoreMetadata {
    #[serde(default, skip_serializing_if = "is_default")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub subtitle: Option<String>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub composer: Option<String>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub arranger: Option<String>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub lyricist: Option<String>,
    /// Rights / copyright entries: (type, text).
    #[serde(default, skip_serializing_if = "is_default")]
    pub rights: Vec<(String, String)>,
    /// Additional metadata fields.
    #[serde(default, skip_serializing_if = "is_default")]
    pub extra: HashMap<String, String>,
    /// LilyPond note-name language. `None` means unset (defaults to Nederlands).
    #[serde(default, skip_serializing_if = "is_default")]
    pub pitch_language: Option<PitchLanguage>,
    /// Pitch-entry mode for LilyPond emission.
    #[serde(default, skip_serializing_if = "is_default")]
    pub pitch_mode: PitchMode,
    /// Anacrusis / pickup duration (emitted as `\partial <dur>`).
    #[serde(default, skip_serializing_if = "is_default")]
    pub partial_duration: Option<Duration>,
    /// The LilyPond version the source's `\version` states (`2.24.0`), when
    /// the score was read from LilyPond that states a valid one.
    #[serde(default, skip_serializing_if = "is_default")]
    pub lilypond_version: Option<String>,
}

/// Page layout dimensions (all measurements in cm, staff-size in points).
///
/// Derived from MusicXML `<defaults>` / `<page-layout>` / `<system-layout>`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageLayout {
    /// Page height in cm.
    #[serde(default, skip_serializing_if = "is_default")]
    pub page_height: Option<f64>,
    /// Page width in cm.
    #[serde(default, skip_serializing_if = "is_default")]
    pub page_width: Option<f64>,
    /// Left margin in cm.
    #[serde(default, skip_serializing_if = "is_default")]
    pub left_margin: Option<f64>,
    /// Right margin in cm.
    #[serde(default, skip_serializing_if = "is_default")]
    pub right_margin: Option<f64>,
    /// Top margin in cm.
    #[serde(default, skip_serializing_if = "is_default")]
    pub top_margin: Option<f64>,
    /// Bottom margin in cm.
    #[serde(default, skip_serializing_if = "is_default")]
    pub bottom_margin: Option<f64>,
    /// Distance between systems in cm.
    #[serde(default, skip_serializing_if = "is_default")]
    pub system_distance: Option<f64>,
    /// Distance from top margin to first system in cm.
    #[serde(default, skip_serializing_if = "is_default")]
    pub top_system_distance: Option<f64>,
    /// Staff size in points.
    #[serde(default, skip_serializing_if = "is_default")]
    pub staff_size: Option<f64>,
}

/// An entry in a score's child list: either a bare Part or a PartGroup.
///
/// Replaces the dynamic-dispatch `IRNode` children list from the Python
/// prototype with a typed Rust enum.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ScoreChild {
    Part(Part),
    PartGroup(PartGroup),
}

/// Root of the IR tree.
///
/// From lytk-py's `Score(IRNode)`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Score {
    #[serde(default, skip_serializing_if = "is_default")]
    pub metadata: ScoreMetadata,
    /// Page layout dimensions and staff sizing.
    #[serde(default, skip_serializing_if = "is_default")]
    pub page_layout: Option<PageLayout>,
    /// Direct children: parts and/or part groups.
    pub children: Vec<ScoreChild>,
}

impl Score {
    pub fn new() -> Self {
        Self {
            metadata: ScoreMetadata::default(),
            page_layout: None,
            children: Vec::new(),
        }
    }

    /// Return an iterator over all parts (including those nested in groups).
    pub fn parts(&self) -> Vec<&Part> {
        let mut result = Vec::new();
        for child in &self.children {
            match child {
                ScoreChild::Part(p) => result.push(p),
                ScoreChild::PartGroup(g) => g.collect_parts(&mut result),
            }
        }
        result
    }

    /// Return an iterator over all parts (mutable).
    pub fn parts_mut(&mut self) -> Vec<&mut Part> {
        let mut result = Vec::new();
        for child in &mut self.children {
            match child {
                ScoreChild::Part(p) => result.push(p),
                ScoreChild::PartGroup(g) => g.collect_parts_mut(&mut result),
            }
        }
        result
    }
}

impl Default for Score {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Display for Score {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let title = self.metadata.title.as_deref().unwrap_or("untitled");
        write!(f, "<Score {:?} parts={}>", title, self.parts().len())
    }
}

/// How a part group is styled in LilyPond (`StaffGroup`, `ChoirStaff`,
/// `PianoStaff`, `GrandStaff`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ContextType {
    StaffGroup,
    ChoirStaff,
    PianoStaff,
    GrandStaff,
}

impl ContextType {
    /// The LilyPond context name.
    pub fn ly_name(&self) -> &'static str {
        match self {
            Self::StaffGroup => "StaffGroup",
            Self::ChoirStaff => "ChoirStaff",
            Self::PianoStaff => "PianoStaff",
            Self::GrandStaff => "GrandStaff",
        }
    }
}

named_enum! {
    /// How a part group is bracketed (MusicXML's `<group-symbol>`).
    #[derive(Default)]
    pub enum GroupSymbol {
        #[default]
        Bracket => "bracket",
        Brace => "brace",
        Line => "line",
        Square => "square",
        NoSymbol => "none",
    }
}

/// A group of parts (StaffGroup, ChoirStaff, PianoStaff, etc.).
///
/// From lytk-py's `PartGroup(IRNode)`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PartGroup {
    /// Display name for the group.
    #[serde(default, skip_serializing_if = "is_default")]
    pub name: String,
    /// The LilyPond context: StaffGroup, ChoirStaff, PianoStaff, GrandStaff.
    pub group_type: ContextType,
    /// How the group is bracketed.
    #[serde(default, skip_serializing_if = "is_default")]
    pub bracket: GroupSymbol,
    /// Group number (from MusicXML).
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub number: u8,
    /// Children: parts or nested part groups.
    pub children: Vec<ScoreChild>,
}

impl PartGroup {
    pub fn new(group_type: ContextType) -> Self {
        Self {
            name: String::new(),
            group_type,
            bracket: GroupSymbol::Bracket,
            number: 1,
            children: Vec::new(),
        }
    }

    fn collect_parts<'a>(&'a self, out: &mut Vec<&'a Part>) {
        for child in &self.children {
            match child {
                ScoreChild::Part(p) => out.push(p),
                ScoreChild::PartGroup(g) => g.collect_parts(out),
            }
        }
    }

    fn collect_parts_mut<'a>(&'a mut self, out: &mut Vec<&'a mut Part>) {
        for child in &mut self.children {
            match child {
                ScoreChild::Part(p) => out.push(p),
                ScoreChild::PartGroup(g) => g.collect_parts_mut(out),
            }
        }
    }
}

impl std::fmt::Display for PartGroup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "<PartGroup {:?} children={}>",
            self.group_type.ly_name(),
            self.children.len()
        )
    }
}

// ---------------------------------------------------------------------------
// Played bar order (shared by MIDI export and ML representations)
// ---------------------------------------------------------------------------

#[derive(Clone, Default)]
struct BarMarks {
    forward: bool,
    backward: bool,
    times: Option<u8>,
    ending: Option<u8>,
    ending_end: bool,
}

/// Score-wide bar schedule: each measure's length, active meter/key, and the
/// order bars are played in (unfolding volta repeats and endings) with their
/// start positions in whole notes.
pub(crate) struct PlayedBars {
    pub(crate) len: Vec<Frac>,
    pub(crate) meter: Vec<Option<TimeSignature>>,
    pub(crate) key: Vec<Option<KeySignature>>,
    /// Played measure indices.
    pub(crate) order: Vec<usize>,
    /// Start (whole notes) of each played bar.
    pub(crate) start: Vec<Frac>,
    /// Where the music ends.
    pub(crate) end: Frac,
}

impl PlayedBars {
    pub(crate) fn new(parts: &[&Part], unfold: bool) -> Self {
        let zero = Frac::from_integer(0);
        let n = parts.iter().map(|p| p.measures.len()).max().unwrap_or(0);
        let (mut meter, mut key) = (None, None);
        let mut bars = Self {
            len: Vec::with_capacity(n),
            meter: Vec::with_capacity(n),
            key: Vec::with_capacity(n),
            order: Vec::new(),
            start: Vec::new(),
            end: zero,
        };
        let mut marks = vec![BarMarks::default(); n + 1];
        for i in 0..n {
            let at: Vec<&Measure> = parts.iter().filter_map(|p| p.measures.get(i)).collect();
            let attrs = || at.iter().filter_map(|m| m.attributes.as_ref());
            if let Some(t) = attrs().find_map(|a| a.time.clone()) {
                meter = Some(t);
            }
            if let Some(k) = attrs().find_map(|a| a.key) {
                key = Some(k);
            }
            let content = at.iter().map(|m| m.content_length()).max().unwrap_or(zero);
            let meter_len = meter
                .as_ref()
                .map(TimeSignature::beats_fraction)
                .filter(|l| *l > zero)
                .unwrap_or_else(|| Frac::from_integer(1));
            bars.len
                .push(if content > zero { content } else { meter_len });
            bars.meter.push(meter.clone());
            bars.key.push(key);
            for m in &at {
                read_bar_marks(m, i, &mut marks);
            }
        }
        bars.order = if unfold {
            played_bar_order(&marks[..n])
        } else {
            (0..n).collect()
        };
        let mut pos = zero;
        for &i in &bars.order {
            bars.start.push(pos);
            pos += bars.len[i];
        }
        bars.end = pos;
        bars
    }
}

fn read_bar_marks(m: &Measure, i: usize, marks: &mut [BarMarks]) {
    for (b, left) in [(&m.left_barline, true), (&m.right_barline, false)] {
        let Some(b) = b else { continue };
        let forward = b.repeat_direction == Some(RepeatDirection::Forward)
            || matches!(b.style, BarlineType::RepeatForward);
        let backward = b.repeat_direction == Some(RepeatDirection::Backward)
            || matches!(
                b.style,
                BarlineType::RepeatBackward | BarlineType::RepeatBoth
            );
        if forward {
            marks[if left { i } else { i + 1 }].forward = true;
        }
        if backward && !left {
            marks[i].backward = true;
            if b.style == BarlineType::RepeatBoth {
                marks[i + 1].forward = true;
            }
        }
        if b.repeat_times.is_some() {
            // A forward repeat on a right barline opens bar `i + 1`, so its
            // repeat count belongs to bar `i + 1` unless this barline also
            // closes a backward repeat.
            let target = if forward && !left && !backward {
                i + 1
            } else {
                i
            };
            marks[target].times = marks[target].times.or(b.repeat_times);
        }
        match b.ending_type {
            Some(EndingType::Start) if b.ending_number.is_some() => {
                marks[i].ending = b.ending_number
            }
            Some(EndingType::Stop | EndingType::Discontinue) => marks[i].ending_end = true,
            _ => {}
        }
    }
}

/// The order bars are played in: volta repeats with their endings.
/// With fewer endings than passes (e.g. 3 passes with 2 endings), extra passes
/// play the first ending (LilyPond's rule) before the final ending on the last pass.
fn played_bar_order(marks: &[BarMarks]) -> Vec<usize> {
    let n = marks.len();
    let ending_end = |i: usize| -> usize {
        (i..n)
            .find(|&j| {
                marks[j].ending_end
                    || marks[j].backward
                    || (j + 1 < n && (marks[j + 1].ending.is_some() || marks[j + 1].forward))
            })
            .unwrap_or(n.saturating_sub(1))
    };
    let repeat_info = |start: usize| -> (u32, u32) {
        let mut explicit = None;
        let mut last_ending = 0u32;
        for (j, m) in marks.iter().enumerate().skip(start) {
            if j > start && m.forward {
                break;
            }
            explicit = explicit.or(m.times);
            if let Some(e) = m.ending {
                last_ending = last_ending.max(e as u32);
            }
            if m.backward && m.times.is_some() {
                explicit = m.times;
            }
            if m.backward && last_ending == 0 && marks.get(j + 1).is_none_or(|x| x.ending.is_none())
            {
                break;
            }
        }
        let times = explicit.map(u32::from).unwrap_or(last_ending.max(2));
        (times, last_ending)
    };
    let mut order = Vec::new();
    let (mut i, mut pass, mut start) = (0usize, 1u32, 0usize);
    let mut jumped = false;
    let limit = n * 16 + 16;
    while i < n && order.len() < limit {
        if marks[i].forward && !jumped {
            start = i;
            pass = 1;
        }
        jumped = false;
        if let Some(num) = marks[i].ending {
            let end = ending_end(i);
            let (times, max_ending) = repeat_info(start);
            let last = (end + 1..n)
                .take_while(|&j| !marks[j].forward)
                .all(|j| marks[j].ending.is_none());
            // Extra passes when `times > max_ending >= 2` play ending 1 (LilyPond rule).
            let extra = if max_ending >= 2 {
                times.saturating_sub(max_ending)
            } else {
                0
            };
            let plays = if num == 1 && extra > 0 && marks[end].backward {
                pass <= 1 + extra
            } else if extra > 0 {
                pass == num as u32 + extra
            } else {
                num as u32 == pass || (last && pass > num as u32 && !marks[end].backward)
            };
            if !plays {
                i = end + 1;
                continue;
            }
            order.extend(i..=end);
            if marks[end].backward && pass < times {
                pass += 1;
                i = start;
                jumped = true;
                continue;
            }
            if pass >= times || last {
                pass = 1;
                start = end + 1;
            }
            i = end + 1;
            continue;
        }
        order.push(i);
        if marks[i].backward {
            let (times, _) = repeat_info(start);
            if pass < times {
                pass += 1;
                i = start;
                jumped = true;
                continue;
            }
            pass = 1;
            start = i + 1;
        }
        i += 1;
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn score_default() {
        let s = Score::new();
        assert!(s.parts().is_empty());
        assert!(s.metadata.title.is_none());
    }

    #[test]
    fn score_with_parts() {
        let mut s = Score::new();
        s.metadata.title = Some("Test".to_string());
        s.children.push(ScoreChild::Part(Part::new("P1")));
        s.children.push(ScoreChild::Part(Part::new("P2")));
        assert_eq!(s.parts().len(), 2);
    }

    #[test]
    fn score_nested_part_group() {
        let mut s = Score::new();
        let mut pg = PartGroup::new(ContextType::PianoStaff);
        pg.children.push(ScoreChild::Part(Part::new("P1")));
        pg.children.push(ScoreChild::Part(Part::new("P2")));
        s.children.push(ScoreChild::PartGroup(pg));
        // parts() should flatten into the group
        assert_eq!(s.parts().len(), 2);
    }

    #[test]
    fn score_display() {
        let mut s = Score::new();
        s.metadata.title = Some("Sonata".to_string());
        let display = format!("{}", s);
        assert!(display.contains("Sonata"));
    }
}
