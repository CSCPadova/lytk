//! ABC notation → IR adapter (EET1).
//!
//! Parses ABC 2.1 tunes directly into an IR [`Score`] via
//! [`Timeline`](crate::ir::timeline::Timeline): `X/T/C/M/L/K/Q/V` fields,
//! notes (accidentals, octave marks, fractional durations), rests, bar lines
//! and repeats, chords `[...]`, ties `-`, tuplets, grace notes, `&` voice
//! overlays, `w:` lyrics, decorations, chord symbols, and inline fields.

use std::collections::HashMap;
use std::path::Path;

use crate::ir::articulation::{
    Articulation, ArticulationType, BeamEvent, BeamValue, DynamicMark, Fermata, FermataShape,
    LyricSyllable, Ornament, OrnamentType, Placement, SlurEvent, StartStop, SyllabicType,
    Technical, TechnicalType, TieEvent, Wedge, WedgeType,
};
use crate::ir::direction::{
    Barline, BarlineLocation, BarlineType, Direction, EndingType, RepeatDirection, TempoDirection,
    TextDirection,
};
use crate::ir::duration::{Duration, Frac, NoteType};
use crate::ir::harmony::{parse_chord_suffix, ChordKind, ChordPitch, Harmony};
use crate::ir::measure::{
    Clef, ClefSign, KeyMode, KeySignature, TimeSignature, TimeSymbol, Transpose,
};
use crate::ir::note::{Chord, Note, Rest, VoiceElement};
use crate::ir::pitch::{Alter, Pitch, PitchStep};
use crate::ir::score::{Score, ScoreMetadata};
use crate::ir::timeline::{assemble_staves, Event, Timeline};

use super::{AdapterError, Result, ToIrAdapter};

/// Adapter that reads ABC notation.
#[derive(Default)]
pub struct AbcToIrAdapter;

impl AbcToIrAdapter {
    pub fn new() -> Self {
        Self
    }

    /// Every tune of an ABC file, one score each (the other readers take the
    /// first). The file header — whatever precedes the first `X:` — applies
    /// to every tune; a text without `X:` is one tune.
    pub fn convert_str_tunes(&self, text: &str) -> Result<Vec<Score>> {
        let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
        let starts: Vec<usize> = text
            .match_indices("X:")
            .map(|(i, _)| i)
            .filter(|&i| i == 0 || text.as_bytes()[i - 1] == b'\n')
            .collect();
        let Some(&first) = starts.first() else {
            return Ok(vec![self.convert_str(text)?]);
        };
        let header = &text[..first];
        let ends = starts.iter().skip(1).copied().chain([text.len()]);
        let (tunes, errors): (Vec<_>, Vec<_>) = starts
            .iter()
            .zip(ends)
            .map(|(&a, b)| self.convert_str(&format!("{header}{}", &text[a..b])))
            .partition(|r| r.is_ok());
        match (tunes.is_empty(), errors.into_iter().next()) {
            (true, Some(Err(e))) => Err(e),
            _ => Ok(tunes.into_iter().flatten().collect()),
        }
    }

    pub fn convert_file_tunes(&self, path: &Path) -> Result<Vec<Score>> {
        self.convert_str_tunes(&super::decode_text_bytes(std::fs::read(path)?))
    }
}

impl ToIrAdapter for AbcToIrAdapter {
    fn convert_file(&self, path: &Path) -> Result<Score> {
        // Older ABC collections are Latin-1.
        let text = super::decode_text_bytes(std::fs::read(path)?);
        self.convert_str(&text)
    }

    fn convert_str(&self, text: &str) -> Result<Score> {
        let score = parse_tune(text)?;
        super::check_score_length(&score)?;
        Ok(score)
    }
}

// ---------------------------------------------------------------------------
// Internal stream items (lowered directly to Timeline → Score)
// ---------------------------------------------------------------------------

#[derive(Clone)]
enum AbcMark {
    Dynamic(DynamicMark),
    Wedge(Wedge),
    Articulation(Articulation),
    Ornament(Ornament),
    Technical(Technical),
    Fermata(Fermata),
    SlurStart(u8),
    SlurStop(u8),
}

fn apply_mark(note: &mut Note, mark: AbcMark) {
    match mark {
        AbcMark::Dynamic(d) => note.dynamics.push(d),
        AbcMark::Wedge(w) => note.wedges.push(w),
        AbcMark::Articulation(a) => note.articulations.push(a),
        AbcMark::Ornament(o) => note.ornaments.push(o),
        AbcMark::Technical(t) => note.technicals.push(t),
        AbcMark::Fermata(f) => note.fermata = Some(f),
        AbcMark::SlurStart(number) => note.slurs.push(SlurEvent {
            slur_type: StartStop::Start,
            number,
            placement: Placement::Unspecified,
        }),
        AbcMark::SlurStop(number) => note.slurs.push(SlurEvent {
            slur_type: StartStop::Stop,
            number,
            placement: Placement::Unspecified,
        }),
    }
}

#[derive(Clone)]
enum AbcItem {
    Elem(VoiceElement),
    Grace(Vec<AbcItem>, bool),
    Tuplet(Vec<AbcItem>),
    Overlay(Vec<Vec<AbcItem>>),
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

impl AbcItem {
    fn written_length(&self) -> Frac {
        let zero = Frac::from_integer(0);
        match self {
            AbcItem::Elem(e) => e.metric_duration(),
            AbcItem::Tuplet(items) => items.iter().map(AbcItem::written_length).sum(),
            AbcItem::Overlay(layers) => layers
                .iter()
                .map(|l| l.iter().map(AbcItem::written_length).sum())
                .max()
                .unwrap_or(zero),
            _ => zero,
        }
    }
}

// ---------------------------------------------------------------------------
// Tune parsing
// ---------------------------------------------------------------------------

struct TuneState {
    unit_length: Frac,
    meter: Option<(Frac, bool)>,
    propagate: Propagate,
    default_pitch: PitchState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Propagate {
    Not,
    Octave,
    Pitch,
}

#[derive(Clone, Debug, Default)]
struct PitchState {
    key: [i32; 7],
    octave_shift: i32,
    bar: HashMap<(usize, i32), i32>,
    tied: Vec<(usize, i32, i32)>,
}

impl PitchState {
    fn alteration(
        &mut self,
        letter: usize,
        octave: i32,
        written: Option<i32>,
        propagate: Propagate,
        grace: bool,
    ) -> i32 {
        let slot = (
            letter,
            if propagate == Propagate::Pitch {
                0
            } else {
                octave
            },
        );
        match written {
            Some(a) => {
                if !grace && propagate != Propagate::Not {
                    self.bar.insert(slot, a);
                }
                a
            }
            None => {
                if let Some(t) = self.tied.iter().find(|t| t.0 == letter && t.1 == octave) {
                    return t.2;
                }
                self.bar.get(&slot).copied().unwrap_or(self.key[letter])
            }
        }
    }

