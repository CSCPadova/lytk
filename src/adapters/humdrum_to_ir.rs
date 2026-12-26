//! Humdrum (`**kern`) → IR adapter.
//!
//! Parses a Humdrum file's `**kern` spines directly into an IR [`Score`] via
//! [`Timeline`](crate::ir::timeline::Timeline). Each kern spine becomes one
//! Part (spines are ordered low→high in kern, so they are reversed into
//! top-down part order). Supported subset: pitches (letter runs + `#`/`-`/`n`
//! accidentals), recip durations including dots, longa/maxima and rational
//! `N%M` values, rests, chords, ties (`[` `_` `]`), slurs, beams (`L`/`J`),
//! grace notes (`q`/`Q`), fermatas, barlines (incl. repeats), `**text`/`**silbe`
//! lyrics, and tandem interpretations `*clef…`, `*k[…]`, `*X:` (mode), `*M n/d`,
//! `*MM n`, `*ITrd…`, `*I"…`.
//!
//! Not supported (clear error, no silent loss): spine rearrangement
//! (`*^`, `*v`, `*x`).

use std::collections::HashMap;
use std::path::Path;

use crate::ir::articulation::{
    Articulation, ArticulationType, BeamEvent, BeamValue, Fermata, FermataShape, LyricSyllable,
    Placement, SlurEvent, StartStop, SyllabicType, TieEvent,
};
use crate::ir::direction::{Barline, BarlineType, Direction, RepeatDirection, TempoDirection};
use crate::ir::duration::{Duration, Frac, NoteType};
use crate::ir::measure::{Clef, ClefSign, KeyMode, KeySignature, TimeSignature};
use crate::ir::note::{Chord, Note, Rest, VoiceElement};
use crate::ir::pitch::{Alter, Pitch, PitchStep};
use crate::ir::score::{Score, ScoreMetadata};
use crate::ir::timeline::{assemble_staves, Event, Timeline};

use super::{AdapterError, Result, ToIrAdapter};

/// Adapter that reads Humdrum `**kern`.
#[derive(Default)]
pub struct HumdrumToIrAdapter;

impl HumdrumToIrAdapter {
    pub fn new() -> Self {
        Self
    }
}

impl ToIrAdapter for HumdrumToIrAdapter {
    fn convert_file(&self, path: &Path) -> Result<Score> {
        // Older kern corpora (e.g. Palestrina) are Latin-1.
        let text = super::decode_text_bytes(std::fs::read(path)?);
        self.convert_str(&text)
    }

    fn convert_str(&self, text: &str) -> Result<Score> {
        let score = parse_kern(text)?;
        super::check_score_length(&score)?;
        Ok(score)
    }
}

// ---------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------

/// One kern spine being accumulated into a positioned [`Timeline`].
struct Spine {
    name: Option<String>,
    tl: Timeline,
    pos: Frac,
    /// Beams open (`L` opens one level, `J` closes one).
    beams: usize,
    /// Whether any event or element was pushed.
    has_content: bool,
    /// First declared bar length on this spine.
    first_bar_len: Option<Frac>,
}

impl Spine {
    fn new() -> Self {
        Self {
            name: None,
            tl: Timeline::default(),
            pos: Frac::from_integer(0),
            beams: 0,
            has_content: false,
            first_bar_len: None,
        }
    }

    fn push_event(&mut self, ev: Event) {
        self.tl.add(self.pos, ev);
        self.has_content = true;
    }

    fn push_element(&mut self, elem: VoiceElement) {
        let len = elem.metric_duration();
        self.tl.lanes.entry(1).or_default().push((self.pos, elem));
        self.pos += len;
        self.has_content = true;
    }

    fn last_lead_note_mut(&mut self) -> Option<&mut Note> {
        let last = self.tl.lanes.get_mut(&1)?.last_mut()?;
        match &mut last.1 {
            VoiceElement::Note(n) => Some(n),
            VoiceElement::Chord(c) => c.notes.first_mut(),
            VoiceElement::Rest(_) => None,
        }
    }
}

