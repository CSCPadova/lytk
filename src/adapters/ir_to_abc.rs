//! IR → ABC notation adapter (EET2).
//!
//! Emits an IR [`Score`] directly as an ABC 2.1 tune: an `X/T/C/M/L/K` header
//! followed by the note/rest/chord/barline body (and `V:` blocks for multi-part
//! or multi-staff scores). The unit note length `L:` is fixed at `1/8`; every
//! duration is rendered as a multiple of it.
//!
//! Pitches keep the score's spelling. An accidental is printed whenever a
//! standard reader would otherwise sound something else — under either ABC
//! accidental rule: carried in the same octave (abcm2ps, abc2svg) or in every
//! octave (the ABC 2.1 text's default).

use std::collections::{HashMap, VecDeque};

use crate::ir::articulation::{
    ArticulationType, BeamValue, OrnamentType, Placement, StartStop, SyllabicType, TechnicalType,
    TieEvent, WedgeType,
};
use crate::ir::direction::{
    Barline, BarlineLocation, BarlineType, Direction, EndingType, RepeatDirection, TempoDirection,
};
use crate::ir::duration::{Duration, Frac};
use crate::ir::harmony::{lead_sheet_suffix, ChordKind, Harmony};
use crate::ir::measure::{
    Clef, ClefSign, KeyMode, KeySignature, Measure, TimeSignature, TimeSymbol, Transpose,
};
use crate::ir::note::{Chord, Note, Rest, VoiceElement};
use crate::ir::part::Part;
use crate::ir::pitch::{respell, Pitch};
use crate::ir::score::Score;

use super::{FromIrAdapter, Result};

/// Bars per output line — ABC convention, and it keeps lines readable.
const BARS_PER_LINE: usize = 4;

/// The unit note length used for emission (`L:1/8`).
const UNIT_LENGTH: Frac = Frac::new_raw(1, 8);

/// Most bar lines a voice is written with.
const MAX_BARS: usize = crate::ir::timeline::MAX_BARS;

/// Marks a token that joins the one before it (no space: a beam).
const GLUE: char = '\u{1}';

/// Adapter that emits ABC notation.
#[derive(Default)]
pub struct IrToAbcAdapter;

impl IrToAbcAdapter {
    pub fn new() -> Self {
        Self
    }
}

/// A score is written with its beams: ABC beams by spacing, so what the
/// source left to the engraver is engraved first.
impl FromIrAdapter for IrToAbcAdapter {
    fn convert(&self, score: &Score) -> Result<String> {
        let mut score = score.clone();
        crate::ir::beams::engrave(&mut score);
        let settled = crate::ir::voice::settled(crate::ir::marks::sunk(&score));
        emit_tune(&settled)
    }