    fn tie(&mut self, pitches: &[Pitch]) {
        self.tied = pitches
            .iter()
            .map(|p| {
                let letter = "CDEFGAB".find(p.step.name()).unwrap_or(0);
                (
                    letter,
                    p.octave - self.octave_shift,
                    *p.alter.numer() / *p.alter.denom(),
                )
            })
            .collect();
    }
}

struct VoiceStream {
    id: String,
    name: Option<String>,
    events: Vec<AbcItem>,
    pitch: PitchState,
    open_ending: Option<u8>,
    unit: Frac,
    meter: Option<(Frac, bool)>,
    overlay: Vec<Vec<AbcItem>>,
    pending: Vec<AbcMark>,
    slurs: u8,
    lyric_from: usize,
    verse: Option<(usize, u8)>,
    open_words: Vec<u8>,
    beam_from: Option<usize>,
}

fn ensure_voice(
    voices: &mut Vec<VoiceStream>,
    id: &str,
    name: Option<String>,
    state: &TuneState,
) -> usize {
    if let Some(i) = voices.iter().position(|v| v.id == id) {
        if name.is_some() && voices[i].name.is_none() {
            voices[i].name = name;
        }
        return i;
    }
    voices.push(VoiceStream {
        id: id.to_string(),
        name,
        events: Vec::new(),
        pitch: state.default_pitch.clone(),
        open_ending: None,
        unit: state.unit_length,
        meter: state.meter,
        overlay: Vec::new(),
        pending: Vec::new(),
        slurs: 0,
        lyric_from: 0,
        verse: None,
        open_words: Vec::new(),
        beam_from: None,
    });
    voices.len() - 1
}

struct VoiceField {
    id: String,
    name: Option<String>,
    clef: Option<Clef>,
    octave: Option<i32>,
    transpose: Option<i32>,
}

fn parse_voice_field(value: &str) -> VoiceField {
    let v = value.trim();
    let mut toks = v.split_whitespace();
    let id = toks.next().unwrap_or("1").to_string();
    let name = extract_param(v, "name").or_else(|| extract_param(v, "nm"));
    let mut clef = None;
    let mut octave = None;
    let mut transpose = None;
    for t in toks {
        if let Some(c) = t.strip_prefix("clef=").and_then(parse_clef) {
            clef = Some(c);
        } else if let Some(n) = t.strip_prefix("transpose=") {
            transpose = parse_transpose(n);
        } else if let Some(o) = t.strip_prefix("octave=") {
            octave = parse_octave(o);
        } else if !t.contains('=') {
            if let Some(c) = parse_clef(t) {
                clef = Some(c);
            }
        }
    }
    if octave.is_none() {
        octave = clef.map(|c| c.octave_change as i32).filter(|o| *o != 0);
    }
    VoiceField {
        id,
        name,
        clef,
        octave,
        transpose,
    }
}

fn parse_transpose(v: &str) -> Option<i32> {
    v.parse::<i32>().ok().map(|n| n.clamp(-48, 48))
}

fn voice_settings(clef: Option<Clef>, transpose: Option<i32>) -> Vec<AbcItem> {
    let mut out: Vec<AbcItem> = clef.into_iter().map(AbcItem::Clef).collect();
    out.extend(transpose.map(|n| AbcItem::Transpose(Transpose::from_semitones(n))));
    out
}

fn extract_param(s: &str, key: &str) -> Option<String> {
    let pat = format!("{key}=");
    let start = s
        .match_indices(&pat)
        .map(|(i, _)| i)
        .find(|&i| i == 0 || s[..i].ends_with(char::is_whitespace))?
        + pat.len();
    let rest = &s[start..];
    if let Some(stripped) = rest.strip_prefix('"') {
        let end = stripped.find('"')?;
        Some(stripped[..end].to_string())
    } else {
        Some(rest.split_whitespace().next().unwrap_or("").to_string())
    }
}

fn split_inline_voices(line: &str) -> Vec<(Option<&str>, &str)> {
    let mut marks = Vec::new();
    let mut quoted = false;
    for (k, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '%' if !quoted => break,
            '[' if !quoted && line[k..].starts_with("[V:") => {
                if let Some(end) = line[k..].find(']') {
                    marks.push((k, k + end));
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    let (mut switch, mut from) = (None, 0);
    for (k, end) in marks {
        if k < from {
            continue;
        }
        out.push((switch, &line[from..k]));
        switch = Some(&line[k + 3..end]);
        from = end + 1;
    }
    out.push((switch, &line[from..]));
    out
}

fn switch_voice(voices: &mut Vec<VoiceStream>, value: &str, state: &TuneState) -> usize {
    let vf = parse_voice_field(value);
    let i = ensure_voice(voices, &vf.id, vf.name, state);
    if let Some(o) = vf.octave {
        voices[i].pitch.octave_shift = o;
    }
    voices[i]
        .events
        .extend(voice_settings(vf.clef, vf.transpose));
    i
}

fn parse_tune(text: &str) -> Result<Score> {
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let mut metadata = ScoreMetadata::default();
    let mut state = TuneState {
        unit_length: Frac::new(1, 8),
        meter: None,
        propagate: Propagate::Octave,
        default_pitch: PitchState::default(),
    };
    let mut header_events: Vec<AbcItem> = Vec::new();
    let mut voices: Vec<VoiceStream> = Vec::new();
    let mut header_voice_settings: Vec<VoiceField> = Vec::new();
    let mut current: usize = 0;
    let mut in_body = false;
    let mut seen_x = false;
    let mut explicit_unit_length = false;
    // Defer parsing header `Q:` until `K:` finalises `state.unit_length`.
    let mut header_tempo_raw: Option<String> = None;
    let mut after_w = false;
    let mut continued = false;

    for raw in text.lines() {
        let line = raw.trim_end();
        if let Some(directive) = line.strip_prefix("%%") {
            apply_directive(directive, &mut state);
            continue;
        }
        if line.trim().is_empty() {
            if in_body {
                break;
            }
            continue;
        }
        if line.starts_with('%') {
            continue;
        }

        if !in_body && is_header_line(line) {
            let (key, value) = split_field(line);
            match key {
                'T' => {
                    if metadata.title.is_none() {
                        metadata.title = Some(value.to_string());
                    }
                }
                'C' => metadata.composer = Some(value.to_string()),
                'M' => {
                    let m = parse_meter(value);
                    state.meter = m.as_ref().map(meter_length);
                    header_events.extend(m.map(AbcItem::Time));
                }
                'L' => {
                    if let Some(f) = parse_fraction(value).filter(|f| *f > Frac::from_integer(0)) {
                        state.unit_length = f;
                        explicit_unit_length = true;
                    }
                }
                'V' => {
                    let vf = parse_voice_field(value);
                    ensure_voice(&mut voices, &vf.id, vf.name.clone(), &state);
                    header_voice_settings.push(vf);
                }
                'K' => {
                    let k = parse_key_field(value);
                    if let Some(sig) = k.signature {
                        header_events.push(AbcItem::Key(sig));
                    }
                    header_events.extend(voice_settings(k.clef, k.transpose));
                    apply_key(&mut state.default_pitch, &k);
                    if !explicit_unit_length {
                        state.unit_length = default_unit_length(state.meter.map(|m| m.0));
                    }
                    for v in voices.iter_mut() {
                        v.pitch = state.default_pitch.clone();
                        v.unit = state.unit_length;
                        v.meter = state.meter;
                        if let Some(vf) = header_voice_settings.iter().find(|vf| vf.id == v.id) {
                            if let Some(o) = vf.octave {
                                v.pitch.octave_shift = o;
                            }
                            v.events.extend(voice_settings(vf.clef, vf.transpose));
                        }
                    }
                    in_body = true;
                    seen_x = true;
                }
                'X' => {
                    seen_x = true;
                    metadata.extra.insert("X".to_string(), value.to_string());
                }
                'I' => apply_directive(value, &mut state),
                'Q' => header_tempo_raw = Some(value.to_string()),
                other => {
                    metadata.extra.insert(other.to_string(), value.to_string());
                }
            }
            continue;
        }

        if in_body {
            if is_field_line(line) {
                let (key, value) = split_field(line);
                match key {
                    'X' if seen_x => break,
                    'V' => current = switch_voice(&mut voices, value, &state),
                    'I' => apply_directive(value, &mut state),
                    'K' | 'M' | 'L' | 'Q' => {
                        if voices.is_empty() {
                            current = ensure_voice(&mut voices, "1", None, &state);
                        }
                        apply_inline_field(key, value, &mut state, &mut voices[current]);
                    }
                    'w' if !voices.is_empty() => {
                        align_lyrics(&mut voices[current], value, after_w);
                        after_w = true;
                        continue;
                    }
                    'W' => {
                        let words = metadata.extra.entry("W".to_string()).or_default();
                        if !words.is_empty() {
                            words.push('\n');
                        }
                        words.push_str(value);
                    }
                    _ => {}
                }
                after_w = false;
                continue;
            }
            after_w = false;
            let mut started: Vec<usize> = Vec::new();
            for (switch, music) in split_inline_voices(line) {
                if let Some(value) = switch {
                    current = switch_voice(&mut voices, value, &state);
                }
                if voices.is_empty() {
                    if music.trim().is_empty() {
                        continue;
                    }
                    current = ensure_voice(&mut voices, "1", None, &state);
                }
                if !continued && !started.contains(&current) {
                    voices[current].lyric_from = voices[current].events.len();
                    started.push(current);
                }
                parse_body_line(music, &mut state, &mut voices[current]);
            }
            continued = line
                .split('%')
                .next()
                .unwrap_or("")
                .trim_end()
                .ends_with('\\');
        }
    }

    for v in &mut voices {
        end_overlay(v);
        if v.open_ending.is_some()
            && !matches!(v.events.last(), Some(AbcItem::Barline(b)) if b.ending_type.is_none())
        {
            v.events.push(AbcItem::Barline(Barline::default()));
        }
        close_ending(v, None);
        mark_irregular_bars(&mut v.events, state.meter.map(|m| m.0));
    }

    if !in_body {
        return Err(AdapterError::Parse(
            "ABC tune has no K: line (no body)".to_string(),
        ));
    }

    if let (Some((meter, _)), Some(first)) = (state.meter, first_bar_length(&voices)) {
        if first < meter {
            metadata.partial_duration = Some(Duration::new(first));
        }
    }
    if let (Some(raw), Some(first)) = (header_tempo_raw.as_deref(), voices.first_mut()) {
        if let Some(t) = parse_tempo(raw, state.unit_length) {
            first.events.insert(0, AbcItem::Tempo(t));
        }
    }

    Ok(build_score(header_events, voices, metadata))
}

fn build_score(
    header_events: Vec<AbcItem>,
    voices: Vec<VoiceStream>,
    metadata: ScoreMetadata,
) -> Score {
    let staves: Vec<(Option<String>, Timeline)> = if voices.is_empty() {
        vec![(None, items_to_timeline(&header_events))]
    } else if voices.len() == 1 {
        let mut all = header_events;
        all.extend(voices.into_iter().next().unwrap().events);
        vec![(None, items_to_timeline(&all))]
    } else {
        voices
            .into_iter()
            .map(|v| {
                let mut all = header_events.clone();
                all.extend(v.events);
                (v.name, items_to_timeline(&all))
            })
            .collect()
    };
    assemble_staves(staves, metadata)
}

fn items_to_timeline(items: &[AbcItem]) -> Timeline {
    let mut tl = Timeline::default();
    let mut voices: std::collections::BTreeMap<u8, Vec<(Frac, VoiceElement)>> =
        std::collections::BTreeMap::new();
    let mut pos = Frac::from_integer(0);
    walk_items(items, &mut pos, 1, None, &mut tl, &mut voices);
    for (voice, mut elems) in voices {
        elems.sort_by_key(|(t, _)| *t);
        tl.place_voice(voice, &elems);
    }
    tl
}

fn walk_items(
    items: &[AbcItem],
    pos: &mut Frac,
    voice: u8,
    grace: Option<bool>,
    tl: &mut Timeline,
    voices: &mut std::collections::BTreeMap<u8, Vec<(Frac, VoiceElement)>>,
) {
    for item in items {
        match item {
            AbcItem::Elem(e) => {
                let mut e = e.clone();
                match &mut e {
                    VoiceElement::Note(n) => {
                        n.voice = voice;
                        n.staff = 1;
                        if let Some(slash) = grace {
                            n.is_grace = true;
                            n.grace_slash = slash;
                        }
                    }
                    VoiceElement::Chord(c) => {
                        c.voice = voice;
                        c.staff = 1;
                        for n in &mut c.notes {
                            n.voice = voice;
                            n.staff = 1;
                            if let Some(slash) = grace {
                                n.is_grace = true;
                                n.grace_slash = slash;
                            }
                        }
                    }
                    VoiceElement::Rest(r) => {
                        r.voice = voice;
                        r.staff = 1;
                    }
                }
                let dur = if grace.is_some() {
                    Frac::from_integer(0)
                } else {
                    e.metric_duration()
                };
                voices.entry(voice).or_default().push((*pos, e));
                *pos += dur;
            }
            AbcItem::Grace(inner, slash) => {
                let mut gpos = *pos;
                walk_items(inner, &mut gpos, voice, Some(*slash), tl, voices);
            }
            AbcItem::Tuplet(inner) => {
                walk_items(inner, pos, voice, grace, tl, voices);
            }
            AbcItem::Overlay(layers) => {
                let saved = *pos;
                let mut max_end = saved;
                for (i, layer) in layers.iter().enumerate() {
                    let mut p = saved;
                    let v = voice.saturating_add(u8::try_from(i).unwrap_or(u8::MAX));
                    walk_items(layer, &mut p, v, grace, tl, voices);
                    if p > max_end {
                        max_end = p;
                    }
                }
                *pos = max_end;
            }
            AbcItem::Time(ts) => tl.add(*pos, Event::Time(ts.clone())),
            AbcItem::Key(k) => tl.add(*pos, Event::Key(*k)),
            AbcItem::Transpose(tr) => tl.add(*pos, Event::Transpose(*tr)),
            AbcItem::Clef(c) => tl.add(*pos, Event::Clef(1, *c)),
            AbcItem::Tempo(t) => tl.add(
                *pos,
                Event::direction(Direction {
                    tempo: Some(t.clone()),
                    ..Direction::default()
                }),
            ),
            AbcItem::Direction(d) => {
                let mut d = d.clone();
                let at = *pos + std::mem::take(&mut d.offset);
                d.staff = 0;
                tl.add(at, Event::Direction(d));
            }
            AbcItem::Harmony(h) => tl.add(*pos, Event::Harmony(h.clone())),
            AbcItem::Barline(b) => tl.add_barline(*pos, b),
            AbcItem::Partial(d) => tl.add(*pos, Event::Partial(*d)),
        }
    }
}

fn apply_directive(directive: &str, state: &mut TuneState) {
    let mut t = directive.split_whitespace();
    if t.next() == Some("propagate-accidentals") {
        state.propagate = match t.next() {
            Some("not") => Propagate::Not,
            Some("pitch") => Propagate::Pitch,
            _ => Propagate::Octave,
        };
    }
}

fn first_bar_length(voices: &[VoiceStream]) -> Option<Frac> {
    let voice = voices.iter().find(|v| {
        v.events.iter().any(|m| {
            matches!(
                m,
                AbcItem::Elem(VoiceElement::Note(_) | VoiceElement::Chord(_))
                    | AbcItem::Tuplet(_)
                    | AbcItem::Overlay(_)
            )
        })
    })?;
    let mut total = Frac::from_integer(0);
    for m in &voice.events {
        match m {
            AbcItem::Barline(_) if total > Frac::from_integer(0) => return Some(total),
            _ => total += m.written_length(),
        }
    }
    None
}

fn mark_irregular_bars(events: &mut Vec<AbcItem>, mut meter: Option<Frac>) {
    let zero = Frac::from_integer(0);
    let mut marks = Vec::new();
    let (mut start, mut len, mut first, mut steady) = (0, zero, true, true);
    for (k, m) in events.iter().enumerate() {
        match m {
            AbcItem::Barline(_) => {
                if len > zero {
                    let irregular = match meter {
                        Some(bar) => len != bar && !(first && len < bar),
                        None => true,
                    };
                    if steady && irregular {
                        marks.push((start, len));
                    }
                    first = false;
                }
                (start, len, steady) = (k + 1, zero, true);
            }
            AbcItem::Time(ts) => {
                meter = Some(ts.beats_fraction());
                steady &= len == zero;
            }
            _ => len += m.written_length(),
        }
    }
    if meter.is_none() && steady && len > zero {
        marks.push((start, len));
    }
    for (k, d) in marks.into_iter().rev() {
        events.insert(k, AbcItem::Partial(d));
    }
}

fn is_header_line(line: &str) -> bool {
    let b = line.as_bytes();
    b.len() >= 2 && b[1] == b':' && (b[0] as char).is_ascii_uppercase()
}

fn is_field_line(line: &str) -> bool {
    let b = line.as_bytes();
    b.len() >= 2 && b[1] == b':' && (b[0].is_ascii_alphabetic() || b[0] == b'+')
}

fn split_field(line: &str) -> (char, &str) {
    let key = line.chars().next().unwrap();
    let value = line[2..].trim();
    let cut = value
        .char_indices()
        .find(|&(i, c)| c == '%' && !value[..i].ends_with('\\'))
        .map_or(value.len(), |(i, _)| i);
    (key, value[..cut].trim())
}

fn apply_inline_field(key: char, value: &str, state: &mut TuneState, voice: &mut VoiceStream) {
    match key {
        'M' => {
            if let Some(ts) = parse_meter(value) {
                voice.meter = Some(meter_length(&ts));
                voice.events.push(AbcItem::Time(ts));
            }
        }
        'L' => {
            if let Some(f) = parse_fraction(value).filter(|f| *f > Frac::from_integer(0)) {
                voice.unit = f;
            }
        }
        'K' => {
            let k = parse_key_field(value);
            if let Some(sig) = k.signature {
                voice.events.push(AbcItem::Key(sig));
            }
            voice.events.extend(voice_settings(k.clef, k.transpose));
            apply_key(&mut voice.pitch, &k);
        }
        'Q' => voice
            .events
            .extend(parse_tempo(value, voice.unit).map(AbcItem::Tempo)),
        'I' => apply_directive(value, state),
        _ => {}
    }
}

fn parse_tempo(value: &str, unit: Frac) -> Option<TempoDirection> {
    let mut text = None;
    let mut rest = value.trim().to_string();
    if let Some(open) = rest.find('"') {
        if let Some(len) = rest[open + 1..].find('"') {
            text = Some(rest[open + 1..open + 1 + len].to_string());
            rest = format!("{}{}", &rest[..open], &rest[open + 2 + len..]);
        }
    }
    let rest = rest.trim();
    let (beat, bpm) = match rest.split_once('=') {
        Some((b, n)) => {
            let sum = b
                .split_whitespace()
                .filter_map(parse_fraction)
                .try_fold(Frac::from_integer(0), |acc, f| {
                    num::CheckedAdd::checked_add(&acc, &f)
                })
                .unwrap_or(unit);
            (
                sum,
                n.trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite() && *v > 0.0),
            )
        }
        None => (
            unit,
            rest.parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && *v > 0.0),
        ),
    };
    if text.is_none() && bpm.is_none() {
        return None;
    }
    let (base, dots) = if (*beat.numer() as u64).is_power_of_two() || *beat.numer() == 1 {
        (beat, 0)
    } else {
        (beat * Frac::new(2, 3), 1)
    };
    let name = NoteType::from_length(base);
    Some(TempoDirection {
        text,
        beat_unit: bpm.and(name),
        per_minute: bpm,
        dots: if bpm.is_some() { dots } else { 0 },
        placement: Placement::Above,
    })
}

fn align_lyrics(voice: &mut VoiceStream, line: &str, again: bool) {
    enum Tok {
        Syl(String, bool),
        Hold,
        Skip,
        Bar,
    }
    let (from, verse) = match (again, voice.verse) {
        (true, Some((f, v))) => (f, v.saturating_add(1)),
        _ => (voice.lyric_from, 1),
    };
    let from = from.min(voice.events.len());
    let mut toks = Vec::new();
    let mut cur = String::new();
    let flush = |cur: &mut String, toks: &mut Vec<Tok>, hyphen: bool| {
        if !cur.is_empty() {
            toks.push(Tok::Syl(std::mem::take(cur), hyphen));
        } else if hyphen {
            toks.push(Tok::Skip);
        }
    };
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' => {
                if !cur.is_empty() {
                    flush(&mut cur, &mut toks, false);
                }
            }
            '-' => flush(&mut cur, &mut toks, true),
            '_' | '*' | '|' => {
                if !cur.is_empty() {
                    flush(&mut cur, &mut toks, false);
                }
                toks.push(match c {
                    '_' => Tok::Hold,
                    '*' => Tok::Skip,
                    _ => Tok::Bar,
                });
            }
            '~' => cur.push(' '),
            '\\' => cur.extend(chars.next()),
            _ => cur.push(c),
        }
    }
    flush(&mut cur, &mut toks, false);

