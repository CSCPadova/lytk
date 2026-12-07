//! Lift a Score layout (Layer 2) to a Music tree (Layer 1).
//!
//! This pass converts the measure-based `Score → Part → Measure → Voice`
//! structure back into a `Music` tree, enabling round-trip conversion:
//! MusicXML → Score → Music tree → LilyPond.
//!
//! # Algorithm
//! 1. Wrap each Part in a `Context::Staff`.
//! 2. Multi-staff parts (staves > 1) are wrapped in `Context::PianoStaff`, one
//!    `Context::Staff` per staff, each lifted like a single-staff part.
//! 3. Measures are flattened into `Sequential` with `TimeSignature`/`KeySignature` events at changes.
//! 4. Multi-voice measures become `Simultaneous` blocks.
//! 5. Forward/Backup elements are converted to skips.

use super::annotation::Annotation;
use super::articulation::*;
use super::direction::{Barline, BarlineType, Direction, RepeatDirection};
use super::duration::{Duration, Frac};
use super::measure::{KeySignature, Measure, TimeSignature};
use super::music::{ContextType, Music, MusicDocument, RepeatType};
use super::note::{Note, VoiceElement};
use super::score::*;
use crate::ir::direction::EndingType;

/// Convert a `Score` to a `MusicDocument` with a Music tree.
pub fn lift_to_music(score: &Score) -> MusicDocument {
    let music = lift_score(score);
    MusicDocument {
        metadata: score.metadata.clone(),
        music,
    }
}

/// Convert a `Score` to a bare `Music` tree.
pub fn lift_score(score: &Score) -> Music {
    // A note's marks are its annotations.
    let score = super::voice::settled(super::marks::sunk(score));
    let score: &Score = &score;
    let mut parts = Vec::new();

    for child in &score.children {
        match child {
            ScoreChild::Part(p) => {
                parts.push(lift_part(p));
            }
            ScoreChild::PartGroup(pg) => {
                parts.push(lift_part_group(pg));
            }
        }
    }

    match parts.len() {
        0 => Music::empty(),
        1 => parts.into_iter().next().unwrap(),
        _ => Music::Simultaneous(parts),
    }
}

/// Lift a PartGroup to a Music tree.
fn lift_part_group(pg: &PartGroup) -> Music {
    let ctx_type = match pg.group_type {
        ContextType::PianoStaff | ContextType::GrandStaff | ContextType::ChoirStaff => {
            pg.group_type
        }
        _ => ContextType::StaffGroup,
    };

    let mut children = Vec::new();
    for child in &pg.children {
        match child {
            ScoreChild::Part(p) => children.push(lift_part(p)),
            ScoreChild::PartGroup(nested) => children.push(lift_part_group(nested)),
        }
    }

    let content = if children.len() == 1 {
        children.into_iter().next().unwrap()
    } else {
        Music::Simultaneous(children)
    };

    Music::Context {
        context_type: ctx_type,
        name: if pg.name.is_empty() {
            None
        } else {
            Some(pg.name.clone())
        },
        content: Box::new(content),
    }
}

/// Lift a single Part to a Music tree.
fn lift_part(part: &super::part::Part) -> Music {
    if part.staves > 1 {
        lift_multi_staff_part(part)
    } else {
        Music::Context {
            context_type: ContextType::Staff,
            name: part_name(part),
            content: Box::new(lift_measures(&part.measures, None)),
        }
    }
}

fn part_name(part: &super::part::Part) -> Option<String> {
    (!part.name.is_empty()).then(|| part.name.clone())
}

/// Lift a multi-staff Part into a PianoStaff context: each staff is lifted by the
/// same routine as a single-staff part, over only that staff's voices, clefs and
/// directions — so repeats, multi-voice bars and attributes behave identically.
fn lift_multi_staff_part(part: &super::part::Part) -> Music {
    let staves: Vec<Music> = (1..=part.staves)
        .map(|staff| Music::Context {
            context_type: ContextType::Staff,
            name: None,
            content: Box::new(lift_measures(&part.measures, Some(staff))),
        })
        .collect();

    Music::Context {
        context_type: ContextType::PianoStaff,
        name: part_name(part),
        content: Box::new(Music::Simultaneous(staves)),
    }
}