fn parse_kern(text: &str) -> Result<Score> {
    let mut metadata = ScoreMetadata::default();
    let mut spines: Vec<Option<Spine>> = Vec::new();
    let mut started = false;
    let mut lead: Vec<Frac> = Vec::new();
    let mut saw_barline = false;
    let mut beamed = false;
    // `**text`/`**silbe` columns: (kern column on their left, verse).
    let mut text_spines: Vec<Option<(usize, u8)>> = Vec::new();

    for raw in text.lines() {
        let line = raw.trim_end();
        if line.is_empty() {
            continue;
        }
        // Reference records and global comments.
        if let Some(rest) = line.strip_prefix("!!!") {
            if let Some((key, value)) = rest.split_once(':') {
                let value = value.trim().to_string();
                match key.split('@').next().unwrap_or("") {
                    "COM" if metadata.composer.is_none() => metadata.composer = Some(value),
                    "OTL" if metadata.title.is_none() => metadata.title = Some(value),
                    _ => {}
                }
            }
            continue;
        }
        if line.starts_with("!!") {
            continue;
        }

        let tokens: Vec<&str> = line.split('\t').collect();

        if tokens.first().is_some_and(|t| t.starts_with('!')) {
            continue;
        }

        // Interpretation row.
        if tokens.first().is_some_and(|t| t.starts_with('*')) {
            if !started {
                if tokens.iter().any(|t| t.starts_with("**")) {
                    let mut verses: HashMap<usize, u8> = HashMap::new();
                    for (i, t) in tokens.iter().enumerate() {
                        let kern = tokens[..i].iter().rposition(|k| *k == "**kern");
                        text_spines.push(match (*t, kern) {
                            ("**text" | "**silbe", Some(k)) => {
                                let v = verses.entry(k).or_insert(0);
                                *v = v.saturating_add(1);
                                Some((k, *v))
                            }
                            _ => None,
                        });
                    }
                    for t in &tokens {
                        spines.push(if *t == "**kern" {
                            Some(Spine::new())
                        } else {
                            None
                        });
                    }
                    started = true;
                    continue;
                }
                continue;
            }
            for (i, t) in tokens.iter().enumerate() {
                if matches!(*t, "*^" | "*v" | "*x") {
                    return Err(AdapterError::Parse(
                        "Humdrum spine rearrangement (*^/*v/*x) is not supported yet".into(),
                    ));
                }
                let Some(Some(spine)) = spines.get_mut(i) else {
                    continue;
                };
                parse_interpretation(t, spine);
            }
            continue;
        }

        if !started {
            continue;
        }

        // Barline row.
        if tokens.first().is_some_and(|t| t.starts_with('=')) {
            saw_barline = true;
            let bar = parse_barline(tokens[0]);
            let restart = (bar.repeat_direction == Some(RepeatDirection::Backward)
                && tokens[0].contains("|:"))
            .then(|| Barline {
                style: BarlineType::RepeatForward,
                repeat_direction: Some(RepeatDirection::Forward),
                ..Default::default()
            });
            for spine in spines.iter_mut().flatten() {
                spine.tl.add_barline(spine.pos, &bar);
                if let Some(ref r) = restart {
                    spine.tl.add_barline(spine.pos, r);
                }
                spine.has_content = true;
            }
            continue;
        }

        // Data row.
        if lead.len() < spines.len() {
            lead.resize(spines.len(), Frac::from_integer(0));
        }
        for (i, t) in tokens.iter().enumerate() {
            let Some(Some(spine)) = spines.get_mut(i) else {
                continue;
            };
            if *t == "." || t.is_empty() {
                continue;
            }
            if let Some(mut elem) = parse_data_token(t) {
                if !saw_barline {
                    lead[i] += elem.metric_duration();
                }
                // Beams: count `L`/`J` across the token (chords may place them
                // on the first or last subtoken).
                let (opens, closes) = (
                    t.split_whitespace()
                        .map(|s| s.matches('L').count())
                        .max()
                        .unwrap_or(0),
                    t.split_whitespace()
                        .map(|s| s.matches('J').count())
                        .max()
                        .unwrap_or(0),
                );
                beamed |= opens + closes > 0;
                let before = spine.beams;
                spine.beams = (before + opens).saturating_sub(closes);
                if let Some(lead_note) = match &mut elem {
                    VoiceElement::Note(n) => Some(n.as_mut()),
                    VoiceElement::Chord(c) => c.notes.first_mut(),
                    VoiceElement::Rest(_) => None,
                } {
                    if before == 0 && opens > 0 {
                        lead_note.beams.push(BeamEvent {
                            beam_type: BeamValue::Begin,
                            number: 1,
                        });
                    }
                    if before > 0 && spine.beams == 0 {
                        lead_note.beams.push(BeamEvent {
                            beam_type: BeamValue::End,
                            number: 1,
                        });
                    }
                }
                spine.push_element(elem);
            }
        }
        // Syllables on the notes their kern spine has on this row.
        for (i, t) in tokens.iter().enumerate() {
            let Some(Some((k, verse))) = text_spines.get(i) else {
                continue;
            };
            if *t == "." || t.is_empty() || tokens.get(*k).is_none_or(|n| *n == ".") {
                continue;
            }
            let Some(Some(spine)) = spines.get_mut(*k) else {
                continue;
            };
            if let Some(lead_note) = spine.last_lead_note_mut() {
                lead_note.lyrics.push(text_syllable(t, *verse));
            }
        }
    }

    // A file that beams decides every note's beaming.
    if beamed {
        for spine in spines.iter_mut().flatten() {
            for elems in spine.tl.lanes.values_mut() {
                for (_, e) in elems {
                    match e {
                        VoiceElement::Note(n) => n.no_auto_beam = true,
                        VoiceElement::Chord(c) => {
                            if let Some(n) = c.notes.first_mut() {
                                n.no_auto_beam = true;
                            }
                        }
                        VoiceElement::Rest(_) => {}
                    }
                }
            }
        }
    }

    // Anacrusis: content before the first barline shorter than a full bar.
    if saw_barline {
        let bar_len = spines.iter().flatten().find_map(|s| s.first_bar_len);
        let lead_dur = lead
            .into_iter()
            .max()
            .unwrap_or_else(|| Frac::from_integer(0));
        if let Some(bl) = bar_len {
            if lead_dur > Frac::from_integer(0) && lead_dur < bl {
                metadata.partial_duration = Some(Duration::new(lead_dur));
            }
        }
    }

    let mut staves: Vec<(Option<String>, Timeline)> = spines
        .into_iter()
        .flatten()
        .filter(|s| s.has_content)
        .map(|s| (s.name, s.tl))
        .collect();
    if staves.is_empty() {
        return Err(AdapterError::Parse(
            "no **kern spine found in Humdrum input".into(),
        ));
    }
    // Kern orders spines low→high (bass leftmost); scores read top-down.
    staves.reverse();

    Ok(assemble_staves(staves, metadata))
}