    fn write(&self, score: &Score, path: &std::path::Path) -> Result<()> {
        std::fs::write(path, self.convert(score)?)?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Internal flat event stream built directly from Score measures
// ---------------------------------------------------------------------------

#[derive(Clone)]
enum AbcEv {
    Elem(VoiceElement),
    Grace {
        elems: Vec<VoiceElement>,
        slash: bool,
    },
    /// Bar-local simultaneous voices (first is emitted inline, rest as `&`).
    Layers(Vec<Vec<AbcEv>>),
    Time(TimeSignature),
    Key(KeySignature),
    Transpose(Transpose),
    Clef(Clef),
    Tempo(TempoDirection),
    Direction(Box<Direction>),
    Harmony(Harmony),
    Barline(Barline),
    Partial(Frac),
}

struct OutVoice {
    name: Option<String>,
    events: Vec<AbcEv>,
}

fn sanitize_line(s: &str) -> String {
    s.replace(['\r', '\n'], " ")
}

fn sanitize_quoted(s: &str) -> String {
    s.replace(['\r', '\n'], " ").replace('"', "'")
}

fn emit_tune(score: &Score) -> Result<String> {
    let voices: Vec<OutVoice> = score_voices(score)
        .into_iter()
        .filter(|v| has_audible(&v.events))
        .collect();

    let first_time = voices
        .iter()
        .flat_map(|v| v.events.iter())
        .find_map(|m| match m {
            AbcEv::Time(t) => Some(t.clone()),
            _ => None,
        });
    let first_key = voices
        .iter()
        .flat_map(|v| v.events.iter())
        .find_map(|m| match m {
            AbcEv::Key(k) => Some(*k),
            _ => None,
        });
    let first_tempo = voices.first().and_then(|v| {
        v.events
            .iter()
            .take_while(|m| sounding_duration(m).is_none())
            .find_map(|m| match m {
                AbcEv::Tempo(t) => Some(t.clone()),
                _ => None,
            })
    });
    let init_bar = first_time.as_ref().map(|t| t.beats_fraction());
    let pickup = score
        .metadata
        .partial_duration
        .as_ref()
        .map(|d| d.actual_duration());

    let mut out = String::new();
    out.push_str("X:1\n");
    if let Some(title) = &score.metadata.title {
        out.push_str(&format!("T:{}\n", sanitize_line(title)));
    }
    if let Some(composer) = &score.metadata.composer {
        out.push_str(&format!("C:{}\n", sanitize_line(composer)));
    }
    if let Some(ts) = &first_time {
        out.push_str(&format!("M:{}\n", meter_to_abc(ts)));
    }
    out.push_str("L:1/8\n");
    if let Some(q) = first_tempo.as_ref().and_then(tempo_to_abc) {
        out.push_str(&format!("Q:{q}\n"));
    }
    let clef_setting = |events: &[AbcEv]| {
        opening_clef(events).map_or(String::new(), |c| format!(" clef={}", clef_to_abc(&c)))
    };
    out.push_str(&format!(
        "K:{}{}\n",
        first_key
            .as_ref()
            .map(key_to_abc)
            .unwrap_or_else(|| "C".to_string()),
        match voices.as_slice() {
            [one] => clef_setting(&one.events),
            _ => String::new(),
        }
    ));

    match voices.len() {
        0 => {
            out.push('\n');
        }
        1 => {
            let body = emit_body(
                &voices[0].events,
                first_time.as_ref(),
                first_key,
                first_tempo.as_ref(),
                init_bar,
                pickup,
            )?;
            out.push_str(body.trim_end());
            out.push('\n');
        }
        _ => {
            for (i, v) in voices.iter().enumerate() {
                let id = i + 1;
                let clef = clef_setting(&v.events);
                match &v.name {
                    Some(n) => {
                        out.push_str(&format!("V:{id} name=\"{}\"{clef}\n", sanitize_quoted(n)))
                    }
                    None => out.push_str(&format!("V:{id}{clef}\n")),
                }
                let body = emit_body(
                    &v.events,
                    first_time.as_ref(),
                    first_key,
                    first_tempo.as_ref(),
                    init_bar,
                    pickup,
                )?;
                out.push_str(body.trim_end());
                out.push('\n');
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Score → per-staff AbcEv streams (with repeat/ending reconstruction)
// ---------------------------------------------------------------------------

fn score_voices(score: &Score) -> Vec<OutVoice> {
    let mut out = Vec::new();
    for part in score.parts() {
        let staves = part.staves.max(1);
        if staves <= 1 {
            out.push(OutVoice {
                name: (!part.name.is_empty()).then(|| part.name.clone()),
                events: extract_measures(part, None),
            });
        } else {
            for staff in 1..=staves {
                out.push(OutVoice {
                    name: None,
                    events: extract_measures(part, Some(staff)),
                });
            }
        }
    }
    out
}

fn on_staff(staff: Option<u8>, staff_num: u8) -> bool {
    staff.is_none_or(|s| staff_num.max(1) == s)
}

fn voice_staff_number(v: &crate::ir::voice::Voice) -> u8 {
    v.staff().unwrap_or(1)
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

fn is_alternative_stop(m: &Measure) -> bool {
    m.right_barline.as_ref().is_some_and(|b| {
        matches!(
            b.ending_type,
            Some(EndingType::Stop | EndingType::Discontinue)
        )
    })
}

fn is_structural_repeat_barline(b: &Barline) -> bool {
    b.repeat_direction.is_some()
        || b.ending_type.is_some()
        || matches!(
            b.style,
            BarlineType::RepeatForward | BarlineType::RepeatBackward | BarlineType::RepeatBoth
        )
}

fn ends_section(m: &Measure) -> bool {
    is_repeat_backward(m)
        || m.right_barline
            .as_ref()
            .is_some_and(|b| matches!(b.style, BarlineType::Double | BarlineType::Final))
}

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

fn repeat_times(m: &Measure, forward: bool) -> Option<u16> {
    let b = if forward {
        m.left_barline.as_ref()
    } else {
        m.right_barline.as_ref()
    };
    b.and_then(|b| b.repeat_times).map(u16::from)
}

fn extract_measures(part: &Part, staff: Option<u8>) -> Vec<AbcEv> {
    let measures = &part.measures;
    let mut events = Vec::new();
    let mut prev_time: Option<TimeSignature> = None;
    let mut prev_key: Option<KeySignature> = None;

    let mut i = 0;
    let mut section = true;
    while i < measures.len() {
        if is_repeat_forward(&measures[i]) || (section && implied_repeat(&measures[i..])) {
            i = extract_repeat_group(
                measures,
                i,
                staff,
                &mut events,
                &mut prev_time,
                &mut prev_key,
            );
            section = true;
            continue;
        }
        extract_one_measure(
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
    events
}

fn extract_repeat_group(
    measures: &[Measure],
    start: usize,
    staff: Option<u8>,
    out: &mut Vec<AbcEv>,
    prev_time: &mut Option<TimeSignature>,
    prev_key: &mut Option<KeySignature>,
) -> usize {
    let mut i = start;
    let mut body = Vec::new();
    let mut times = repeat_times(&measures[start], true);

    let mut plain_closed = false;
    loop {
        let m = &measures[i];
        if i != start && is_alternative_start(m) {
            break;
        }
        let ends = (i == 0, i + 1 == measures.len());
        extract_one_measure(m, staff, &mut body, prev_time, prev_key, true, ends);
        let closed = is_repeat_backward(m);
        i += 1;
        if closed {
            times = times.or(repeat_times(m, false));
            plain_closed = true;
            break;
        }
        if i >= measures.len() || is_alternative_start(&measures[i]) {
            break;
        }
    }

    let mut alternatives: Vec<Vec<AbcEv>> = Vec::new();
    let mut repeats_after = false;
    if !plain_closed {
        while i < measures.len()
            && is_alternative_start(&measures[i])
            && !(repeats_after && is_repeat_forward(&measures[i]))
        {
            let mut alt = Vec::new();
            loop {
                let m = &measures[i];
                let stops = is_alternative_stop(m);
                repeats_after = is_repeat_backward(m);
                if repeats_after {
                    times = times.or(repeat_times(m, false));
                }
                let ends = (i == 0, i + 1 == measures.len());
                extract_one_measure(m, staff, &mut alt, prev_time, prev_key, true, ends);
                i += 1;
                if stops
                    || i >= measures.len()
                    || is_alternative_start(&measures[i])
                    || is_repeat_forward(&measures[i])
                {
                    break;
                }
            }
            alternatives.push(alt);
        }
        if repeats_after {
            alternatives.push(Vec::new());
        }
    }

    // Skip empty trailing repeat-close measure if present.
    if i < measures.len() {
        let m = &measures[i];
        let no_content = m.voices.iter().all(|v| v.elements.is_empty())
            && m.directions.is_empty()
            && m.attributes.is_none();
        if no_content && is_repeat_backward(m) {
            i += 1;
        }
    }

    // An unclosed forward repeat (`|:` with neither `:|` nor alternatives) plays
    // once; don't fabricate a closing `:|`.
    if !plain_closed && alternatives.is_empty() {
        out.push(AbcEv::Barline(Barline {
            style: BarlineType::RepeatForward,
            location: BarlineLocation::Left,
            repeat_direction: Some(RepeatDirection::Forward),
            ..Barline::default()
        }));
        out.extend(body);
        return i;
    }

    let count = times.unwrap_or_else(|| (alternatives.len().max(2)) as u16);
    // Passes past what ABC's volta signs play are written out before `|:`.
    let extra = (count as usize).saturating_sub(alternatives.len().max(2));
    for _ in 0..extra {
        out.extend(body.iter().cloned());
        if let Some(first) = alternatives.first() {
            out.extend(first.iter().cloned());
        }
    }
    out.push(AbcEv::Barline(Barline {
        style: BarlineType::RepeatForward,
        location: BarlineLocation::Left,
        repeat_direction: Some(RepeatDirection::Forward),
        ..Barline::default()
    }));
    out.extend(body);

    let last_repeats = alternatives.last().is_some_and(Vec::is_empty);
    if last_repeats {
        alternatives.pop();
    }
    let backward = || Barline {
        style: BarlineType::RepeatBackward,
        repeat_direction: Some(RepeatDirection::Backward),
        ..Barline::default()
    };
    if alternatives.is_empty() {
        out.push(AbcEv::Barline(backward()));
    }
    for (k, alt) in alternatives.iter().enumerate() {
        let number = u8::try_from(k + 1).unwrap_or(u8::MAX);
        out.push(AbcEv::Barline(Barline {
            location: BarlineLocation::Left,
            ending_number: Some(number),
            ending_type: Some(EndingType::Start),
            ..Barline::default()
        }));
        out.extend(alt.iter().cloned());
        let mut close = if k + 1 < alternatives.len() || last_repeats {
            backward()
        } else {
            Barline {
                style: BarlineType::Double,
                ..Barline::default()
            }
        };
        close.ending_number = Some(number);
        close.ending_type = Some(EndingType::Stop);
        out.push(AbcEv::Barline(close));
    }
    i
}

fn extract_one_measure(
    measure: &Measure,
    staff: Option<u8>,
    events: &mut Vec<AbcEv>,
    prev_time: &mut Option<TimeSignature>,
    prev_key: &mut Option<KeySignature>,
    in_repeat: bool,
    (first, last): (bool, bool),
) {
    if let Some(ref attrs) = measure.attributes {
        if let Some(ref ts) = attrs.time {
            if prev_time.as_ref() != Some(ts) {
                events.push(AbcEv::Time(ts.clone()));
                *prev_time = Some(ts.clone());
            }
        }
        if let Some(ref ks) = attrs.key {
            if prev_key.as_ref() != Some(ks) {
                events.push(AbcEv::Key(*ks));
                *prev_key = Some(*ks);
            }
        }
        let mut clefs: Vec<(u8, Clef)> = attrs
            .clefs
            .iter()
            .filter(|(&s, _)| on_staff(staff, s))
            .map(|(&s, &c)| (s, c))
            .collect();
        clefs.sort_by_key(|(s, _)| *s);
        for (_, clef) in clefs {
            events.push(AbcEv::Clef(clef));
        }
        if let Some(t) = attrs.transpose {
            events.push(AbcEv::Transpose(t));
        }
    }

    let len = measure.content_length();
    if let Some(meter) = prev_time.as_ref().map(TimeSignature::beats_fraction) {
        let pickup = first && measure.implicit;
        let ending = last && len < meter;
        let unbarred_single = first && last && measure.right_barline.is_none() && len > meter;
        if len > Frac::from_integer(0)
            && len != meter
            && !measure.senza_misura
            && !pickup
            && !ending
            && !unbarred_single
        {
            events.push(AbcEv::Partial(len));
        }
    }

    let mut marks: Vec<(Frac, AbcEv)> = Vec::new();
    for d in measure
        .directions
        .iter()
        .filter(|d| on_staff(staff, d.staff))
    {
        let at = d.offset;
        if let Some(c) = d.clef {
            marks.push((at, AbcEv::Clef(c)));
        }
        if let Some(ref t) = d.tempo {
            marks.push((at, AbcEv::Tempo(t.clone())));
        }
        if d.dynamic.is_some() || d.wedge.is_some() || d.text.is_some() {
            marks.push((at, AbcEv::Direction(Box::new(d.clone()))));
        }
    }
    if staff.is_none_or(|s| s == 1) {
        for h in &measure.harmonies {
            let at = h.offset.max(Frac::from_integer(0));
            marks.push((at, AbcEv::Harmony(h.clone())));
        }
    }
    marks.sort_by_key(|m| m.0);

    let voices: Vec<_> = measure
        .voices
        .iter()
        .filter(|v| on_staff(staff, voice_staff_number(v)))
        .collect();
    match voices.as_slice() {
        [] if staff.is_some() => {
            let mut filler = Vec::new();
            if len > Frac::from_integer(0) {
                filler.push(AbcEv::Elem(VoiceElement::spacer(
                    len,
                    1,
                    staff.unwrap_or(1),
                )));
            }
            events.extend(weave(filler, marks));
        }
        [] => events.extend(marks.into_iter().map(|m| m.1)),
        [voice] => events.extend(weave(group_graces(&voice.elements), marks)),
        _ => {
            let layers: Vec<Vec<AbcEv>> = voices
                .iter()
                .enumerate()
                .map(|(k, v)| {
                    let m = if k == 0 {
                        std::mem::take(&mut marks)
                    } else {
                        Vec::new()
                    };
                    weave(group_graces(&v.elements), m)
                })
                .filter(|v| !v.is_empty())
                .collect();
            match layers.len() {
                0 => {}
                1 => events.extend(layers.into_iter().next().unwrap()),
                _ => events.push(AbcEv::Layers(layers)),
            }
        }
    }

    if let Some(ref barline) = measure.right_barline {
        if !(in_repeat && is_structural_repeat_barline(barline)) {
            events.push(AbcEv::Barline(barline.clone()));
        }
    }
}

/// Group consecutive grace notes/chords into `AbcEv::Grace` nodes.
fn group_graces(elems: &[VoiceElement]) -> Vec<AbcEv> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < elems.len() {
        if elems[i].is_grace() {
            let slash = match &elems[i] {
                VoiceElement::Note(n) => n.grace_slash,
                VoiceElement::Chord(c) => c.notes.iter().any(|n| n.grace_slash),
                VoiceElement::Rest(_) => false,
            };
            let mut group = Vec::new();
            while i < elems.len() && elems[i].is_grace() {
                group.push(elems[i].clone());
                i += 1;
            }
            out.push(AbcEv::Grace {
                elems: group,
                slash,
            });
        } else {
            out.push(AbcEv::Elem(elems[i].clone()));
            i += 1;
        }
    }
    out
}

/// Interleave `marks` (sorted by offset) into `items` at their bar offsets.
fn weave(items: Vec<AbcEv>, marks: Vec<(Frac, AbcEv)>) -> Vec<AbcEv> {
    if marks.is_empty() {
        return items;
    }
    let mut out = Vec::with_capacity(items.len() + marks.len());
    let mut marks = marks.into_iter().peekable();
    let mut at = Frac::from_integer(0);
    for item in items {
        while marks.peek().is_some_and(|(pos, _)| *pos <= at) {
            out.push(marks.next().unwrap().1);
        }
        if let Some(d) = sounding_duration(&item) {
            at += d;
        }
        out.push(item);
    }
    out.extend(marks.map(|(_, m)| m));
    out
}

// ---------------------------------------------------------------------------
// Token emission
// ---------------------------------------------------------------------------

fn emit_body(
    events: &[AbcEv],
    header_time: Option<&TimeSignature>,
    header_key: Option<KeySignature>,
    header_tempo: Option<&TempoDirection>,
    init_bar: Option<Frac>,
    mut pickup: Option<Frac>,
) -> Result<String> {
    let mut tokens: Vec<String> = Vec::new();
    let mut time_used = false;
    let mut tempo_used = false;
    let mut carried = String::new();
    let mut lyrics = Lyrics::new(events);
    let mut key_used = false;
    let mut acc = Accidentals::new(header_key.map_or(0, |k| k.fifths as i32));
    let mut bar_len = init_bar.or(Some(Frac::from_integer(1)));
    let mut this_bar: Option<Frac> = None;
    let mut filled = Frac::new(0, 1);
    let mut bars_on_line = 0usize;
    let mut bars = 0usize;
    let mut tuplet_left = 0usize;
    let mut queue: VecDeque<AbcEv> = events.iter().cloned().collect();
    let mut in_beam = false;
    let mut hairpin: Option<char> = None;
    let mut sounded = false;
    let mut layers: Vec<Vec<AbcEv>> = Vec::new();

    while let Some(mut ev) = queue.pop_front() {
        if bars > MAX_BARS {
            return Err(crate::adapters::AdapterError::Unsupported(format!(
                "the music has more than {MAX_BARS} bars: not written as ABC"
            )));
        }
        if sounding_duration(&ev).is_some() || matches!(ev, AbcEv::Layers(_)) {
            if let (Some(p), Some(len)) = (pickup.take(), bar_len) {
                if p > Frac::new(0, 1) && p < len && filled == Frac::new(0, 1) {
                    filled = len - p;
                }
            }
        }
        let room = this_bar.or(bar_len).map(|len| len - filled);
        if let AbcEv::Layers(branches) = ev {
            let longest = branches
                .iter()
                .map(|b| branch_length(b))
                .max()
                .unwrap_or_default();
            let fits = filled == Frac::new(0, 1)
                && room.is_some_and(|r| longest <= r)
                && layers.is_empty();
            let mut voices = branches.into_iter();
            let first = if fits {
                let mut first = voices.next().unwrap_or_default();
                layers.extend(voices.filter(|v| !v.is_empty()));
                let short = longest - branch_length(&first);
                if short > Frac::new(0, 1) {
                    first.push(AbcEv::Elem(VoiceElement::spacer(short, 1, 1)));
                }
                first
            } else {
                voices.max_by_key(|v| v.len()).unwrap_or_default()
            };
            for m in first.into_iter().rev() {
                queue.push_front(m);
            }
            continue;
        }
        if let (Some(r), Some(d)) = (room, sounding_duration(&ev)) {
            if d > r && r > Frac::new(0, 1) && tuplet_ratio(&ev).is_none() {
                let (head, tail) = split_ev(&ev, r);
                queue.push_front(tail);
                ev = head;
            }
        }
        match tuplet_ratio(&ev) {
            Some(ratio) => {
                if tuplet_left == 0 {
                    let run = std::iter::once(&ev)
                        .chain(queue.iter())
                        .take(ratio.0.max(1) as usize)
                        .take_while(|m| tuplet_ratio(m) == Some(ratio))
                        .count();
                    tokens.push(format!("({}:{}:{}", ratio.0, ratio.1, run));
                    tuplet_left = run;
                }
                tuplet_left -= 1;
            }
            None => tuplet_left = 0,
        }
        let before = tokens.len();
        let glued = in_beam && !matches!(ev, AbcEv::Barline(_));
        match &ev {
            AbcEv::Time(t) => {
                bar_len = Some(t.beats_fraction());
                filled = Frac::new(0, 1);
                if time_used || header_time != Some(t) {
                    tokens.push(format!("[M:{}]", meter_to_abc(t)));
                }
                time_used = true;
            }
            AbcEv::Key(k) => {
                acc.set_key(k.fifths as i32);
                if key_used || header_key != Some(*k) {
                    tokens.push(format!("[K:{}]", key_to_abc(k)));
                }
                key_used = true;
            }
            AbcEv::Transpose(t) => tokens.push(format!("[K:transpose={}]", t.semitones())),
            AbcEv::Clef(c) => {
                if sounded {
                    tokens.push(format!("[K:clef={}]", clef_to_abc(c)));
                }
            }
            AbcEv::Elem(e) => {
                if let Some(tok) = elem_token(e, &mut acc, false) {
                    sounded = true;
                    let (pre, post) = decorations(e, &mut hairpin);
                    tokens.push(format!("{}{pre}{tok}{post}", std::mem::take(&mut carried)));
                    lyrics.elem(e);
                }
            }
            AbcEv::Harmony(h) => tokens.push(format!("\"{}\"", chord_symbol(h))),
            AbcEv::Direction(d) => {
                if let Some(t) = d.text.as_ref().filter(|t| !t.text.contains('"')) {
                    let at = if t.placement == Placement::Below {
                        '_'
                    } else {
                        '^'
                    };
                    tokens.push(format!("\"{at}{}\"", sanitize_line(&t.text)));
                }
                if let Some(dm) = &d.dynamic {
                    carried.push_str(&format!("!{}!", dm.sign));
                }
                if let Some(w) = &d.wedge {
                    carried.push_str(wedge_sign(&w.wedge_type, &mut hairpin));
                }
            }
            AbcEv::Tempo(t) => {
                if tempo_used || header_tempo != Some(t) {
                    if let Some(q) = tempo_to_abc(t) {
                        tokens.push(format!("[Q:{q}]"));
                    }
                }
                tempo_used = true;
            }
            AbcEv::Grace { elems, slash } => {
                tokens.extend(grace_token(elems, *slash, &mut acc));
            }
            AbcEv::Partial(d) => {
                this_bar = Some(*d);
                pickup = None;
            }
            AbcEv::Barline(b) => {
                let tok = barline_to_abc(b);
                let ending = tok.starts_with('[');
                if !ending {
                    push_layers(&mut tokens, &mut layers, &mut acc);
                }
                let last = tokens
                    .iter()
                    .rposition(|t| t != "\n" && !t.starts_with("w: "));
                if ending {
                    tokens.push(tok);
                } else if filled == Frac::new(0, 1) && last.is_some_and(|i| tokens[i] == "|") {
                    tokens[last.unwrap()] = tok;
                } else {
                    tokens.push(tok);
                    bars_on_line += 1;
                    bars += 1;
                }
                acc.bar();
                filled = Frac::new(0, 1);
                if !ending {
                    this_bar = None;
                }
            }
            AbcEv::Layers(_) => unreachable!(),
        }
        if glued {
            for t in tokens[before..].iter_mut().filter(|t| *t != "\n") {
                t.insert(0, GLUE);
            }
        }
        match beam_marks(&ev) {
            (true, _) => in_beam = true,
            (_, true) => in_beam = false,
            _ if matches!(ev, AbcEv::Barline(_)) => in_beam = false,
            _ => {}
        }
        if let (Some(len), Some(d)) = (this_bar.or(bar_len), sounding_duration(&ev)) {
            if len > Frac::new(0, 1) {
                filled += d;
                if filled >= len {
                    push_layers(&mut tokens, &mut layers, &mut acc);
                    tokens.push("|".to_string());
                    acc.bar();
                    filled = Frac::new(0, 1);
                    this_bar = None;
                    bars_on_line += 1;
                    bars += 1;
                }
            }
        }
        // Defer line break if the very next event is a barline that may replace `|`.
        if bars_on_line >= BARS_PER_LINE
            && !matches!(queue.front(), Some(AbcEv::Barline(b)) if b.ending_type != Some(EndingType::Start))
        {
            bars_on_line = 0;
            tokens.push("\n".to_string());
            tokens.extend(lyrics.lines());
        }
    }
    push_layers(&mut tokens, &mut layers, &mut acc);
    let words = lyrics.lines();
    if !words.is_empty() {
        tokens.push("\n".to_string());
        tokens.extend(words);
    }
    Ok(tokens
        .join(" ")
        .replace(&format!(" {GLUE}"), "")
        .replace(GLUE, "")
        .replace(" \n ", "\n")
        .replace(" \n", "\n"))
}

fn push_layers(tokens: &mut Vec<String>, layers: &mut Vec<Vec<AbcEv>>, acc: &mut Accidentals) {
    for layer in layers.drain(..) {
        tokens.push("&".to_string());
        let mut hairpin = None;
        let mut left = 0usize;
        for (k, m) in layer.iter().enumerate() {
            match tuplet_ratio(m) {
                Some(r) => {
                    if left == 0 {
                        let run = layer[k..]
                            .iter()
                            .take(r.0.max(1) as usize)
                            .take_while(|x| tuplet_ratio(x) == Some(r))
                            .count();
                        tokens.push(format!("({}:{}:{}", r.0, r.1, run));
                        left = run;
                    }
                    left -= 1;
                }
                None => left = 0,
            }
            match m {
                AbcEv::Grace { elems, slash } => {
                    tokens.extend(grace_token(elems, *slash, acc));
                }
                AbcEv::Elem(e) => {
                    if let Some(tok) = elem_token(e, acc, false) {
                        let (pre, post) = decorations(e, &mut hairpin);
                        tokens.push(format!("{pre}{tok}{post}"));
                    }
                }
                _ => {}
            }
        }
    }
}

fn grace_token(elems: &[VoiceElement], slash: bool, acc: &mut Accidentals) -> Option<String> {
    let body: String = elems
        .iter()
        .filter_map(|e| elem_token(e, acc, true))
        .collect::<Vec<_>>()
        .join("");
    (!body.is_empty()).then(|| format!("{{{}{}}}", if slash { "/" } else { "" }, body))
}

fn split_ev(ev: &AbcEv, first: Frac) -> (AbcEv, AbcEv) {
    let rest_dur = |d: &Duration| Duration::new(d.actual_duration() - first);
    let split_note = |n: &Note| -> (Note, Note) {
        let mut head = n.clone();
        head.duration = Duration::new(first);
        head.ties.retain(|t| t.tie_type != StartStop::Start);
        head.ties.push(TieEvent {
            tie_type: StartStop::Start,
        });
        head.slurs.retain(|s| s.slur_type != StartStop::Stop);

        let mut tail = Note::new(n.pitch, rest_dur(&n.duration));
        tail.ties = n
            .ties
            .iter()
            .filter(|t| t.tie_type == StartStop::Start)
            .cloned()
            .collect();
        tail.slurs = n
            .slurs
            .iter()
            .filter(|s| s.slur_type == StartStop::Stop)
            .cloned()
            .collect();
        (head, tail)
    };
    match ev {
        AbcEv::Elem(VoiceElement::Note(n)) => {
            let (h, t) = split_note(n);
            (
                AbcEv::Elem(VoiceElement::Note(Box::new(h))),
                AbcEv::Elem(VoiceElement::Note(Box::new(t))),
            )
        }
        AbcEv::Elem(VoiceElement::Chord(c)) => {
            let (hs, ts): (Vec<Note>, Vec<Note>) = c.notes.iter().map(split_note).unzip();
            let mut hc = Chord::new(Duration::new(first), hs);
            hc.voice = c.voice;
            hc.staff = c.staff;
            let mut tc = Chord::new(rest_dur(&c.duration), ts);
            tc.voice = c.voice;
            tc.staff = c.staff;
            (
                AbcEv::Elem(VoiceElement::Chord(hc)),
                AbcEv::Elem(VoiceElement::Chord(tc)),
            )
        }
        AbcEv::Elem(VoiceElement::Rest(r)) => {
            let mut h = Rest::new(Duration::new(first));
            h.is_spacer = r.is_spacer;
            let mut t = Rest::new(rest_dur(&r.duration));
            t.is_spacer = r.is_spacer;
            (
                AbcEv::Elem(VoiceElement::Rest(h)),
                AbcEv::Elem(VoiceElement::Rest(t)),
            )
        }
        other => (other.clone(), AbcEv::Layers(Vec::new())),
    }
}

fn beam_marks(ev: &AbcEv) -> (bool, bool) {
    let AbcEv::Elem(e) = ev else {
        return (false, false);
    };
    let Some(lead) = e.notes().first() else {
        return (false, false);
    };
    (
        lead.beams.iter().any(|b| b.beam_type == BeamValue::Begin),
        lead.beams.iter().any(|b| b.beam_type == BeamValue::End),
    )
}

#[derive(Default)]
struct Lyrics {
    verses: Vec<Vec<String>>,
    notes: usize,
    held: Vec<bool>,
}

impl Lyrics {
    fn new(events: &[AbcEv]) -> Self {
        fn most(ev: &AbcEv) -> u8 {
            match ev {
                AbcEv::Elem(e) => e
                    .notes()
                    .iter()
                    .flat_map(|n| &n.lyrics)
                    .map(|l| l.number.max(1))
                    .max()
                    .unwrap_or(0),
                AbcEv::Layers(ls) => ls.iter().flatten().map(most).max().unwrap_or(0),
                _ => 0,
            }
        }
        let verses = events.iter().map(most).max().unwrap_or(0) as usize;
        Lyrics {
            verses: vec![Vec::new(); verses],
            notes: 0,
            held: vec![false; verses],
        }
    }

    fn elem(&mut self, e: &VoiceElement) {
        let notes = e.notes();
        if notes.is_empty() {
            return;
        }
        for n in notes {
            for l in &n.lyrics {
                let v = (l.number.max(1) - 1) as usize;
                if self.verses.len() <= v {
                    self.verses.resize(v + 1, vec!["*".to_string(); self.notes]);
                    self.held.resize(v + 1, false);
                }
                if self.verses[v].len() <= self.notes {
                    let hyphen = matches!(l.syllabic, SyllabicType::Begin | SyllabicType::Middle);
                    self.verses[v].push(format!(
                        "{}{}",
                        lyric_to_abc(&l.text),
                        if hyphen { "-" } else { "" }
                    ));
                    self.held[v] = l.extend;
                }
            }
        }
        self.notes += 1;
        for (v, words) in self.verses.iter_mut().enumerate() {
            while words.len() < self.notes {
                words.push(if self.held[v] { "_" } else { "*" }.to_string());
            }
        }
    }

    fn lines(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        if self.notes > 0 {
            for words in &mut self.verses {
                out.push(format!("w: {}", words.join(" ")));
                out.push("\n".to_string());
            }
        }
        for words in &mut self.verses {
            words.clear();
        }
        self.notes = 0;
        out
    }
}

fn lyric_to_abc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            ' ' => out.push('~'),
            '-' | '_' | '*' | '~' | '|' | '%' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '\r' | '\n' => out.push('~'),
            c => out.push(c),
        }
    }
    out
}

fn decorations(e: &VoiceElement, hairpin: &mut Option<char>) -> (String, String) {
    let notes = e.notes();
    if notes.is_empty() {
        return (String::new(), String::new());
    }
    let (mut pre, mut slurs, mut post) = (String::new(), String::new(), String::new());
    let mut seen: Vec<String> = Vec::new();
    let mut push_once = |sign: String| {
        if !sign.is_empty() && !seen.contains(&sign) {
            pre.push_str(&sign);
            seen.push(sign);
        }
    };
    for n in notes {
        for d in &n.dynamics {
            push_once(format!("!{}!", d.sign));
        }
        for w in &n.wedges {
            push_once(wedge_sign(&w.wedge_type, hairpin).to_string());
        }
        for a in &n.articulations {
            let s = match a.name {
                ArticulationType::Staccato => ".",
                ArticulationType::Accent => "!>!",
                ArticulationType::StrongAccent => "!marcato!",
                ArticulationType::Tenuto => "!tenuto!",
                ArticulationType::Staccatissimo => "!wedge!",
                ArticulationType::BreathMark => "!breath!",
                _ => "",
            };
            push_once(s.to_string());
        }
        for o in &n.ornaments {
            let s = match o.name {
                OrnamentType::TrillMark => "!trill!",
                OrnamentType::Mordent => "!mordent!",
                OrnamentType::InvertedMordent => "!uppermordent!",
                OrnamentType::Turn => "!turn!",
                OrnamentType::InvertedTurn => "!invertedturn!",
                _ => "",
            };
            push_once(s.to_string());
        }
        for t in &n.technicals {
            match t.name {
                TechnicalType::Fingering
                    if matches!(t.value.as_str(), "0" | "1" | "2" | "3" | "4" | "5") =>
                {
                    push_once(format!("!{}!", t.value));
                }
                TechnicalType::UpBow => push_once("!upbow!".to_string()),
                TechnicalType::DownBow => push_once("!downbow!".to_string()),
                _ => {}
            }
        }
        if let Some(ref f) = n.fermata {
            push_once(
                if f.inverted {
                    "!invertedfermata!"
                } else {
                    "!fermata!"
                }
                .to_string(),
            );
        }
        for s in &n.slurs {
            match s.slur_type {
                StartStop::Start => slurs.push('('),
                StartStop::Stop => post.push(')'),
                StartStop::Continue => {}
            }
        }
    }
    pre.push_str(&slurs);
    (pre, post)
}

fn opening_clef(events: &[AbcEv]) -> Option<Clef> {
    for e in events {
        match e {
            AbcEv::Clef(c) => return Some(*c),
            m if sounding_duration(m).is_some() || matches!(m, AbcEv::Layers(_)) => return None,
            _ => {}
        }
    }
    None
}

// ponytail: `treble-8` with every pitch written an octave up would draw the 8.
fn clef_to_abc(c: &Clef) -> String {
    let (name, line) = match c.sign {
        ClefSign::G => ("treble", 2),
        ClefSign::F => ("bass", 4),
        ClefSign::C if c.line == 4 => ("tenor", 4),
        ClefSign::C => ("alto", 3),
        ClefSign::Percussion | ClefSign::Tab => ("perc", c.line),
    };
    let line = if c.line == line {
        String::new()
    } else {
        c.line.to_string()
    };
    format!("{name}{line}")
}

fn wedge_sign(kind: &WedgeType, open: &mut Option<char>) -> &'static str {
    match kind {
        WedgeType::Crescendo => {
            *open = Some('<');
            "!<(!"
        }
        WedgeType::Diminuendo => {
            *open = Some('>');
            "!>(!"
        }
        WedgeType::Continue => "",
        WedgeType::Stop => match open.take() {
            Some('>') => "!>)!",
            _ => "!<)!",
        },
    }
}

fn chord_symbol(h: &Harmony) -> String {
    let alter = |a: f64| match a.round() as i32 {
        n if n > 0 => "#".repeat(n as usize),
        n => "b".repeat(n.unsigned_abs() as usize),
    };
    if h.kind == ChordKind::NoChord {
        return "N.C.".to_string();
    }
    let mut s = format!(
        "{}{}{}",
        h.root.step.name(),
        alter(h.root.alter),
        lead_sheet_suffix(h.kind, &h.degrees)
    );
    if let Some(b) = &h.bass {
        s.push_str(&format!("/{}{}", b.step.name(), alter(b.alter)));
    }
    s
}

fn tempo_to_abc(t: &TempoDirection) -> Option<String> {
    let unit = t.beat_unit.map(|u| u.length());
    let beat = unit.map(|u| u * crate::ir::duration::dot_multiplier(t.dots));
    let mut parts = Vec::new();
    if let Some(text) = t.text.as_ref().filter(|s| !s.contains('"')) {
        parts.push(format!("\"{}\"", sanitize_line(text)));
    }
    if let (Some(b), Some(bpm)) = (beat, t.per_minute) {
        if bpm.is_finite() && bpm > 0.0 {
            parts.push(format!(
                "{}/{}={}",
                b.numer(),
                b.denom(),
                bpm.round() as i64
            ));
        }
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

fn sounding_duration(m: &AbcEv) -> Option<Frac> {
    match m {
        AbcEv::Elem(e) => Some(e.metric_duration()),
        _ => None,
    }
}

fn branch_length(events: &[AbcEv]) -> Frac {
    events.iter().filter_map(sounding_duration).sum()
}

fn has_audible(events: &[AbcEv]) -> bool {
    events.iter().any(|m| match m {
        AbcEv::Elem(VoiceElement::Note(_) | VoiceElement::Chord(_)) => true,
        AbcEv::Elem(VoiceElement::Rest(r)) => !r.is_spacer,
        AbcEv::Layers(ls) => ls.iter().any(|b| has_audible(b)),
        _ => false,
    })
}

fn has_tie_start(ties: &[TieEvent]) -> bool {
    ties.iter().any(|t| t.tie_type == StartStop::Start)
}

struct Accidentals {
    fifths: i32,
    key: [i32; 7],
    by_octave: HashMap<(usize, i32), i32>,
    by_letter: HashMap<usize, i32>,
    noted: bool,
    unsure: bool,
}

const UNSURE: i32 = i32::MIN;

impl Accidentals {
    fn new(fifths: i32) -> Self {
        let mut a = Accidentals {
            fifths: 0,
            key: [0; 7],
            by_octave: HashMap::new(),
            by_letter: HashMap::new(),
            noted: false,
            unsure: false,
        };
        a.set_key(fifths);
        a
    }

    fn set_key(&mut self, fifths: i32) {
        let fifths = if fifths.abs() > 7 { 0 } else { fifths };
        self.fifths = fifths;
        self.unsure |= self.noted;
        self.key = KeySignature::letter_alters(fifths);
    }

    fn bar(&mut self) {
        self.by_octave.clear();
        self.by_letter.clear();
        self.noted = false;
        self.unsure = false;
    }

    fn mark(&mut self, pitch: &Pitch, grace: bool) -> Option<i32> {
        let letter = pitch.step.index() as usize;
        let alter = *pitch.alter.numer() / *pitch.alter.denom();
        let key = self.key[letter];
        let by_octave = *self.by_octave.get(&(letter, pitch.octave)).unwrap_or(&key);
        let by_letter = *self.by_letter.get(&letter).unwrap_or(&key);
        self.noted = true;
        if !self.unsure && by_octave == alter && by_letter == alter {
            return None;
        }
        let told = if grace { UNSURE } else { alter };
        self.by_octave.insert((letter, pitch.octave), told);
        self.by_letter.insert(letter, told);
        Some(alter)
    }
}

fn pitch_to_abc(pitch: &Pitch, acc: Option<i32>) -> String {
    let mut s = match acc {
        Some(0) => "=".to_string(),
        Some(a) if a > 0 => "^".repeat(a.min(2) as usize),
        Some(a) => "_".repeat((-a).min(2) as usize),
        None => String::new(),
    };
    let letter = pitch.step.name().chars().next().unwrap_or('C');
    let oct = pitch.octave.clamp(-2, 12);
    if oct >= 5 {
        s.push(letter.to_ascii_lowercase());
        s.push_str(&"'".repeat((oct - 5) as usize));
    } else {
        s.push(letter.to_ascii_uppercase());
        s.push_str(&",".repeat((4 - oct) as usize));
    }
    s
}

fn elem_token(e: &VoiceElement, acc: &mut Accidentals, grace: bool) -> Option<String> {
    let mut note = |p: &Pitch| {
        let p = if (*p.alter.numer() / *p.alter.denom()).abs() > 2 {
            respell(*p, acc.fifths)
        } else {
            *p
        };
        pitch_to_abc(&p, acc.mark(&p, grace))
    };
    match e {
        VoiceElement::Note(n) => {
            let mut tok = format!(
                "{}{}",
                note(&n.pitch),
                duration_suffix(written_duration(&n.duration))
            );
            if has_tie_start(&n.ties) {
                tok.push('-');
            }
            Some(tok)
        }
        VoiceElement::Chord(c) => {
            let all = !c.notes.is_empty() && c.notes.iter().all(|n| has_tie_start(&n.ties));
            let inner: String = c
                .notes
                .iter()
                .map(|n| {
                    let t = if !all && has_tie_start(&n.ties) {
                        "-"
                    } else {
                        ""
                    };
                    format!("{}{t}", note(&n.pitch))
                })
                .collect();
            let tie = if all { "-" } else { "" };
            Some(format!(
                "[{inner}]{}{tie}",
                duration_suffix(written_duration(&c.duration))
            ))
        }
        VoiceElement::Rest(r) => {
            let sym = if r.is_spacer { "x" } else { "z" };
            Some(format!(
                "{sym}{}",
                duration_suffix(written_duration(&r.duration))
            ))
        }
    }
}

fn tuplet_ratio(m: &AbcEv) -> Option<(u8, u8)> {
    let AbcEv::Elem(e) = m else { return None };
    let d = match e {
        VoiceElement::Note(n) => &n.duration,
        VoiceElement::Chord(c) => &c.duration,
        VoiceElement::Rest(r) => &r.duration,
    };
    tuplet_ratio_of(d)
}

fn written_duration(d: &Duration) -> Frac {
    match tuplet_ratio_of(d) {
        Some((a, n)) => d.actual_duration() * Frac::new(a as i64, n as i64),
        None => d.actual_duration(),
    }
}

fn tuplet_ratio_of(d: &Duration) -> Option<(u8, u8)> {
    (d.tuplet_actual != d.tuplet_normal && d.tuplet_actual > 0 && d.tuplet_normal > 0)
        .then_some((d.tuplet_actual, d.tuplet_normal))
}

fn duration_suffix(dur: Frac) -> String {
    let mult = dur / UNIT_LENGTH;
    let num = *mult.numer();
    let den = *mult.denom();
    if num == 1 && den == 1 {
        String::new()
    } else if den == 1 {
        num.to_string()
    } else if num == 1 {
        format!("/{den}")
    } else {
        format!("{num}/{den}")
    }
}

fn meter_to_abc(ts: &TimeSignature) -> String {
    match ts.symbol {
        Some(TimeSymbol::Common) => "C".to_string(),
        Some(TimeSymbol::Cut) => "C|".to_string(),
        _ => format!("{}/{}", ts.beats, ts.beat_type),
    }
}

fn barline_to_abc(b: &Barline) -> String {
    if b.ending_type == Some(EndingType::Start) {
        return format!("[{}", b.ending_number.unwrap_or(1));
    }
    match (b.style, b.repeat_direction) {
        (BarlineType::RepeatBoth, _) => "::".to_string(),
        (BarlineType::RepeatBackward, _) | (_, Some(RepeatDirection::Backward)) => ":|".to_string(),
        (BarlineType::RepeatForward, _) | (_, Some(RepeatDirection::Forward)) => "|:".to_string(),
        (BarlineType::Double, _) => "||".to_string(),
        (BarlineType::Final, _) => "|]".to_string(),
        _ => "|".to_string(),
    }
}

fn key_to_abc(key: &KeySignature) -> String {
    if key.fifths.abs() > 7 {
        return "C".to_string();
    }
    let suffix = match key.mode {
        KeyMode::Major | KeyMode::Ionian => "",
        KeyMode::Minor | KeyMode::Aeolian => "m",
        KeyMode::Dorian => "dor",
        KeyMode::Phrygian => "phr",
        KeyMode::Lydian => "lyd",
        KeyMode::Mixolydian => "mix",
        KeyMode::Locrian => "loc",
    };
    let (step, alter) = key.tonic();
    let sign = if alter < 0 { "b" } else { "#" };
    format!(
        "{}{}{suffix}",
        step.name(),
        sign.repeat(alter.unsigned_abs() as usize)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::measure::MeasureAttributes;
    use crate::ir::pitch::{Alter, PitchStep};
    use crate::ir::score::ScoreChild;
    use crate::ir::voice::Voice;

    fn emit(score: &Score) -> String {
        IrToAbcAdapter::new().convert(score).unwrap()
    }

    fn note_el(step: PitchStep, octave: i32, dur: Frac) -> VoiceElement {
        VoiceElement::Note(Box::new(Note::new(
            Pitch::new(step, octave),
            Duration::new(dur),
        )))
    }

    fn altered(step: PitchStep, alter: i32, octave: i32) -> VoiceElement {
        VoiceElement::Note(Box::new(Note::new(
            Pitch::with_alter(step, Alter::from_integer(alter), octave),
            Duration::new(Frac::new(1, 8)),
        )))
    }

    fn one_bar(attrs: Option<MeasureAttributes>, elems: Vec<VoiceElement>) -> Score {
        let mut m = Measure::new(1);
        m.attributes = attrs;
        let mut v = Voice::new(1);
        v.elements = elems;
        m.voices.push(v);
        let mut p = Part::new("P1");
        p.measures.push(m);
        let mut s = Score::new();
        s.children.push(ScoreChild::Part(p));
        s
    }

    #[test]
    fn test_header_and_simple_notes() {
        let attrs = MeasureAttributes {
            time: Some(TimeSignature {
                beats: "4".to_string(),
                beat_type: 4,
                symbol: None,
            }),
            key: Some(KeySignature {
                fifths: 1,
                mode: KeyMode::Major,
            }),
            ..Default::default()
        };
        let mut s = one_bar(
            Some(attrs),
            vec![
                note_el(PitchStep::G, 4, Frac::new(1, 8)),
                note_el(PitchStep::A, 4, Frac::new(1, 4)),
            ],
        );
        s.metadata.title = Some("Tune\nOp. 1".to_string());
        let abc = emit(&s);
        assert!(abc.contains("X:1"));
        assert!(abc.contains("T:Tune Op. 1"));
        assert!(abc.contains("M:4/4"));
        assert!(abc.contains("L:1/8"));
        assert!(abc.contains("K:G"));
        assert!(abc.contains("G A2"), "body was: {abc}");
    }

    #[test]
    fn test_pitch_octaves_and_accidentals() {
        let s = one_bar(
            None,
            vec![
                note_el(PitchStep::C, 4, Frac::new(1, 8)),
                note_el(PitchStep::C, 5, Frac::new(1, 8)),
                note_el(PitchStep::C, 3, Frac::new(1, 8)),
                note_el(PitchStep::C, 6, Frac::new(1, 8)),
                altered(PitchStep::F, 1, 4),
            ],
        );
        let abc = emit(&s);
        assert!(
            abc.contains("C c C, c' ^F") || abc.contains("CcC,c'^F") || abc.contains("CcC,c' ^F"),
            "body was: {abc}"
        );
    }

    #[test]
    fn test_key_emission() {
        for (fifths, mode, expected) in [
            (0, KeyMode::Major, "K:C"),
            (1, KeyMode::Major, "K:G"),
            (-2, KeyMode::Major, "K:Bb"),
            (0, KeyMode::Minor, "K:Am"),
            (0, KeyMode::Dorian, "K:Ddor"),
        ] {
            let attrs = MeasureAttributes {
                key: Some(KeySignature { fifths, mode }),
                ..Default::default()
            };
            let s = one_bar(Some(attrs), vec![note_el(PitchStep::C, 4, Frac::new(1, 8))]);
            assert!(emit(&s).contains(expected), "expected {expected}");
        }
    }

    fn in_key(fifths: i8, mode: KeyMode, elems: Vec<VoiceElement>) -> String {
        let attrs = MeasureAttributes {
            key: Some(KeySignature { fifths, mode }),
            ..Default::default()
        };
        let abc = emit(&one_bar(Some(attrs), elems));
        abc.lines()
            .skip_while(|l| !l.starts_with("K:"))
            .skip(1)
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn test_accidentals_follow_the_key_and_keep_the_spelling() {
        assert_eq!(
            in_key(2, KeyMode::Major, vec![altered(PitchStep::F, 1, 4)]).trim(),
            "F"
        );
        assert_eq!(
            in_key(2, KeyMode::Major, vec![altered(PitchStep::F, 0, 4)]).trim(),
            "=F"
        );
        assert_eq!(
            in_key(-5, KeyMode::Major, vec![altered(PitchStep::F, 1, 4)]).trim(),
            "^F"
        );
        assert_eq!(
            in_key(-1, KeyMode::Major, vec![altered(PitchStep::B, 0, 4)]).trim(),
            "=B"
        );
    }

    #[test]
    fn test_every_key_has_a_name() {
        for (fifths, mode, name) in [
            (5, KeyMode::Minor, "G#m"),
            (6, KeyMode::Minor, "D#m"),
            (7, KeyMode::Minor, "A#m"),
            (-7, KeyMode::Lydian, "Fblyd"),
            (7, KeyMode::Locrian, "B#loc"),
            (-6, KeyMode::Minor, "Ebm"),
        ] {
            assert_eq!(key_to_abc(&KeySignature { fifths, mode }), name);
        }
    }

    #[test]
    fn test_chord_ties_stored_on_notes() {
        let chord = |ties: [bool; 2]| {
            let mut n1 = Note::new(Pitch::new(PitchStep::C, 4), Duration::quarter());
            if ties[0] {
                n1.ties.push(TieEvent {
                    tie_type: StartStop::Start,
                });
            }
            let mut n2 = Note::new(Pitch::new(PitchStep::E, 4), Duration::quarter());
            if ties[1] {
                n2.ties.push(TieEvent {
                    tie_type: StartStop::Start,
                });
            }
            VoiceElement::Chord(Chord::new(Duration::quarter(), vec![n1, n2]))
        };
        let all = emit(&one_bar(None, vec![chord([true, true])]));
        assert!(all.contains("[CE]2-"), "abc:\n{all}");
        let some = emit(&one_bar(None, vec![chord([true, false])]));
        assert!(some.contains("[C-E]2"), "abc:\n{some}");
    }

    #[test]
    fn test_multivoice_emits_v_blocks() {
        let make_part = |id: &str, name: &str, oct: i32| {
            let mut p = Part::new(id);
            p.name = name.to_string();
            let mut m = Measure::new(1);
            let attrs = MeasureAttributes {
                key: Some(KeySignature::default()),
                ..Default::default()
            };
            m.attributes = Some(attrs);
            let mut v = Voice::new(1);
            v.elements = vec![
                note_el(PitchStep::C, oct, Frac::new(1, 4)),
                note_el(PitchStep::D, oct, Frac::new(1, 4)),
            ];
            m.voices.push(v);
            p.measures.push(m);
            p
        };
        let mut s = Score::new();
        s.children
            .push(ScoreChild::Part(make_part("P1", "Soprano", 5)));
        s.children
            .push(ScoreChild::Part(make_part("P2", "Bass", 3)));
        let abc = emit(&s);
        assert!(abc.contains("V:1 name=\"Soprano\""), "abc:\n{abc}");
        assert!(abc.contains("V:2 name=\"Bass\""), "abc:\n{abc}");
        assert_eq!(abc.matches("K:").count(), 1, "abc:\n{abc}");
        assert!(abc.contains("c2 d2"), "abc:\n{abc}");
        assert!(abc.contains("C,2 D,2"), "abc:\n{abc}");
    }
}