/// Get the staff number for a voice (from its first element).
fn voice_staff_number(voice: &super::voice::Voice) -> u8 {
    match voice.elements.first() {
        Some(VoiceElement::Note(n)) => n.staff,
        Some(VoiceElement::Rest(r)) => r.staff,
        Some(VoiceElement::Chord(c)) => c.staff,
        None => 1,
    }
}

/// Does `staff_num` belong to the staff being lifted? `None` lifts every staff.
/// Staff `0` means "unassigned" and goes to the first staff.
fn on_staff(staff: Option<u8>, staff_num: u8) -> bool {
    staff.is_none_or(|s| staff_num.max(1) == s)
}

/// Lift a sequence of measures into a Music tree.
///
/// `staff` restricts the lift to one staff of a multi-staff part.
fn lift_measures(measures: &[Measure], staff: Option<u8>) -> Music {
    let mut events: Vec<Music> = Vec::new();
    let mut prev_time: Option<TimeSignature> = None;
    let mut prev_key: Option<KeySignature> = None;

    let mut i = 0;
    // Where a repeat without a forward repeat sign goes back to: the start, a
    // finished repeat, a thick bar line.
    let mut section = true;
    while i < measures.len() {
        // Reconstruct `\repeat volta` groups from repeat barlines + volta endings.
        if is_repeat_forward(&measures[i]) || (section && implied_repeat(&measures[i..])) {
            let (repeat, next) =
                lift_repeat_group(measures, i, staff, &mut prev_time, &mut prev_key);
            events.push(repeat);
            i = next;
            section = true;
            continue;
        }
        lift_one_measure(
            &measures[i],
            staff,
            &mut events,
            &mut prev_time,
            &mut prev_key,
            false,
            (i == 0, i + 1 == measures.len()),
        );
        section = ends_section(&measures[i]);
        i += 1;
    }

    Music::Sequential(events)
}

/// True if a barline marks a repeat boundary or volta ending (structural — these
/// are represented by the `Music::Repeat` wrapper, not emitted as `\bar`).
fn is_structural_repeat_barline(b: &Barline) -> bool {
    b.repeat_direction.is_some()
        || b.ending_type.is_some()
        || matches!(
            b.style,
            BarlineType::RepeatForward | BarlineType::RepeatBackward | BarlineType::RepeatBoth
        )
}

/// A thick bar line (or a finished repeat) closes a section.
fn ends_section(m: &Measure) -> bool {
    is_repeat_backward(m)
        || m.right_barline
            .as_ref()
            .is_some_and(|b| matches!(b.style, BarlineType::Double | BarlineType::Final))
}

/// Whether a repeat starts at `ms[0]` without a forward repeat sign: a
/// backward repeat or an ending comes before any forward repeat or thick bar
/// line (ABC `C D|1 E F:|2 G A|]`, MusicXML with only a backward repeat).
fn implied_repeat(ms: &[Measure]) -> bool {
    for (k, m) in ms.iter().enumerate() {
        if k > 0 && (is_repeat_forward(m) || ends_section(&ms[k - 1])) {
            return false;
        }
        if (k > 0 && is_alternative_start(m)) || is_repeat_backward(m) {
            return true;
        }
    }
    false
}

fn is_repeat_forward(m: &Measure) -> bool {
    m.left_barline.as_ref().is_some_and(|b| {
        b.repeat_direction == Some(RepeatDirection::Forward)
            || matches!(
                b.style,
                BarlineType::RepeatForward | BarlineType::RepeatBoth
            )
    })
}

fn is_repeat_backward(m: &Measure) -> bool {
    m.right_barline.as_ref().is_some_and(|b| {
        b.repeat_direction == Some(RepeatDirection::Backward)
            || matches!(
                b.style,
                BarlineType::RepeatBackward | BarlineType::RepeatBoth
            )
    })
}

fn is_alternative_start(m: &Measure) -> bool {
    m.left_barline
        .as_ref()
        .is_some_and(|b| b.ending_type == Some(EndingType::Start))
}