/// Apply a tandem interpretation token to a spine.
fn parse_interpretation(t: &str, spine: &mut Spine) {
    if let Some(name) = t.strip_prefix("*I\"") {
        spine.name = Some(name.trim().to_string());
    } else if let Some(tr) = t.strip_prefix("*ITrd") {
        let parsed = tr.split_once('c').and_then(|(d, c)| {
            let d: i32 = d.parse().ok()?;
            let c: i32 = c.parse().ok()?;
            let o = d / 7;
            Some(crate::ir::measure::Transpose {
                diatonic: i8::try_from(d - 7 * o).ok()?,
                chromatic: i8::try_from(c - 12 * o).ok()?,
                octave_change: i8::try_from(o).ok()?,
            })
        });
        if let Some(tr) = parsed {
            spine.push_event(Event::Transpose(tr));
        }
    } else if let Some(clef) = t.strip_prefix("*clef") {
        if let Some(c) = parse_clef(clef) {
            spine.push_event(Event::Clef(1, c));
        }
    } else if let Some(inner) = t.strip_prefix("*k[").and_then(|r| r.strip_suffix(']')) {
        spine.push_event(Event::Key(KeySignature {
            fifths: key_sig_fifths(inner),
            mode: KeyMode::Major,
        }));
    } else if let Some(meter) = t.strip_prefix("*M") {
        if let Some(bpm) = meter
            .strip_prefix('M')
            .and_then(|n| n.parse::<f64>().ok())
            .filter(|b| b.is_finite() && *b > 0.0)
        {
            spine.push_event(Event::direction(Direction {
                tempo: Some(TempoDirection {
                    text: None,
                    beat_unit: Some(NoteType::Quarter),
                    per_minute: Some(bpm),
                    dots: 0,
                    placement: Placement::Above,
                }),
                ..Direction::default()
            }));
        } else if let Some((n, d)) = meter.split_once('/') {
            if let (false, Ok(dv)) = (n.is_empty(), d.parse::<u8>()) {
                if dv > 0 {
                    let ts = TimeSignature {
                        beats: n.to_string(),
                        beat_type: dv,
                        symbol: None,
                    };
                    if spine.first_bar_len.is_none() {
                        spine.first_bar_len = Some(ts.beats_fraction());
                    }
                    spine.push_event(Event::Time(ts));
                }
            }
        }
    } else if t.len() > 2 && t.ends_with(':') {
        let tonic = &t[1..t.len() - 1];
        let minor = tonic.chars().next().is_some_and(|c| c.is_ascii_lowercase());
        if let Some((_, Event::Key(k))) = spine
            .tl
            .events
            .iter_mut()
            .rev()
            .find(|(_, e)| matches!(e, Event::Key(_)))
        {
            k.mode = if minor {
                KeyMode::Minor
            } else {
                KeyMode::Major
            };
        }
    }
}