    fn slots(events: &mut [AbcItem], f: &mut dyn FnMut(Option<&mut Note>)) {
        for m in events {
            match m {
                AbcItem::Elem(VoiceElement::Note(n)) => f(Some(n)),
                AbcItem::Elem(VoiceElement::Chord(c)) => {
                    if let Some(n) = c.notes.first_mut() {
                        f(Some(n));
                    }
                }
                AbcItem::Barline(_) => f(None),
                AbcItem::Tuplet(inner) => slots(inner, f),
                AbcItem::Overlay(layers) => {
                    if let Some(first) = layers.first_mut() {
                        slots(first, f);
                    }
                }
                _ => {}
            }
        }
    }
    let mut kinds: Vec<bool> = Vec::new();
    slots(&mut voice.events[from..], &mut |a| kinds.push(a.is_some()));
    let notes = kinds.iter().filter(|k| **k).count();
    let mut sung: Vec<Option<LyricSyllable>> = vec![None; notes];
    let (mut slot, mut note) = (0, 0);
    let mut hyphen = voice.open_words.contains(&verse);
    let mut last: Option<usize> = None;
    for tok in toks {
        if let Tok::Bar = tok {
            while slot < kinds.len() && kinds[slot] {
                slot += 1;
                note += 1;
            }
            slot += 1;
            continue;
        }
        while slot < kinds.len() && !kinds[slot] {
            slot += 1;
        }
        if slot >= kinds.len() {
            break;
        }
        match tok {
            Tok::Syl(text, h) => {
                let syllabic = match (hyphen, h) {
                    (false, false) => SyllabicType::Single,
                    (false, true) => SyllabicType::Begin,
                    (true, true) => SyllabicType::Middle,
                    (true, false) => SyllabicType::End,
                };
                sung[note] = Some(LyricSyllable {
                    elision: text.contains('\u{203F}'),
                    text,
                    syllabic,
                    number: verse,
                    extend: false,
                    name: None,
                });
                (hyphen, last) = (h, Some(note));
            }
            Tok::Hold => {
                if let Some(s) = last.and_then(|l| sung[l].as_mut()) {
                    s.extend = true;
                }
            }
            Tok::Skip | Tok::Bar => {}
        }
        slot += 1;
        note += 1;
    }
    let mut k = 0;
    slots(&mut voice.events[from..], &mut |a| {
        if let Some(n) = a {
            if let Some(s) = sung.get_mut(k).and_then(Option::take) {
                n.lyrics.push(s);
            }
            k += 1;
        }
    });
    voice.verse = Some((from, verse));
    voice.lyric_from = voice.events.len();
    voice.open_words.retain(|v| *v != verse);
    if hyphen {
        voice.open_words.push(verse);
    }
}