/// An ending closes here (`discontinue` is a closed ending drawn open).
fn is_alternative_stop(m: &Measure) -> bool {
    m.right_barline.as_ref().is_some_and(|b| {
        matches!(
            b.ending_type,
            Some(EndingType::Stop | EndingType::Discontinue)
        )
    })
}

/// How many times a repeat plays, from its forward sign or else the backward
/// one (MusicXML puts `times=` on the backward repeat).
fn repeat_times(m: &Measure, forward: bool) -> Option<u16> {
    let b = if forward {
        m.left_barline.as_ref()
    } else {
        m.right_barline.as_ref()
    };
    b.and_then(|b| b.repeat_times).map(u16::from)
}

/// A measure with no musical content that only carries a backward-repeat barline —
/// the parser emits this as a repeat-close marker after `\alternative`; the
/// `Music::Repeat` wrapper makes it redundant.
fn is_empty_repeat_close(m: &Measure) -> bool {
    let no_content = m.voices.iter().all(|v| v.elements.is_empty())
        && m.directions.is_empty()
        && m.attributes.is_none();
    no_content && is_repeat_backward(m)
}

/// Lift a single measure's attributes, directions, voice content and (optionally)
/// its right barline into `events`. When `in_repeat` is set, structural repeat /
/// volta barlines are suppressed (the `Music::Repeat` wrapper represents them).
fn lift_one_measure(
    measure: &Measure,
    staff: Option<u8>,
    events: &mut Vec<Music>,
    prev_time: &mut Option<TimeSignature>,
    prev_key: &mut Option<KeySignature>,
    in_repeat: bool,
    (first, last): (bool, bool),
) {
    if let Some(ref attrs) = measure.attributes {
        if let Some(ref ts) = attrs.time {
            if prev_time.as_ref() != Some(ts) {
                events.push(Music::TimeSignature(ts.clone()));
                *prev_time = Some(ts.clone());
            }
        }
        if let Some(ref ks) = attrs.key {
            if prev_key.as_ref() != Some(ks) {
                events.push(Music::KeySignature(*ks));
                *prev_key = Some(*ks);
            }
        }
        for (&staff_num, clef) in &attrs.clefs {
            if on_staff(staff, staff_num) {
                events.push(Music::Clef(*clef));
            }
        }
        if let Some(t) = attrs.transpose {
            events.push(Music::Transposition(t));
        }
    }

    // A bar that isn't as long as its meter (an ABC bar line is where a bar
    // ends; MusicXML measures can be irregular) says how long it is. Not the
    // opening pickup (that is `partial_duration`), a short last bar (the
    // music just ends there) or a cadenza.
    let len: Frac = measure.content_length();
    if let Some(meter) = prev_time.as_ref().map(TimeSignature::beats_fraction) {
        let pickup = first && measure.implicit;
        let ending = last && len < meter;
        if len > Frac::from_integer(0)
            && len != meter
            && !measure.senza_misura
            && !pickup
            && !ending
        {
            events.push(Music::Partial(Duration::new(len)));
        }
    }

    // Directions and chord symbols, where they happen in the bar: woven into
    // the (first) voice at their offsets.
    let mut marks: Vec<(Frac, Music)> = measure
        .directions
        .iter()
        .filter(|d| on_staff(staff, d.staff))
        .map(|d| {
            let mut d = d.clone();
            let at = std::mem::take(&mut d.offset);
            (at, lift_direction(&d))
        })
        .collect();
    if staff.is_none_or(|s| s == 1) {
        marks.extend(measure.harmonies.iter().map(|h| {
            let mut h = h.clone();
            let at = std::mem::take(&mut h.offset).max(Frac::from_integer(0));
            (at, Music::Harmony(h))
        }));
    }
    marks.sort_by_key(|m| m.0);

    let voices: Vec<_> = measure
        .voices
        .iter()
        .filter(|v| on_staff(staff, voice_staff_number(v)))
        .collect();
    match voices.as_slice() {
        [] if staff.is_some() => {
            // This staff has nothing in the bar: hold its place so it stays in
            // step with the other staves.
            let fill = measure.content_length();
            let mut filler = Vec::new();
            if fill > Frac::from_integer(0) {
                filler.push(Music::Skip {
                    duration: Duration::new(fill),
                });
            }
            events.extend(weave(filler, marks));
        }
        [] => events.extend(marks.into_iter().map(|m| m.1)),
        [voice] => events.extend(weave(lift_voice_elements(&voice.elements), marks)),
        _ => events.push(Music::Simultaneous(
            voices
                .iter()
                .enumerate()
                .map(|(k, v)| {
                    let marks = if k == 0 {
                        std::mem::take(&mut marks)
                    } else {
                        Vec::new()
                    };
                    Music::Sequential(weave(lift_voice_elements(&v.elements), marks))
                })
                .collect(),
        )),
    }

    if let Some(ref barline) = measure.right_barline {
        if !(in_repeat && is_structural_repeat_barline(barline)) {
            events.push(Music::Barline(barline.clone()));
        }
    }
}