/// `G2`, `F4`, `C3`, `Gv2` (octave down), `G^2` (octave up).
fn parse_clef(s: &str) -> Option<Clef> {
    let mut chars = s.chars();
    let sign = match chars.next()? {
        'G' => ClefSign::G,
        'F' => ClefSign::F,
        'C' => ClefSign::C,
        'X' => ClefSign::Percussion,
        _ => return None,
    };
    let rest: String = chars.collect();
    let octave_change = if rest.contains('v') {
        -1
    } else if rest.contains('^') {
        1
    } else {
        0
    };
    let line: u8 = rest
        .trim_matches(|c| c == 'v' || c == '^')
        .parse()
        .unwrap_or(match sign {
            ClefSign::G => 2,
            ClefSign::F => 4,
            _ => 3,
        });
    Some(Clef {
        sign,
        line,
        octave_change,
    })
}

/// `f#c#` → 2, `b-e-` → -2, `` → 0.
fn key_sig_fifths(inner: &str) -> i8 {
    let sharps = inner.matches('#').count().min(7) as i8;
    let flats = inner.matches('-').count().min(7) as i8;
    if flats > 0 {
        -flats
    } else {
        sharps
    }
}

fn parse_barline(t: &str) -> Barline {
    let (style, repeat) = if t.contains(":|") {
        (BarlineType::RepeatBackward, Some(RepeatDirection::Backward))
    } else if t.contains("|:") {
        (BarlineType::RepeatForward, Some(RepeatDirection::Forward))
    } else if t.starts_with("==") {
        (BarlineType::Final, None)
    } else if t.contains("||") {
        (BarlineType::Double, None)
    } else {
        (BarlineType::Regular, None)
    };
    Barline {
        style,
        repeat_direction: repeat,
        ..Default::default()
    }
}

struct TokenFlags {
    tie_start: bool,
    tie_stop: bool,
    slur_start: bool,
    slur_stop: bool,
    fermata: bool,
    grace: Option<bool>,
    hidden: bool,
    articulations: Vec<ArticulationType>,
}

fn text_syllable(token: &str, verse: u8) -> LyricSyllable {
    let (continues, rest) = match token.strip_prefix('-') {
        Some(r) if !r.is_empty() => (true, r),
        _ => (false, token),
    };
    let (text, goes_on) = match rest.strip_suffix('-') {
        Some(t) if !t.is_empty() => (t, true),
        _ => (rest, false),
    };
    LyricSyllable {
        text: text.to_string(),
        syllabic: match (continues, goes_on) {
            (false, false) => SyllabicType::Single,
            (false, true) => SyllabicType::Begin,
            (true, true) => SyllabicType::Middle,
            (true, false) => SyllabicType::End,
        },
        number: verse,
        ..LyricSyllable::default()
    }
}