// ---------------------------------------------------------------------------
// Header value parsing
// ---------------------------------------------------------------------------

fn parse_meter(value: &str) -> Option<TimeSignature> {
    let v = value.trim();
    let (n, d) = match v {
        "C" => ("4", "4"),
        "C|" => ("2", "2"),
        _ => v.split_once('/')?,
    };
    let groups: Vec<u32> = n
        .trim()
        .trim_start_matches('(')
        .trim_end_matches(')')
        .split('+')
        .map(|p| p.trim().parse::<u32>().ok())
        .collect::<Option<_>>()?;
    let num: u32 = groups.iter().try_fold(0u32, |a, &g| a.checked_add(g))?;
    let den: u8 = d.trim().parse().ok()?;
    if num == 0 || den == 0 || num > u8::MAX as u32 {
        return None;
    }
    let beats: Vec<String> = groups.iter().map(u32::to_string).collect();
    Some(TimeSignature {
        beats: beats.join("+"),
        beat_type: den,
        symbol: meter_symbol(v),
    })
}

fn meter_length(ts: &TimeSignature) -> (Frac, bool) {
    (ts.beats_fraction(), ts.is_compound())
}

fn meter_symbol(value: &str) -> Option<TimeSymbol> {
    match value.trim() {
        "C" => Some(TimeSymbol::Common),
        "C|" => Some(TimeSymbol::Cut),
        _ => None,
    }
}

/// Parse a fraction like `1/8`, `1/4`, or a bare `1`, clamped to prevent
/// downstream `i64` overflow on crafted inputs.
fn parse_fraction(value: &str) -> Option<Frac> {
    const MAX_TERM: i64 = 1_000_000;
    let v = value.trim();
    if let Some((n, d)) = v.split_once('/') {
        let num: i64 = n.trim().parse().ok()?;
        let den: i64 = d.trim().parse().ok()?;
        if !(1..=MAX_TERM).contains(&den) || !(0..=MAX_TERM).contains(&num) {
            return None;
        }
        Some(Frac::new(num, den))
    } else {
        let num: i64 = v.parse().ok()?;
        if !(0..=MAX_TERM).contains(&num) {
            return None;
        }
        Some(Frac::from_integer(num))
    }
}

fn default_unit_length(meter: Option<Frac>) -> Frac {
    match meter {
        Some(m) if m < Frac::new(3, 4) => Frac::new(1, 16),
        _ => Frac::new(1, 8),
    }
}

#[derive(Debug, Default)]
struct KeyField {
    signature: Option<KeySignature>,
    alters: Option<[i32; 7]>,
    octave: Option<i32>,
    clef: Option<Clef>,
    transpose: Option<i32>,
}

fn parse_key_field(value: &str) -> KeyField {
    let mut out = KeyField::default();
    let mut toks = value.split_whitespace().peekable();
    if let Some(&first) = toks.peek() {
        if first.eq_ignore_ascii_case("none") {
            toks.next();
            out.alters = Some([0; 7]);
            out.signature = Some(KeySignature::default());
        } else if first == "HP" || first == "Hp" {
            toks.next();
            let mut a = [0; 7];
            let mut sig = KeySignature::default();
            if first == "Hp" {
                a[0] = 1;
                a[3] = 1;
                sig.fifths = 2;
            }
            out.alters = Some(a);
            out.signature = Some(sig);
        } else if let Some(sig) = parse_tonic(first, &mut toks) {
            out.alters = Some(KeySignature::letter_alters(sig.fifths as i32));
            out.signature = Some(sig);
        }
    }
    for t in toks {
        if t == "exp" {
            out.alters = Some([0; 7]);
        } else if let Some(o) = t.strip_prefix("octave=") {
            out.octave = parse_octave(o);
        } else if let Some(c) = t.strip_prefix("clef=") {
            out.clef = parse_clef(c).or(out.clef);
        } else if let Some(n) = t.strip_prefix("transpose=") {
            out.transpose = parse_transpose(n);
        } else if t.contains('=') && !t.starts_with('=') {
            // layout only
        } else if let Some(c) = parse_clef(t) {
            out.clef = Some(c);
        } else if let Some((letter, alter)) = parse_key_accidental(t) {
            out.alters.get_or_insert(KeySignature::letter_alters(
                out.signature.map_or(0, |k| k.fifths as i32),
            ))[letter] = alter;
        }
    }
    if out.octave.is_none() {
        out.octave = out.clef.map(|c| c.octave_change as i32).filter(|o| *o != 0);
    }
    out
}

fn parse_octave(v: &str) -> Option<i32> {
    v.parse::<i32>().ok().map(|o| o.clamp(-4, 4))
}

fn parse_tonic<'a>(
    first: &str,
    toks: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>,
) -> Option<KeySignature> {
    if first.contains('=') {
        return None;
    }
    let mut chars = first.chars().peekable();
    let letter = *chars.peek()?;
    if !('A'..='G').contains(&letter) {
        return None;
    }
    chars.next();
    let mut tonic_fifths: i8 = match letter {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => -1,
        'G' => 1,
        'A' => 3,
        _ => 5,
    };
    match chars.peek() {
        Some('#') => {
            tonic_fifths += 7;
            chars.next();
        }
        Some('b') => {
            tonic_fifths -= 7;
            chars.next();
        }
        _ => {}
    }
    toks.next();
    let mut rest: String = chars.collect::<String>().to_lowercase();
    if rest.is_empty() {
        if let Some(&next) = toks.peek() {
            let m = next.to_lowercase();
            if mode_word(&m).is_some() {
                rest = m;
                toks.next();
            }
        }
    }
    let (mode, offset) = mode_from_str(&rest);
    Some(KeySignature {
        fifths: clamp_fifths(tonic_fifths + offset),
        mode,
    })
}

fn mode_word(s: &str) -> Option<(KeyMode, i8)> {
    let head: String = s.chars().take(3).collect();
    Some(match (s, head.as_str()) {
        ("m", _) => (KeyMode::Minor, -3),
        (_, "maj" | "ion") => (KeyMode::Major, 0),
        (_, "min" | "aeo") => (KeyMode::Minor, -3),
        (_, "dor") => (KeyMode::Dorian, -2),
        (_, "phr") => (KeyMode::Phrygian, -4),
        (_, "lyd") => (KeyMode::Lydian, 1),
        (_, "mix") => (KeyMode::Mixolydian, -1),
        (_, "loc") => (KeyMode::Locrian, -5),
        _ => return None,
    })
}

fn parse_key_accidental(t: &str) -> Option<(usize, i32)> {
    let acc_len = t
        .chars()
        .take_while(|c| matches!(c, '^' | '_' | '='))
        .count();
    let alter = match &t[..acc_len] {
        "^" => 1,
        "^^" => 2,
        "_" => -1,
        "__" => -2,
        "=" => 0,
        _ => return None,
    };
    let mut rest = t[acc_len..].chars();
    let letter = letter_index(rest.next()?)?;
    rest.next().is_none().then_some((letter, alter))
}

fn letter_index(c: char) -> Option<usize> {
    "CDEFGAB".find(c.to_ascii_uppercase())
}

fn apply_key(pitch: &mut PitchState, k: &KeyField) {
    if let Some(a) = k.alters {
        pitch.key = a;
    }
    if let Some(o) = k.octave {
        pitch.octave_shift = o;
    }
}

fn parse_clef(name: &str) -> Option<Clef> {
    let (name, octave_change) = if let Some(n) = name.strip_suffix("-8") {
        (n, -1)
    } else if let Some(n) = name.strip_suffix("+8") {
        (n, 1)
    } else {
        (name, 0)
    };
    let base = name.trim_end_matches(|c: char| c.is_ascii_digit());
    let line = name[base.len()..].parse::<u8>().ok();
    let (sign, default_line) = match base {
        "treble" => (ClefSign::G, 2),
        "bass" => (ClefSign::F, 4),
        "alto" => (ClefSign::C, 3),
        "tenor" => (ClefSign::C, 4),
        "perc" => (ClefSign::Percussion, 3),
        _ => return None,
    };
    Some(Clef {
        sign,
        line: line.unwrap_or(default_line),
        octave_change,
    })
}

fn mode_from_str(s: &str) -> (KeyMode, i8) {
    let s = s.trim();
    if s.is_empty() {
        return (KeyMode::Major, 0);
    }
    mode_word(s).unwrap_or(if s.starts_with('m') {
        (KeyMode::Minor, -3)
    } else {
        (KeyMode::Major, 0)
    })
}

fn clamp_fifths(f: i8) -> i8 {
    f.clamp(-7, 7)
}

// ---------------------------------------------------------------------------
// Body parsing
// ---------------------------------------------------------------------------