/// Reconstruct a `Music::Repeat` starting at `measures[start]` (which carries a
/// forward-repeat barline). Returns the repeat node and the index of the first
/// measure after the group.
fn lift_repeat_group(
    measures: &[Measure],
    start: usize,
    staff: Option<u8>,
    prev_time: &mut Option<TimeSignature>,
    prev_key: &mut Option<KeySignature>,
) -> (Music, usize) {
    let mut i = start;
    let mut body_events: Vec<Music> = Vec::new();

    // Repeat count from the forward barline (`\repeat volta N` / `times="N"`),
    // falling back to 2 when unspecified.
    let mut times = repeat_times(&measures[start], true);

    // Body: from the forward-repeat measure up to (but not including) the first
    // alternative, or up to and including a measure that closes with a backward
    // repeat (the no-alternative case).
    loop {
        let m = &measures[i];
        if i != start && is_alternative_start(m) {
            break;
        }
        let ends = (i == 0, i + 1 == measures.len());
        lift_one_measure(m, staff, &mut body_events, prev_time, prev_key, true, ends);
        let closed = is_repeat_backward(m);
        i += 1;
        if closed {
            // Plain repeat, no alternatives.
            let repeat = Music::Repeat {
                repeat_type: RepeatType::Volta,
                count: times.or(repeat_times(m, false)).unwrap_or(2),
                body: Box::new(Music::Sequential(body_events)),
                alternatives: Vec::new(),
            };
            return (repeat, i);
        }
        if i >= measures.len() || is_alternative_start(&measures[i]) {
            break;
        }
    }

    // Alternatives: each runs from a start-ending measure to its stop-ending measure.
    let mut alternatives: Vec<Music> = Vec::new();
    // The last ending closed with a repeat sign: the pass after it skips it.
    let mut repeats_after = false;
    // An ending that opens a repeat starts that repeat instead (45e's
    // `[2 |:`), once the first ending closed this one.
    while i < measures.len()
        && is_alternative_start(&measures[i])
        && !(repeats_after && is_repeat_forward(&measures[i]))
    {
        let mut alt_events: Vec<Music> = Vec::new();
        loop {
            let m = &measures[i];
            let stops = is_alternative_stop(m);
            repeats_after = is_repeat_backward(m);
            if repeats_after {
                times = times.or(repeat_times(m, false));
            }
            let ends = (i == 0, i + 1 == measures.len());
            lift_one_measure(m, staff, &mut alt_events, prev_time, prev_key, true, ends);
            i += 1;
            // An ending also ends where a new repeat starts.
            if stops
                || i >= measures.len()
                || is_alternative_start(&measures[i])
                || is_repeat_forward(&measures[i])
            {
                break;
            }
        }
        alternatives.push(Music::Sequential(alt_events));
    }
    // MusicXML's `|: A |1 B :| C` plays A B A C: in the IR's (LilyPond's)
    // terms, an empty last alternative.
    if repeats_after {
        alternatives.push(Music::Sequential(Vec::new()));
    }

    // Drop the redundant empty backward-repeat close measure, if present.
    if i < measures.len() && is_empty_repeat_close(&measures[i]) {
        i += 1;
    }

    // Prefer the explicit count; otherwise fall back to the alternative count
    // (a 2-ending repeat plays at least twice).
    let count = times.unwrap_or_else(|| alternatives.len().max(2) as u16);
    let repeat = Music::Repeat {
        repeat_type: RepeatType::Volta,
        count,
        body: Box::new(Music::Sequential(body_events)),
        alternatives,
    };
    (repeat, i)
}