fn build_note(pitch: Pitch, dur: Duration, flags: &TokenFlags, grace: Option<bool>) -> Note {
    let mut n = Note::new(pitch, dur);
    if let Some(slash) = grace {
        n.is_grace = true;
        n.grace_slash = slash;
    }
    if flags.tie_stop {
        n.ties.push(TieEvent {
            tie_type: StartStop::Stop,
        });
    }
    if flags.tie_start {
        n.ties.push(TieEvent {
            tie_type: StartStop::Start,
        });
    }
    if flags.slur_start {
        n.slurs.push(SlurEvent {
            slur_type: StartStop::Start,
            number: 1,
            placement: Placement::Unspecified,
        });
    }
    if flags.slur_stop {
        n.slurs.push(SlurEvent {
            slur_type: StartStop::Stop,
            number: 1,
            placement: Placement::Unspecified,
        });
    }
    for name in &flags.articulations {
        n.articulations.push(Articulation {
            name: name.clone(),
            placement: Placement::Unspecified,
        });
    }
    if flags.fermata {
        n.fermata = Some(Fermata {
            shape: FermataShape::Normal,
            inverted: false,
        });
    }
    n
}

fn parse_data_token(token: &str) -> Option<VoiceElement> {
    let subtokens: Vec<&str> = token.split_whitespace().collect();
    if subtokens.is_empty() {
        return None;
    }

    let mut notes: Vec<(Pitch, Duration, TokenFlags)> = Vec::new();
    let mut rest: Option<(Duration, bool)> = None;
    for sub in &subtokens {
        let (dur, flags, body) = split_subtoken(sub);
        if body.contains('r') {
            rest = Some((dur, flags.hidden));
            continue;
        }
        let pitch = parse_kern_pitch(&body)?;
        notes.push((pitch, dur, flags));
    }

    if notes.is_empty() {
        let (duration, hidden) = rest?;
        let mut r = Rest::new(duration);
        r.is_spacer = hidden;
        return Some(VoiceElement::Rest(r));
    }

    let grace = notes[0].2.grace;
    if notes.len() == 1 {
        let (pitch, duration, flags) = notes.into_iter().next().unwrap();
        Some(VoiceElement::Note(Box::new(build_note(
            pitch, duration, &flags, grace,
        ))))
    } else {
        let duration = notes[0].1.clone();
        let chord_notes: Vec<Note> = notes
            .into_iter()
            .map(|(p, _, f)| build_note(p, duration.clone(), &f, grace))
            .collect();
        Some(VoiceElement::Chord(Chord::new(duration, chord_notes)))
    }
}