fn parse_body_line(line: &str, state: &mut TuneState, voice: &mut VoiceStream) {
    parse_music(line, state, voice, false);
}

fn parse_music(line: &str, state: &mut TuneState, voice: &mut VoiceStream, grace: bool) {
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    // A line's end ends a beam, but a grace group inside a beam does not.
    if !grace {
        voice.beam_from = None;
    }
    let mut tuplet: Option<(u8, u8, usize, usize)> = None;
    let mut broken: Option<Frac> = None;
    while i < chars.len() {
        let c = chars[i];
        let before = voice.events.len();
        match c {
            '(' if chars.get(i + 1).is_some_and(|d| d.is_ascii_digit()) => {
                close_tuplet(&mut tuplet, &mut voice.events);
                let compound = voice.meter.is_some_and(|m| m.1);
                let ((p, q, r), next) = parse_tuplet_spec(&chars, i + 1, compound);
                tuplet = Some((p, q, r, voice.events.len()));
                i = next;
            }
            ' ' | '\t' => i += 1,
            '%' => break,
            '[' if chars.get(i + 2) == Some(&':')
                && chars.get(i + 1).is_some_and(|k| k.is_ascii_alphabetic()) =>
            {
                let end = chars[i..]
                    .iter()
                    .position(|c| *c == ']')
                    .map_or(chars.len(), |k| i + k);
                let value: String = chars[(i + 3).min(end)..end].iter().collect();
                apply_inline_field(chars[i + 1], value.trim(), state, voice);
                i = end + 1;
            }
            '|' | ':' | '[' if is_barline_at(&chars, i) => {
                let (mut bar, next) = parse_barline(&chars, i);
                if bar.style != BarlineType::Regular {
                    close_ending(voice, Some(&mut bar));
                }
                end_overlay(voice);
                voice.events.push(AbcItem::Barline(bar));
                voice.pitch.bar.clear();
                i = next;
                if chars.get(i).is_some_and(|c| c.is_ascii_digit()) {
                    open_ending(voice, &chars, &mut i);
                }
            }
            '[' if chars.get(i + 1).is_some_and(|c| c.is_ascii_digit()) => {
                i += 1;
                open_ending(voice, &chars, &mut i);
            }
            '"' => {
                let end = chars[i + 1..]
                    .iter()
                    .position(|x| *x == '"')
                    .map_or(chars.len(), |k| i + 1 + k);
                let text: String = chars[i + 1..end].iter().collect();
                if !grace {
                    voice.events.extend(quoted(&text));
                }
                i = end + 1;
            }
            '!' | '+' => match chars[i + 1..].iter().position(|x| *x == c) {
                Some(k) if is_decoration_name(&chars[i + 1..i + 1 + k]) => {
                    let name: String = chars[i + 1..i + 1 + k].iter().collect();
                    voice.pending.extend(decoration(&name));
                    i += k + 2;
                }
                _ => i += 1,
            },
            '.' | '~' | 'H' | 'L' | 'M' | 'O' | 'P' | 'S' | 'T' | 'u' | 'v' => {
                voice.pending.extend(decoration(&c.to_string()));
                i += 1;
            }
            '(' if chars.get(i + 1) != Some(&'&') => {
                voice.slurs = voice.slurs.saturating_add(1);
                voice.pending.push(AbcMark::SlurStart(voice.slurs));
                i += 1;
            }
            ')' => {
                if voice.slurs > 0 {
                    attach(&mut voice.events, AbcMark::SlurStop(voice.slurs));
                    voice.slurs -= 1;
                }
                i += 1;
            }
            '{' => {
                let mut j = i + 1;
                let slash = chars.get(j) == Some(&'/');
                if slash {
                    j += 1;
                }
                let end = chars[j..]
                    .iter()
                    .position(|c| *c == '}')
                    .map(|k| j + k)
                    .unwrap_or(chars.len());
                let body: String = chars[j..end].iter().collect();
                let outer = std::mem::take(&mut voice.events);
                parse_music(&body, state, voice, true);
                let inner = std::mem::replace(&mut voice.events, outer);
                if !inner.is_empty() {
                    voice.events.push(AbcItem::Grace(inner, slash));
                }
                i = end + 1;
            }
            '[' => {
                let (chord, next, tied) = parse_chord(&chars, i, state, voice, grace);
                if let Some(mut ch) = chord {
                    if !grace {
                        take_pending(voice, &mut ch);
                    }
                    voice.events.push(ch);
                    if !grace {
                        voice.pitch.tie(&tied);
                    }
                }
                i = next;
            }
            'z' | 'x' => {
                voice.pitch.tied.clear();
                let (duration, next) = parse_duration(&chars, i + 1, voice.unit);
                let mut r = Rest::new(duration);
                r.is_spacer = c == 'x';
                voice.events.push(AbcItem::Elem(VoiceElement::Rest(r)));
                i = next;
            }
            'Z' | 'X' => {
                voice.pitch.tied.clear();
                i += 1;
                let mut bars: u32 = 0;
                while let Some(d) = chars.get(i).and_then(|c| c.to_digit(10)) {
                    bars = (bars * 10 + d).min(MAX_BAR_RESTS);
                    i += 1;
                }
                let bar = Duration::new(voice.meter.map_or(Frac::from_integer(1), |m| m.0));
                for k in 0..bars.max(1) {
                    if k > 0 {
                        voice.events.push(AbcItem::Barline(Barline::default()));
                    }
                    let mut r = Rest::new(bar.clone());
                    if c == 'X' {
                        r.is_spacer = true;
                    } else {
                        r.is_measure_rest = true;
                    }
                    voice.events.push(AbcItem::Elem(VoiceElement::Rest(r)));
                }
            }
            '>' | '<' => {
                let mut n = 0;
                while chars.get(i) == Some(&c) {
                    n += 1;
                    i += 1;
                }
                let short = Frac::new(1, 1 << n.min(6));
                let long = Frac::from_integer(2) - short;
                let (prev, next) = if c == '>' {
                    (long, short)
                } else {
                    (short, long)
                };
                if let Some(m) = last_timed(&mut voice.events) {
                    scale_duration(m, prev);
                }
                broken = Some(next);
            }
            '&' => {
                close_tuplet(&mut tuplet, &mut voice.events);
                let start = bar_start(&voice.events);
                let layer = voice.events.split_off(start);
                voice.overlay.push(layer);
                voice.pitch.tied.clear();
                i += 1;
            }
            '^' | '_' | '=' | 'A'..='G' | 'a'..='g' => {
                let (note, next) = parse_note(&chars, i, state, voice, grace);
                if let Some(mut n) = note {
                    if !grace {
                        take_pending(voice, &mut n);
                    }
                    voice.events.push(n);
                    if !grace {
                        voice.pitch.tied.clear();
                    }
                }
                i = next;
            }
            '-' => {
                let tied = attach_tie(&mut voice.events);
                voice.pitch.tie(&tied);
                i += 1;
            }
            _ => i += 1,
        }
        if broken.is_some() {
            let start = before.min(voice.events.len());
            if let Some(m) = voice.events[start..].iter_mut().find(|m| is_sounding(m)) {
                scale_duration(m, broken.take().unwrap_or(Frac::from_integer(1)));
            }
        }
        if let Some((_, _, rem, _)) = &mut tuplet {
            let n = voice.events[before.min(voice.events.len())..]
                .iter()
                .filter(|m| is_sounding(m))
                .count();
            *rem = rem.saturating_sub(n);
        }
        if !grace {
            beam_by_spacing(voice, before, c);
        }
        if matches!(tuplet, Some((_, _, 0, _))) {
            close_tuplet(&mut tuplet, &mut voice.events);
            voice.beam_from = None;
        }
    }
    // ponytail: a tuplet left open at end of line is closed here; ABC allows a
    // tuplet to span a line break, but that is vanishingly rare in real tunes.
    close_tuplet(&mut tuplet, &mut voice.events);
}

fn decoration(name: &str) -> Option<AbcMark> {
    let art = |name| {
        Some(AbcMark::Articulation(Articulation {
            name,
            placement: Placement::default(),
        }))
    };
    let orn = |name| {
        Some(AbcMark::Ornament(Ornament {
            name,
            placement: Placement::default(),
        }))
    };
    let wedge = |wedge_type| {
        Some(AbcMark::Wedge(Wedge {
            wedge_type,
            placement: Placement::default(),
        }))
    };
    let technical = |name, value: &str| {
        Some(AbcMark::Technical(Technical {
            name,
            value: value.to_string(),
        }))
    };
    let fermata = |inverted| {
        Some(AbcMark::Fermata(Fermata {
            shape: FermataShape::Normal,
            inverted,
        }))
    };
    match name {
        "pppppp" | "ppppp" | "pppp" | "ppp" | "pp" | "p" | "mp" | "mf" | "f" | "ff" | "fff"
        | "ffff" | "fffff" | "ffffff" | "sfz" | "sf" | "sff" | "sffz" | "sfp" | "sfpp" | "sfzp"
        | "sp" | "spp" | "fp" | "fz" | "rf" | "rfz" | "pf" | "n" => {
            Some(AbcMark::Dynamic(DynamicMark {
                sign: name.into(),
                placement: Placement::default(),
            }))
        }
        "<(" | "crescendo(" => wedge(WedgeType::Crescendo),
        ">(" | "diminuendo(" | "decrescendo(" => wedge(WedgeType::Diminuendo),
        "<)" | ">)" | "crescendo)" | "diminuendo)" | "decrescendo)" => wedge(WedgeType::Stop),
        "." | "staccato" => art(ArticulationType::Staccato),
        ">" | "accent" | "emphasis" | "L" => art(ArticulationType::Accent),
        "^" | "marcato" => art(ArticulationType::StrongAccent),
        "tenuto" => art(ArticulationType::Tenuto),
        "wedge" | "staccatissimo" => art(ArticulationType::Staccatissimo),
        "breath" => art(ArticulationType::BreathMark),
        "trill" | "T" => orn(OrnamentType::TrillMark),
        "lowermordent" | "mordent" | "M" => orn(OrnamentType::Mordent),
        "uppermordent" | "pralltriller" | "P" => orn(OrnamentType::InvertedMordent),
        "turn" | "roll" | "~" => orn(OrnamentType::Turn),
        "invertedturn" => orn(OrnamentType::InvertedTurn),
        "fermata" | "H" => fermata(false),
        "invertedfermata" => fermata(true),
        "upbow" | "u" => technical(TechnicalType::UpBow, ""),
        "downbow" | "v" => technical(TechnicalType::DownBow, ""),
        "0" | "1" | "2" | "3" | "4" | "5" => technical(TechnicalType::Fingering, name),
        _ => None,
    }
}