/// A voice's music with `marks` (sorted by offset in the bar) put before the
/// first element starting at or after each; those past the end go last. A
/// chord symbol that changes during a note goes on that note: the tree can't
/// place it mid-note, and the next note may be in the next bar.
fn weave(music: Vec<Music>, marks: Vec<(Frac, Music)>) -> Vec<Music> {
    if marks.is_empty() {
        return music;
    }
    let mut out = Vec::with_capacity(music.len() + marks.len());
    let mut marks = marks.into_iter().peekable();
    let mut t = Frac::from_integer(0);
    for m in music {
        let end = t + m.written_length();
        while let Some((_, mark)) =
            marks.next_if(|(at, mark)| *at <= t || (matches!(mark, Music::Harmony(_)) && *at < end))
        {
            out.push(mark);
        }
        t = end;
        out.push(m);
    }
    out.extend(marks.map(|m| m.1));
    out
}

/// Convert a Direction to a Music node.
fn lift_direction(dir: &Direction) -> Music {
    if let Some(clef) = dir.clef {
        return Music::Clef(clef);
    }
    if let Some(ref tempo) = dir.tempo {
        return Music::Tempo(tempo.clone());
    }
    Music::Direction(Box::new(dir.clone()))
}

/// Convert voice elements to a list of Music nodes.
fn lift_voice_elements(elements: &[VoiceElement]) -> Vec<Music> {
    let mut result = Vec::new();

    for elem in elements {
        match elem {
            VoiceElement::Note(n) => {
                let note = Music::Note {
                    pitch: n.pitch,
                    duration: n.duration.clone(),
                    annotations: note_to_annotations(n),
                };
                result.push(if n.is_grace {
                    Music::Grace {
                        content: Box::new(note),
                        slash: n.grace_slash,
                    }
                } else {
                    note
                });
            }
            VoiceElement::Rest(r) => {
                if r.is_spacer {
                    result.push(Music::Skip {
                        duration: r.duration.clone(),
                    });
                } else {
                    result.push(Music::Rest {
                        duration: r.duration.clone(),
                        is_measure_rest: r.is_measure_rest,
                    });
                }
            }
            VoiceElement::Chord(c) => {
                let pitches: Vec<(super::pitch::Pitch, Vec<Annotation>)> = c
                    .notes
                    .iter()
                    .map(|n| (n.pitch, note_to_annotations(n)))
                    .collect();
                let mut annotations = Vec::new();
                if let Some(arp) = &c.arpeggio {
                    annotations.push(Annotation::Arpeggio(*arp));
                }
                let chord = Music::Chord {
                    pitches,
                    duration: c.duration.clone(),
                    annotations,
                };
                // A grace chord takes no time, as a grace note doesn't.
                result.push(match c.notes.first() {
                    Some(n) if n.is_grace => Music::Grace {
                        content: Box::new(chord),
                        slash: n.grace_slash,
                    },
                    _ => chord,
                });
            }
        }
    }

    result
}