fn split_subtoken(sub: &str) -> (Duration, TokenFlags, String) {
    let mut flags = TokenFlags {
        tie_start: false,
        tie_stop: false,
        slur_start: false,
        slur_stop: false,
        fermata: false,
        grace: None,
        hidden: false,
        articulations: Vec::new(),
    };
    let mut digits = String::new();
    let mut dots = 0u8;
    let mut rational: Option<(String, String)> = None;
    let mut body = String::new();

    for c in sub.chars() {
        match c {
            '[' => flags.tie_start = true,
            ']' => flags.tie_stop = true,
            '_' => {
                flags.tie_start = true;
                flags.tie_stop = true;
            }
            '(' => flags.slur_start = true,
            ')' => flags.slur_stop = true,
            ';' => flags.fermata = true,
            'q' => flags.grace = Some(true),
            'Q' => flags.grace = Some(false),
            'y' => flags.hidden = true,
            '\'' => flags.articulations.push(ArticulationType::Staccato),
            '`' => flags.articulations.push(ArticulationType::Staccatissimo),
            '~' => flags.articulations.push(ArticulationType::Tenuto),
            '^' => match flags.articulations.last_mut() {
                Some(a) if *a == ArticulationType::Accent => *a = ArticulationType::StrongAccent,
                _ => flags.articulations.push(ArticulationType::Accent),
            },
            '0'..='9' => {
                if let Some((_, den)) = &mut rational {
                    den.push(c);
                } else {
                    digits.push(c);
                }
            }
            '%' => rational = Some((std::mem::take(&mut digits), String::new())),
            '.' => dots = dots.saturating_add(1),
            'a'..='g' | 'A'..='G' | '#' | '-' | 'n' | 'r' => body.push(c),
            _ => {}
        }
    }

    // Recip value X → duration 1/X whole notes. `0` = breve, `00` = longa, `000` = maxima.
    // ponytail: cap recip parts at 4 digits; kern never needs more.
    let dur = if let Some((num, den)) = rational {
        let n: i64 = num
            .get(..4.min(num.len()))
            .unwrap_or("1")
            .parse()
            .unwrap_or(1);
        let d: i64 = den
            .get(..4.min(den.len()))
            .unwrap_or("1")
            .parse()
            .unwrap_or(1);
        duration_from_recip(Frac::new(n.max(1), d.max(1)), dots)
    } else if digits.is_empty() {
        duration_from_recip(Frac::from_integer(8), dots)
    } else if digits == "000" {
        let mut d = Duration::new(Frac::from_integer(8));
        d.dots = dots;
        d
    } else if digits == "00" {
        let mut d = Duration::new(Frac::from_integer(4));
        d.dots = dots;
        d
    } else {
        let n: i64 = digits.get(..4).unwrap_or(&digits).parse().unwrap_or(4);
        if n == 0 {
            let mut d = Duration::new(Frac::from_integer(2));
            d.dots = dots;
            d
        } else {
            duration_from_recip(Frac::from_integer(n), dots)
        }
    };

    (dur, flags, body)
}

fn duration_from_recip(recip: Frac, dots: u8) -> Duration {
    let mut dur = Duration::new(Frac::new(*recip.denom(), *recip.numer()));
    dur.dots = dots;
    let base = dur.base;
    if *base.numer() == 1 {
        let n = *base.denom();
        if n > 0 && (n as u64).count_ones() != 1 {
            let p2 = 1i64 << (63 - n.leading_zeros());
            let ratio = Frac::new(n, p2);
            let (actual, normal) = (*ratio.numer(), *ratio.denom());
            if (1..=u8::MAX as i64).contains(&actual) && (1..=u8::MAX as i64).contains(&normal) {
                dur.base = Frac::new(1, p2);
                dur.tuplet_actual = actual as u8;
                dur.tuplet_normal = normal as u8;
            }
        }
    }
    dur
}