fn quoted(text: &str) -> Option<AbcItem> {
    let first = text.chars().next()?;
    let annotation = |words: &str| -> Option<AbcItem> {
        (!words.trim().is_empty()).then(|| {
            AbcItem::Direction(Box::new(Direction {
                text: Some(TextDirection {
                    text: words.trim().to_string(),
                    placement: if first == '_' {
                        Placement::Below
                    } else {
                        Placement::Above
                    },
                    font_style: None,
                    font_weight: None,
                }),
                ..Direction::default()
            }))
        })
    };
    if let Some(words) = text.strip_prefix(['^', '_', '<', '>', '@']) {
        return annotation(words);
    }
    let pitch = |s: &str| -> Option<(ChordPitch, usize)> {
        let step = s
            .get(..1)
            .filter(|c| ("A"..="G").contains(c))
            .and_then(PitchStep::from_name)?;
        let sign = |c: char| match c {
            '#' | '♯' => 1.0,
            'b' | '♭' => -1.0,
            _ => 0.0,
        };
        let first = s[1..].chars().next().map_or(0.0, sign);
        let signs: Vec<char> = s[1..]
            .chars()
            .take_while(|&c| first != 0.0 && sign(c) == first)
            .take(2)
            .collect();
        let alter = first * signs.len() as f64;
        let n = 1 + signs.iter().map(|c| c.len_utf8()).sum::<usize>();
        Some((ChordPitch { step, alter }, n))
    };
    if matches!(text.trim(), "N.C." | "NC" | "N.C") {
        return Some(AbcItem::Harmony(Harmony {
            root: ChordPitch {
                step: PitchStep::C,
                alter: 0.0,
            },
            kind: ChordKind::NoChord,
            bass: None,
            degrees: Vec::new(),
            offset: Frac::from_integer(0),
            function: None,
        }));
    }
    let Some((root, n)) = pitch(text) else {
        return annotation(text);
    };
    let (quality, bass) = match text[n..].rsplit_once('/') {
        Some((q, b)) if pitch(b.trim()).is_some_and(|(_, len)| len == b.trim().len()) => {
            (q, pitch(b.trim()).map(|p| p.0))
        }
        _ => (&text[n..], None),
    };
    match parse_chord_suffix(quality.trim()) {
        Some((kind, degrees)) => Some(AbcItem::Harmony(Harmony {
            root,
            kind,
            bass,
            degrees,
            offset: Frac::from_integer(0),
            function: None,
        })),
        None => annotation(text),
    }
}

fn attach(events: &mut [AbcItem], mark: AbcMark) {
    match events.iter_mut().rev().find(|m| {
        matches!(
            m,
            AbcItem::Elem(VoiceElement::Note(_) | VoiceElement::Chord(_)) | AbcItem::Tuplet(_)
        )
    }) {
        Some(AbcItem::Elem(VoiceElement::Note(n))) => apply_mark(n, mark),
        Some(AbcItem::Elem(VoiceElement::Chord(c))) => {
            if let Some(n) = c.notes.first_mut() {
                apply_mark(n, mark);
            }
        }
        Some(AbcItem::Tuplet(inner)) => attach(inner, mark),
        _ => {}
    }
}

fn take_pending(voice: &mut VoiceStream, m: &mut AbcItem) {
    let target = match m {
        AbcItem::Elem(VoiceElement::Note(n)) => Some(n.as_mut()),
        AbcItem::Elem(VoiceElement::Chord(c)) => c.notes.first_mut(),
        _ => None,
    };
    if let Some(n) = target {
        for mark in voice.pending.drain(..) {
            apply_mark(n, mark);
        }
    }
}

fn is_decoration_name(s: &[char]) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && s.iter()
            .all(|c| !c.is_whitespace() && !matches!(c, '|' | '[' | ']' | '{' | '}' | '"'))
}

fn open_ending(voice: &mut VoiceStream, chars: &[char], i: &mut usize) {
    let start = *i;
    while *i < chars.len() && (chars[*i].is_ascii_digit() || matches!(chars[*i], ',' | '-')) {
        *i += 1;
    }
    let number: u8 = chars[start..*i]
        .iter()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .parse()
        .unwrap_or(1);
    close_ending(voice, None);
    voice.events.push(AbcItem::Barline(Barline {
        location: BarlineLocation::Left,
        ending_number: Some(number),
        ending_type: Some(EndingType::Start),
        ..Barline::default()
    }));
    voice.open_ending = Some(number);
}

fn close_ending(voice: &mut VoiceStream, bar: Option<&mut Barline>) {
    let Some(number) = voice.open_ending.take() else {
        return;
    };
    let target = match bar {
        Some(b) => Some(b),
        None => voice.events.iter_mut().rev().find_map(|m| match m {
            AbcItem::Barline(b) if b.ending_type.is_none() => Some(b),
            _ => None,
        }),
    };
    if let Some(b) = target {
        b.ending_number = Some(number);
        b.ending_type = Some(EndingType::Stop);
    }
}

fn is_sounding(m: &AbcItem) -> bool {
    matches!(m, AbcItem::Elem(_))
}

const MAX_BAR_RESTS: u32 = 1000;

fn scale_duration(m: &mut AbcItem, f: Frac) {
    let dur = match m {
        AbcItem::Elem(VoiceElement::Note(n)) => &mut n.duration,
        AbcItem::Elem(VoiceElement::Rest(r)) => &mut r.duration,
        AbcItem::Elem(VoiceElement::Chord(c)) => &mut c.duration,
        _ => return,
    };
    let written = dur.base * crate::ir::duration::dot_multiplier(dur.dots);
    if let Some(scaled) = num::CheckedMul::checked_mul(&written, &f) {
        // Guard against repeated `> > > ...` blowing up numer/denom.
        if scaled.numer().abs() <= 1_000_000 && scaled.denom().abs() <= 1_000_000 {
            dur.base = scaled;
            dur.dots = 0;
        }
    }
    if let AbcItem::Elem(VoiceElement::Chord(c)) = m {
        let d = c.duration.clone();
        for n in &mut c.notes {
            n.duration = d.clone();
        }
    }
}

fn last_timed(events: &mut [AbcItem]) -> Option<&mut AbcItem> {
    let m = events.iter_mut().rev().find(|m| {
        !matches!(
            m,
            AbcItem::Grace(..)
                | AbcItem::Clef(_)
                | AbcItem::Key(_)
                | AbcItem::Direction(_)
                | AbcItem::Harmony(_)
                | AbcItem::Tempo(_)
        )
    })?;
    match m {
        AbcItem::Tuplet(inner) => last_timed(inner),
        other => Some(other),
    }
}

fn bar_start(events: &[AbcItem]) -> usize {
    events
        .iter()
        .rposition(|m| matches!(m, AbcItem::Barline(_)))
        .map_or(0, |k| k + 1)
}

fn end_overlay(voice: &mut VoiceStream) {
    if voice.overlay.is_empty() {
        return;
    }
    let start = bar_start(&voice.events);
    let last = voice.events.split_off(start);
    voice.overlay.push(last);
    let layers = std::mem::take(&mut voice.overlay);
    voice.events.push(AbcItem::Overlay(layers));
}

fn parse_tuplet_spec(chars: &[char], start: usize, compound: bool) -> ((u8, u8, usize), usize) {
    fn num(chars: &[char], i: &mut usize) -> Option<u8> {
        let mut v: u32 = 0;
        let mut saw = false;
        while let Some(d) = chars.get(*i).and_then(|c| c.to_digit(10)) {
            v = (v * 10 + d).min(255);
            saw = true;
            *i += 1;
        }
        saw.then_some(v.max(1) as u8)
    }
    let mut i = start;
    let p = num(chars, &mut i).unwrap_or(3);
    let mut q = None;
    let mut r = None;
    if chars.get(i) == Some(&':') {
        i += 1;
        q = num(chars, &mut i);
        if chars.get(i) == Some(&':') {
            i += 1;
            r = num(chars, &mut i);
        }
    }
    let q = q.unwrap_or(match p {
        2 | 4 | 8 => 3,
        3 | 6 => 2,
        _ if compound => 3,
        _ => 2,
    });
    ((p, q, r.unwrap_or(p) as usize), i)
}

fn beam_by_spacing(voice: &mut VoiceStream, before: usize, c: char) {
    if matches!(c, ' ' | '\t') {
        voice.beam_from = None;
        return;
    }
    fn lead(m: &mut AbcItem) -> Option<&mut Note> {
        match m {
            AbcItem::Elem(VoiceElement::Note(n)) => Some(n),
            AbcItem::Elem(VoiceElement::Chord(c)) => c.notes.first_mut(),
            _ => None,
        }
    }
    for k in before.min(voice.events.len())..voice.events.len() {
        let beamable = match &voice.events[k] {
            AbcItem::Elem(VoiceElement::Note(n)) => n.duration.base < Frac::new(1, 4),
            AbcItem::Elem(VoiceElement::Chord(c)) => c.duration.base < Frac::new(1, 4),
            AbcItem::Harmony(_) | AbcItem::Direction(_) | AbcItem::Grace(..) => continue,
            _ => {
                voice.beam_from = None;
                continue;
            }
        };
        if let Some(n) = lead(&mut voice.events[k]) {
            n.no_auto_beam = true;
        }
        if !beamable {
            voice.beam_from = None;
            continue;
        }
        if let Some(j) = voice.beam_from {
            if let Some(n) = lead(&mut voice.events[j]) {
                match n.beams.iter().position(|b| b.beam_type == BeamValue::End) {
                    Some(p) => {
                        n.beams.remove(p);
                    }
                    None => n.beams.push(BeamEvent {
                        beam_type: BeamValue::Begin,
                        number: 1,
                    }),
                }
            }
            if let Some(n) = lead(&mut voice.events[k]) {
                n.beams.push(BeamEvent {
                    beam_type: BeamValue::End,
                    number: 1,
                });
            }
        }
        voice.beam_from = Some(k);
    }
}