/// Convert a Layer 2 Note's annotations back to the Annotation enum.
fn note_to_annotations(note: &Note) -> Vec<Annotation> {
    let mut anns = Vec::new();

    for a in &note.articulations {
        anns.push(Annotation::Articulation(a.clone()));
    }
    for o in &note.ornaments {
        anns.push(Annotation::Ornament(o.clone()));
    }
    for t in &note.technicals {
        anns.push(Annotation::Technical(t.clone()));
    }
    for d in &note.dynamics {
        anns.push(Annotation::Dynamic(d.clone()));
    }
    for w in &note.wedges {
        anns.push(Annotation::Wedge(w.clone()));
    }
    for s in &note.slurs {
        match s.slur_type {
            StartStop::Start => anns.push(Annotation::SlurStart {
                number: s.number,
                placement: s.placement,
            }),
            StartStop::Stop => anns.push(Annotation::SlurStop { number: s.number }),
            StartStop::Continue => {}
        }
    }
    for t in &note.ties {
        match t.tie_type {
            StartStop::Start => anns.push(Annotation::TieStart),
            StartStop::Stop => anns.push(Annotation::TieStop),
            StartStop::Continue => {}
        }
    }
    // The source's beams, as groups: the levels are the engraver's.
    for b in note.beams.iter().filter(|b| b.number == 1) {
        match b.beam_type {
            BeamValue::Begin => anns.push(Annotation::BeamStart),
            BeamValue::End => anns.push(Annotation::BeamStop),
            _ => {}
        }
    }
    if note.no_auto_beam {
        anns.push(Annotation::NoAutoBeam);
    }
    if let Some(ref f) = note.fermata {
        anns.push(Annotation::Fermata(f.clone()));
    }
    if let Some(v) = note.velocity {
        anns.push(Annotation::Velocity(v));
    }
    if note.tremolo_marks > 0 {
        anns.push(Annotation::Tremolo {
            marks: note.tremolo_marks,
        });
    }
    if let Some(g) = &note.glissando {
        anns.push(Annotation::Glissando(*g));
    }
    for td in &note.text_directions {
        anns.push(Annotation::Text(td.clone()));
    }
    for l in &note.lyrics {
        anns.push(Annotation::Lyric(l.clone()));
    }

    anns
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::duration::Duration;
    use crate::ir::measure::{KeyMode, Measure, MeasureAttributes};
    use crate::ir::note::Rest;
    use crate::ir::part::Part;
    use crate::ir::pitch::{Pitch, PitchStep};
    use crate::ir::voice::Voice;

    fn make_note(step: PitchStep, octave: i32) -> Note {
        Note::new(Pitch::new(step, octave), Duration::quarter())
    }

    fn make_score_with_part(measures: Vec<Measure>) -> Score {
        let mut score = Score::new();
        let mut part = Part::new("P1");
        part.measures = measures;
        score.children.push(ScoreChild::Part(part));
        score
    }

    #[test]
    fn a_voice_crossing_staves_is_lifted_on_its_own() {
        // `lytk transpose` wrote the whole bar on the staff it starts on.
        use crate::adapters::{ly_to_ir::LyToIrAdapter, ToIrAdapter};
        fn notes(m: &Music) -> usize {
            let within: usize = m.children().iter().chain(m.inner()).map(notes).sum();
            within + usize::from(matches!(m, Music::Note { .. }))
        }
        let src = r#"\new PianoStaff << \new Staff = "up" {
            e''1 | \change Staff = "down" c4 d \change Staff = "up" e'' f'' | g''1 }
            \new Staff = "down" { \clef bass c,1 | c,1 | c,1 } >>"#;
        let score = LyToIrAdapter::new().convert_str(src).unwrap();
        let Music::Context { content, .. } = lift_score(&score) else {
            panic!("a piano staff");
        };
        let staves: Vec<usize> = content.children().iter().map(notes).collect();
        assert_eq!(staves, [6, 3]);
    }

    #[test]
    fn test_lift_empty_score() {
        let score = Score::new();
        let doc = lift_to_music(&score);
        assert!(doc.music.is_empty());
    }

    #[test]
    fn test_lift_single_note() {
        let mut m = Measure::new(1);
        let mut v = Voice::new(1);
        v.elements
            .push(VoiceElement::Note(Box::new(make_note(PitchStep::C, 4))));
        m.voices.push(v);

        let score = make_score_with_part(vec![m]);
        let doc = lift_to_music(&score);

        // Should be Context(Staff, Sequential([Note]))
        match &doc.music {
            Music::Context {
                context_type,
                content,
                ..
            } => {
                assert_eq!(*context_type, ContextType::Staff);
                match content.as_ref() {
                    Music::Sequential(items) => {
                        assert!(items.iter().any(|m| matches!(m, Music::Note { .. })));
                    }
                    _ => panic!("Expected Sequential"),
                }
            }
            _ => panic!("Expected Context"),
        }
    }

    #[test]
    fn test_lift_with_time_sig() {
        let mut m = Measure::new(1);
        m.attributes = Some(MeasureAttributes {
            time: Some(TimeSignature {
                beats: "3".to_string(),
                beat_type: 4,
                symbol: None,
            }),
            ..MeasureAttributes::default()
        });
        let mut v = Voice::new(1);
        v.elements
            .push(VoiceElement::Note(Box::new(make_note(PitchStep::C, 4))));
        m.voices.push(v);

        let score = make_score_with_part(vec![m]);
        let doc = lift_to_music(&score);

        // Should contain a TimeSignature event
        match &doc.music {
            Music::Context { content, .. } => match content.as_ref() {
                Music::Sequential(items) => {
                    assert!(items.iter().any(|m| matches!(m, Music::TimeSignature(_))));
                }
                _ => panic!("Expected Sequential"),
            },
            _ => panic!("Expected Context"),
        }
    }

    #[test]
    fn test_lift_multi_voice() {
        let mut m = Measure::new(1);
        let mut v1 = Voice::new(1);
        v1.elements
            .push(VoiceElement::Note(Box::new(make_note(PitchStep::C, 4))));
        let mut v2 = Voice::new(2);
        v2.elements
            .push(VoiceElement::Note(Box::new(make_note(PitchStep::E, 3))));
        m.voices.push(v1);
        m.voices.push(v2);

        let score = make_score_with_part(vec![m]);
        let doc = lift_to_music(&score);

        // Should contain a Simultaneous block for the voices
        match &doc.music {
            Music::Context { content, .. } => match content.as_ref() {
                Music::Sequential(items) => {
                    assert!(items.iter().any(|m| matches!(m, Music::Simultaneous(_))));
                }
                _ => panic!("Expected Sequential"),
            },
            _ => panic!("Expected Context"),
        }
    }

    #[test]
    fn test_lift_spacer_rest() {
        let mut m = Measure::new(1);
        let mut v = Voice::new(1);
        let mut r = Rest::new(Duration::whole());
        r.is_spacer = true;
        v.elements.push(VoiceElement::Rest(r));
        m.voices.push(v);

        let score = make_score_with_part(vec![m]);
        let doc = lift_to_music(&score);

        match &doc.music {
            Music::Context { content, .. } => match content.as_ref() {
                Music::Sequential(items) => {
                    assert!(items.iter().any(|m| matches!(m, Music::Skip { .. })));
                }
                _ => panic!("Expected Sequential"),
            },
            _ => panic!("Expected Context"),
        }
    }

    #[test]
    fn test_lift_round_trip() {
        // Build a simple score, lift to Music, lower back to Score
        let mut m1 = Measure::new(1);
        m1.attributes = Some(MeasureAttributes {
            time: Some(TimeSignature {
                beats: "4".to_string(),
                beat_type: 4,
                symbol: None,
            }),
            key: Some(KeySignature {
                fifths: 0,
                mode: KeyMode::Major,
            }),
            ..MeasureAttributes::default()
        });
        let mut v = Voice::new(1);
        v.elements
            .push(VoiceElement::Note(Box::new(make_note(PitchStep::C, 4))));
        v.elements
            .push(VoiceElement::Note(Box::new(make_note(PitchStep::D, 4))));
        v.elements
            .push(VoiceElement::Note(Box::new(make_note(PitchStep::E, 4))));
        v.elements
            .push(VoiceElement::Note(Box::new(make_note(PitchStep::F, 4))));
        m1.voices.push(v);

        let score = make_score_with_part(vec![m1]);

        // Lift to music
        let doc = lift_to_music(&score);

        // Lower back to score
        let score2 = crate::ir::lower::lower_to_score(&doc);

        // Should have same number of parts and measures
        assert_eq!(score2.parts().len(), 1);
        assert_eq!(score2.parts()[0].measures.len(), 1);
        assert_eq!(score2.parts()[0].measures[0].voices[0].elements.len(), 4);
    }
}