fn parse_kern_pitch(body: &str) -> Option<Pitch> {
    let letters: Vec<char> = body
        .chars()
        .filter(|c| c.is_ascii_alphabetic() && *c != 'n' && *c != 'r')
        .collect();
    let first = *letters.first()?;
    if !letters.iter().all(|c| *c == first) {
        return None;
    }
    let step = PitchStep::from_name(&first.to_ascii_uppercase().to_string())?;
    let count = letters.len() as i32;
    let octave = if first.is_ascii_lowercase() {
        3 + count
    } else {
        4 - count
    };
    let sharps = body.matches('#').count() as i32;
    let flats = body.matches('-').count() as i32;
    Some(Pitch::with_alter(
        step,
        Alter::from_integer(sharps - flats),
        octave,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Score {
        HumdrumToIrAdapter::new().convert_str(text).unwrap()
    }

    fn notes_of(score: &Score) -> Vec<(PitchStep, i32, i32)> {
        score
            .parts()
            .iter()
            .flat_map(|p| &p.measures)
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .flat_map(|e| e.notes())
            .map(|n| (n.pitch.step, n.pitch.alter.to_integer(), n.pitch.octave))
            .collect()
    }

    #[test]
    fn pitches_octaves_accidentals() {
        let score = parse("**kern\n4c\n4cc\n4C\n4CC\n4f#\n4B-\n*-\n");
        assert_eq!(
            notes_of(&score),
            vec![
                (PitchStep::C, 0, 4),
                (PitchStep::C, 0, 5),
                (PitchStep::C, 0, 3),
                (PitchStep::C, 0, 2),
                (PitchStep::F, 1, 4),
                (PitchStep::B, -1, 3),
            ]
        );
    }

    #[test]
    fn durations_dots_and_triplets() {
        let score = parse("**kern\n2.d\n12e\n3%2f\n*-\n");
        let durs: Vec<Duration> = score.parts()[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(n.duration.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(durs[0].base, Frac::new(1, 2));
        assert_eq!(durs[0].dots, 1);
        assert_eq!(durs[1].base, Frac::new(1, 8));
        assert_eq!((durs[1].tuplet_actual, durs[1].tuplet_normal), (3, 2));
        // 3%2 = 2/3 whole note (may be tied across a barline, total is 2/3).
        let f_total: Frac = durs[2..].iter().map(|d| d.actual_duration()).sum();
        assert_eq!(f_total, Frac::new(2, 3));
    }

    #[test]
    fn longa_and_maxima_durations() {
        let score = parse("**kern\n00c\n000d\n*-\n");
        let parts = score.parts();
        let elems: Vec<&Note> = parts[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .flat_map(|e| e.notes())
            .collect();
        let c_total: Frac = elems
            .iter()
            .filter(|n| n.pitch.step == PitchStep::C)
            .map(|n| n.duration.actual_duration())
            .sum();
        let d_total: Frac = elems
            .iter()
            .filter(|n| n.pitch.step == PitchStep::D)
            .map(|n| n.duration.actual_duration())
            .sum();
        assert_eq!(c_total, Frac::from_integer(4));
        assert_eq!(d_total, Frac::from_integer(8));
    }

    #[test]
    fn chords_rests_and_ties() {
        let score = parse("**kern\n4c 4e 4g\n4r\n[2d\n2d]\n*-\n");
        let elems: Vec<_> = score.parts()[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .collect();
        assert!(matches!(elems[0], VoiceElement::Chord(c) if c.notes.len() == 3));
        assert!(matches!(elems[1], VoiceElement::Rest(_)));
    }

    #[test]
    fn spines_become_parts_top_down() {
        let score = parse("**kern\t**kern\n*I\"Bass\t*I\"Soprano\n4C\t4g\n*-\t*-\n");
        let parts = score.parts();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].name, "Soprano", "rightmost spine is the top part");
        assert_eq!(parts[1].name, "Bass");
    }

    #[test]
    fn interpretations_key_meter_clef_metadata() {
        let score = parse(
            "!!!COM: Bach, Johann Sebastian\n!!!OTL: Test\n**kern\n*clefG2\n*k[f#]\n*G:\n*M3/4\n4g\n*-\n",
        );
        assert_eq!(
            score.metadata.composer.as_deref(),
            Some("Bach, Johann Sebastian")
        );
        assert_eq!(score.metadata.title.as_deref(), Some("Test"));
        let attrs = score.parts()[0].measures[0].attributes.as_ref().unwrap();
        assert_eq!(attrs.key.unwrap().fifths, 1);
        assert_eq!(attrs.time.as_ref().unwrap().beats, "3");
        assert_eq!(attrs.time.as_ref().unwrap().beat_type, 4);
    }

    #[test]
    fn spine_split_is_a_clear_error() {
        let err = HumdrumToIrAdapter::new()
            .convert_str("**kern\n*^\n4c\t4e\n*v\t*v\n*-\n")
            .unwrap_err();
        assert!(err.to_string().contains("spine"), "{err}");
    }

    #[test]
    fn malformed_input_does_not_panic() {
        let a = HumdrumToIrAdapter::new();
        let dashes = format!("**kern\n*k[{}]\n4c\n*-\n", "-".repeat(130));
        for bad in [
            "",
            "**kern\n",
            "**kern\n999999999999999999999c\n*-\n",
            "**kern\n4c 4x zz\n*-\n",
            "**kern\n0%0q\n*-\n",
            "**kern\n*M4/0\n*MMNaN\n*MM-10\n4c\n*-\n",
            "!!!COM\n**kern\n=\n*-\n",
            dashes.as_str(),
        ] {
            let _ = a.convert_str(bad);
        }
    }
}