fn close_tuplet(tuplet: &mut Option<(u8, u8, usize, usize)>, events: &mut Vec<AbcItem>) {
    let Some((actual, normal, _, start)) = tuplet.take() else {
        return;
    };
    if start >= events.len() {
        return;
    }
    let mut inner = events.split_off(start);
    for m in &mut inner {
        match m {
            AbcItem::Elem(VoiceElement::Note(n)) => {
                n.duration.tuplet_actual = actual;
                n.duration.tuplet_normal = normal;
            }
            AbcItem::Elem(VoiceElement::Rest(r)) => {
                r.duration.tuplet_actual = actual;
                r.duration.tuplet_normal = normal;
            }
            AbcItem::Elem(VoiceElement::Chord(c)) => {
                c.duration.tuplet_actual = actual;
                c.duration.tuplet_normal = normal;
                for n in &mut c.notes {
                    n.duration.tuplet_actual = actual;
                    n.duration.tuplet_normal = normal;
                }
            }
            _ => {}
        }
    }
    events.push(AbcItem::Tuplet(inner));
}

fn is_barline_at(chars: &[char], i: usize) -> bool {
    match chars[i] {
        '|' => true,
        ':' => chars.get(i + 1) == Some(&'|') || chars.get(i + 1) == Some(&':'),
        '[' => chars.get(i + 1) == Some(&'|'),
        _ => false,
    }
}

fn parse_barline(chars: &[char], start: usize) -> (Barline, usize) {
    let mut i = start;
    let mut run = String::new();
    while i < chars.len() && matches!(chars[i], '|' | ':' | ']' | '[') {
        if chars[i] == '[' && chars.get(i + 1) != Some(&'|') {
            break;
        }
        run.push(chars[i]);
        i += 1;
    }
    let mut bar = Barline::default();
    let closes = run.starts_with(':');
    let opens = run.ends_with(':');
    if closes && opens {
        bar.style = BarlineType::RepeatBoth;
        bar.repeat_direction = Some(RepeatDirection::Backward);
    } else if closes {
        bar.style = BarlineType::RepeatBackward;
        bar.repeat_direction = Some(RepeatDirection::Backward);
    } else if opens {
        bar.style = BarlineType::RepeatForward;
        bar.repeat_direction = Some(RepeatDirection::Forward);
    } else if run == "||" {
        bar.style = BarlineType::Double;
    } else if run == "|]" || run == "[|" {
        bar.style = BarlineType::Final;
    } else {
        bar.style = BarlineType::Regular;
    }
    (bar, i)
}

fn parse_chord(
    chars: &[char],
    start: usize,
    state: &TuneState,
    voice: &mut VoiceStream,
    grace: bool,
) -> (Option<AbcItem>, usize, Vec<Pitch>) {
    let mut i = start + 1;
    let mut notes: Vec<Note> = Vec::new();
    let mut first_len: Option<Frac> = None;
    while i < chars.len() && chars[i] != ']' {
        match chars[i] {
            '^' | '_' | '=' | 'A'..='G' | 'a'..='g' => {
                if let (Some(AbcItem::Elem(VoiceElement::Note(mut n))), next) =
                    parse_note(chars, i, state, voice, grace)
                {
                    first_len.get_or_insert(n.duration.actual_duration());
                    i = next;
                    if chars.get(i) == Some(&'-') {
                        n.ties.push(TieEvent {
                            tie_type: StartStop::Start,
                        });
                        i += 1;
                    }
                    notes.push(*n);
                } else {
                    i += 1;
                }
            }
            q @ ('!' | '"') => {
                i += 1;
                while i < chars.len() && chars[i] != q {
                    i += 1;
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    i += 1;
    let unit = voice.unit;
    let (outer, next) = parse_duration(chars, i, unit);
    if notes.is_empty() {
        return (None, next, Vec::new());
    }
    let len = first_len.unwrap_or(unit) * (outer.actual_duration() / unit);
    let dur = Duration::new(len);
    let tied: Vec<Pitch> = notes
        .iter()
        .filter(|n| n.ties.iter().any(|t| t.tie_type == StartStop::Start))
        .map(|n| n.pitch)
        .collect();
    for n in &mut notes {
        n.duration = dur.clone();
    }
    (
        Some(AbcItem::Elem(VoiceElement::Chord(Chord::new(dur, notes)))),
        next,
        tied,
    )
}

fn parse_note(
    chars: &[char],
    start: usize,
    state: &TuneState,
    voice: &mut VoiceStream,
    grace: bool,
) -> (Option<AbcItem>, usize) {
    let mut i = start;
    let mut written: Option<i32> = None;
    while i < chars.len() {
        match chars[i] {
            '^' => {
                written = Some(written.unwrap_or(0) + 1);
                i += 1;
            }
            '_' => {
                written = Some(written.unwrap_or(0) - 1);
                i += 1;
            }
            '=' => {
                written = Some(0);
                i += 1;
                break;
            }
            _ => break,
        }
    }
    if i >= chars.len() {
        return (None, i);
    }
    let letter = chars[i];
    let (step, base_octave) = match letter {
        'C'..='G' | 'A' | 'B' => (step_from_letter(letter), 4),
        'a'..='g' => (step_from_letter(letter.to_ascii_uppercase()), 5),
        _ => return (None, i + 1),
    };
    i += 1;
    let mut octave = base_octave;
    while i < chars.len() {
        match chars[i] {
            '\'' => {
                octave += 1;
                i += 1;
            }
            ',' => {
                octave -= 1;
                i += 1;
            }
            _ => break,
        }
    }
    let (duration, next) = parse_duration(chars, i, voice.unit);
    let letter_idx = letter_index(letter).unwrap_or(0);
    let pitch_state = &mut voice.pitch;
    let alter = pitch_state.alteration(letter_idx, octave, written, state.propagate, grace);
    let octave = octave + pitch_state.octave_shift;
    let pitch = Pitch::with_alter(step, Alter::from_integer(alter), octave);
    (
        Some(AbcItem::Elem(VoiceElement::Note(Box::new(Note::new(
            pitch, duration,
        ))))),
        next,
    )
}

fn step_from_letter(letter: char) -> PitchStep {
    match letter {
        'C' => PitchStep::C,
        'D' => PitchStep::D,
        'E' => PitchStep::E,
        'F' => PitchStep::F,
        'G' => PitchStep::G,
        'A' => PitchStep::A,
        'B' => PitchStep::B,
        _ => PitchStep::C,
    }
}

fn parse_duration(chars: &[char], start: usize, unit: Frac) -> (Duration, usize) {
    const MAX_DUR: i64 = 1_000_000;
    let mut i = start;
    let mut num: i64 = 0;
    let mut saw_num = false;
    while i < chars.len() && chars[i].is_ascii_digit() {
        num = (num.saturating_mul(10)).saturating_add(chars[i].to_digit(10).unwrap() as i64);
        saw_num = true;
        i += 1;
    }
    if !saw_num {
        num = 1;
    }
    num = num.min(MAX_DUR);
    let mut den: i64 = 1;
    if i < chars.len() && chars[i] == '/' {
        let mut slashes = 0;
        while i < chars.len() && chars[i] == '/' {
            slashes += 1;
            i += 1;
        }
        let mut den_num: i64 = 0;
        let mut saw_den = false;
        while i < chars.len() && chars[i].is_ascii_digit() {
            den_num =
                (den_num.saturating_mul(10)).saturating_add(chars[i].to_digit(10).unwrap() as i64);
            saw_den = true;
            i += 1;
        }
        den = if saw_den {
            den_num.clamp(1, MAX_DUR)
        } else {
            1i64 << slashes.min(20)
        };
    }
    let mult = Frac::new(num, den.max(1));
    let total = num::CheckedMul::checked_mul(&unit, &mult).unwrap_or(unit);
    (Duration::new(total), i)
}

fn attach_tie(events: &mut [AbcItem]) -> Vec<Pitch> {
    match events.last_mut() {
        Some(AbcItem::Elem(VoiceElement::Note(n))) => {
            n.ties.push(TieEvent {
                tie_type: StartStop::Start,
            });
            vec![n.pitch]
        }
        Some(AbcItem::Elem(VoiceElement::Chord(c))) => {
            for n in &mut c.notes {
                if !n.ties.iter().any(|t| t.tie_type == StartStop::Start) {
                    n.ties.push(TieEvent {
                        tie_type: StartStop::Start,
                    });
                }
            }
            c.notes.iter().map(|n| n.pitch).collect()
        }
        Some(AbcItem::Tuplet(inner)) => attach_tie(inner),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> Score {
        AbcToIrAdapter::new().convert_str(s).unwrap()
    }

    fn all_elements(score: &Score) -> Vec<&VoiceElement> {
        score
            .parts()
            .iter()
            .flat_map(|p| &p.measures)
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .collect()
    }

    fn beam_marks(score: &Score) -> String {
        all_elements(score)
            .into_iter()
            .filter_map(|e| match e {
                VoiceElement::Note(n) if !n.is_grace => Some(n),
                _ => None,
            })
            .map(|n| {
                assert!(n.no_auto_beam, "ABC decides beaming");
                if n.beams.iter().any(|b| b.beam_type == BeamValue::Begin) {
                    '['
                } else if n.beams.iter().any(|b| b.beam_type == BeamValue::End) {
                    ']'
                } else {
                    '.'
                }
            })
            .collect()
    }

    #[test]
    fn notes_written_together_are_beamed() {
        let s = parse("X:1\nL:1/8\nK:C\ncdef g2 a b|c\"G\"d!p!e z f\n");
        assert_eq!(beam_marks(&s), "[..]...[.].");
    }

    #[test]
    fn beams_survive_grace_notes() {
        let s = parse("X:1\nL:1/8\nK:C\nAB{c}CD\n");
        assert_eq!(beam_marks(&s), "[..]");
    }

    fn notes(score: &Score) -> Vec<Pitch> {
        all_elements(score)
            .into_iter()
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(n.pitch),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn test_header_metadata() {
        let s = parse("X:1\nT:Test Tune\nC:Anon\nM:4/4\nL:1/8\nK:C\nCDEF|\n");
        assert_eq!(s.metadata.title.as_deref(), Some("Test Tune"));
        assert_eq!(s.metadata.composer.as_deref(), Some("Anon"));
    }

    #[test]
    fn test_pitch_octave_convention() {
        let s = parse("X:1\nK:C\nC c C, c'\n");
        let midis: Vec<i32> = notes(&s).iter().map(|p| p.midi_number()).collect();
        assert_eq!(midis, vec![60, 72, 48, 84]);
    }

    #[test]
    fn test_accidentals() {
        let s = parse("X:1\nK:C\n^F _B =C ^^G __A\n");
        let ns = notes(&s);
        assert_eq!(ns[0].midi_number(), 66);
        assert_eq!(ns[1].midi_number(), 70);
        assert_eq!(ns[2].midi_number(), 60);
        assert_eq!(ns[3].midi_number(), 69);
        assert_eq!(ns[4].midi_number(), 67);
    }

    #[test]
    fn test_durations() {
        let s = parse("X:1\nL:1/8\nK:C\nC C2 C/2 C/ C3/2\n");
        let durs: Vec<Frac> = all_elements(&s)
            .into_iter()
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(n.duration.actual_duration()),
                _ => None,
            })
            .collect();
        assert_eq!(
            durs,
            vec![
                Frac::new(1, 8),
                Frac::new(1, 4),
                Frac::new(1, 16),
                Frac::new(1, 16),
                Frac::new(3, 16),
            ]
        );
    }

    #[test]
    fn test_default_unit_length_from_meter() {
        let s = parse("X:1\nM:2/4\nK:C\nC\n");
        let dur = all_elements(&s).into_iter().find_map(|e| match e {
            VoiceElement::Note(n) => Some(n.duration.actual_duration()),
            _ => None,
        });
        assert_eq!(dur, Some(Frac::new(1, 16)));
        let s2 = parse("X:1\nM:4/4\nK:C\nC\n");
        let dur2 = all_elements(&s2).into_iter().find_map(|e| match e {
            VoiceElement::Note(n) => Some(n.duration.actual_duration()),
            _ => None,
        });
        assert_eq!(dur2, Some(Frac::new(1, 8)));
    }

    #[test]
    fn test_key_signatures() {
        let cases = [
            ("C", 0, KeyMode::Major),
            ("G", 1, KeyMode::Major),
            ("D", 2, KeyMode::Major),
            ("F", -1, KeyMode::Major),
            ("Bb", -2, KeyMode::Major),
            ("Am", 0, KeyMode::Minor),
            ("Em", 1, KeyMode::Minor),
            ("Dm", -1, KeyMode::Minor),
            ("Ddor", 0, KeyMode::Dorian),
            ("Gmix", 0, KeyMode::Mixolydian),
        ];
        for (k, fifths, mode) in cases {
            let s = parse(&format!("X:1\nK:{k}\nC\n"));
            let ks = s.parts()[0].measures[0]
                .attributes
                .as_ref()
                .and_then(|a| a.key)
                .unwrap_or_else(|| panic!("no key for {k}"));
            assert_eq!(ks.fifths, fifths, "fifths for {k}");
            assert_eq!(ks.mode, mode, "mode for {k}");
        }
    }

    #[test]
    fn test_time_signature() {
        let s = parse("X:1\nM:6/8\nK:C\nC\n");
        let ts = s.parts()[0].measures[0]
            .attributes
            .as_ref()
            .and_then(|a| a.time.as_ref())
            .unwrap();
        assert_eq!(ts.beats, "6");
        assert_eq!(ts.beat_type, 8);
    }

    #[test]
    fn test_rests_and_chords() {
        let s = parse("X:1\nL:1/4\nK:C\nz [CEG] z2\n");
        let evs = all_elements(&s);
        let rests = evs
            .iter()
            .filter(|e| matches!(e, VoiceElement::Rest(r) if !r.is_spacer))
            .count();
        assert_eq!(rests, 2);
        let chord = evs.iter().find_map(|e| match e {
            VoiceElement::Chord(c) => Some(c.notes.len()),
            _ => None,
        });
        assert_eq!(chord, Some(3));
    }

    #[test]
    fn test_barlines_and_repeats() {
        let s = parse("X:1\nK:C\n|: CD | EF :|\n");
        let bars: Vec<BarlineType> = s.parts()[0]
            .measures
            .iter()
            .flat_map(|m| [&m.left_barline, &m.right_barline])
            .flatten()
            .map(|b| b.style)
            .collect();
        assert!(bars.contains(&BarlineType::RepeatForward));
        assert!(bars.contains(&BarlineType::RepeatBackward));
    }

    #[test]
    fn test_ties() {
        let s = parse("X:1\nK:C\nC-C\n");
        let first_has_tie = all_elements(&s).into_iter().any(|e| {
            matches!(e, VoiceElement::Note(n) if n.ties.iter().any(|t| t.tie_type == StartStop::Start))
        });
        assert!(first_has_tie);
    }

    #[test]
    fn test_no_key_errors() {
        assert!(AbcToIrAdapter::new()
            .convert_str("X:1\nT:no body\n")
            .is_err());
    }

    #[test]
    fn test_skips_unsupported_tokens() {
        let s = parse("X:1\nK:G\n\"G\"G2 !trill!A {ag}f (Bc)\n");
        assert!(notes(&s).len() >= 4);
    }

    fn voice_notes(score: &Score) -> Vec<Vec<i32>> {
        score
            .parts()
            .iter()
            .map(|p| {
                p.measures
                    .iter()
                    .flat_map(|m| &m.voices)
                    .flat_map(|v| &v.elements)
                    .filter_map(|e| match e {
                        VoiceElement::Note(n) => Some(n.pitch.midi_number()),
                        _ => None,
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn test_multivoice_two_voices() {
        let s = parse("X:1\nM:4/4\nL:1/4\nK:C\nV:1\nC D E F|\nV:2\nC, D, E, F,|\n");
        let vs = voice_notes(&s);
        assert_eq!(vs.len(), 2);
        assert_eq!(vs[0], vec![60, 62, 64, 65]);
        assert_eq!(vs[1], vec![48, 50, 52, 53]);
    }

    #[test]
    fn test_multivoice_interleaved_blocks() {
        let s = parse("X:1\nK:C\nV:1\nCD|\nV:2\nE,F,|\nV:1\nGA|\nV:2\nB,c,|\n");
        let vs = voice_notes(&s);
        assert_eq!(vs.len(), 2);
        assert_eq!(vs[0], vec![60, 62, 67, 69]);
        assert_eq!(vs[1], vec![52, 53, 59, 60]);
    }

    #[test]
    fn test_multivoice_names_become_part_names() {
        let s = parse("X:1\nK:C\nV:1 name=\"Soprano\"\nV:2 name=\"Bass\"\nV:1\nC|\nV:2\nC,|\n");
        let names: Vec<&str> = s.parts().iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["Soprano", "Bass"]);
    }

    #[test]
    fn test_multivoice_inline_marker() {
        let s = parse("X:1\nK:C\n[V:1] CD|\n[V:2] E,F,|\n");
        let vs = voice_notes(&s);
        assert_eq!(vs.len(), 2);
        assert_eq!(vs[0], vec![60, 62]);
        assert_eq!(vs[1], vec![52, 53]);
    }

    #[test]
    fn test_header_tempo_uses_resolved_default_unit() {
        // M:2/4 (< 0.75) makes default L:1/16, so Q:120 means 1/16=120.
        let s = parse("X:1\nM:2/4\nQ:120\nK:C\nCDEF|\n");
        let tempo = s.parts()[0].measures[0]
            .directions
            .iter()
            .find_map(|d| d.tempo.as_ref())
            .expect("tempo");
        assert_eq!(tempo.beat_unit, Some(NoteType::Sixteenth));
        assert_eq!(tempo.per_minute, Some(120.0));
    }
}

#[cfg(test)]
mod boundary_tests {
    use super::*;

    #[test]
    fn malformed_duration_and_fractions_do_not_panic() {
        let adapter = AbcToIrAdapter::new();
        let long_digits = "9".repeat(30);
        let _ = adapter.convert_str(&format!("X:1\nK:C\nC{long_digits}|\n"));
        let _ = adapter.convert_str(&format!("X:1\nK:C\nC/{long_digits}|\n"));
        let slashes = "/".repeat(80);
        let _ = adapter.convert_str(&format!("X:1\nK:C\nC{slashes}|\n"));
        let _ = adapter.convert_str("X:1\nL:1/999999999999999999\nK:C\nC2|\n");
        let _ = adapter.convert_str("X:1\nQ:1/999999999999999 1/999999999999998=120\nK:C\nC|\n");
        let broken = "> ".repeat(60);
        let _ = adapter.convert_str(&format!("X:1\nK:C\nC {broken} D|\n"));
    }
}
