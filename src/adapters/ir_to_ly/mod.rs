//! IR -> LilyPond emitter.
//!
//! Converts an IR [`Score`] into LilyPond source text.
//!
//! # Reference
//! Ported from the Python prototype `lytk-py/converters/ir_to_ly.py` and
//! helper functions in `lytk-py/converters/ly_emitter.py`.

mod emit;
mod helpers;
mod lyrics;
mod maps;
mod music_emit;
mod parts;
#[cfg(test)]
mod tests;

use std::collections::HashMap;

use crate::ir::duration::Frac;
use crate::ir::language::{PitchLanguage, PitchMode};
use crate::ir::music::MusicDocument;
use crate::ir::note::VoiceElement;
use crate::ir::score::{PartGroup, Score, ScoreChild};
use crate::ir::voice::Voice;
use crate::ir::Part;

use super::{FromIrAdapter, Result};

use helpers::{part_var_name, roman};
use lyrics::{emit_lyrics_refs, emit_lyrics_variable, part_has_lyrics};
use parts::{emit_figured_bass_variable, emit_harmony_variable, emit_part_variable};

// ---------------------------------------------------------------------------
// Adapter
// ---------------------------------------------------------------------------

/// IR -> LilyPond adapter.
///
/// Converts a [`Score`] into LilyPond source text.
///
/// # Example
/// ```ignore
/// use lytk::adapters::ir_to_ly::IrToLyAdapter;
/// use lytk::adapters::FromIrAdapter;
///
/// let adapter = IrToLyAdapter::new();
/// let ly_text = adapter.convert(&score)?;
/// ```
pub struct IrToLyAdapter {
    language: PitchLanguage,
    mode: PitchMode,
    version: String,
}

impl IrToLyAdapter {
    pub fn new() -> Self {
        Self {
            language: PitchLanguage::Nederlands,
            mode: PitchMode::Absolute,
            version: "2.24.0".to_string(),
        }
    }

    /// Set the pitch language.
    pub fn with_language(mut self, lang: PitchLanguage) -> Self {
        self.language = lang;
        self
    }

    /// Set the pitch mode (absolute / relative).
    pub fn with_mode(mut self, mode: PitchMode) -> Self {
        self.mode = mode;
        self
    }

    /// Set the LilyPond version string.
    pub fn with_version(mut self, version: &str) -> Self {
        self.version = version.to_string();
        self
    }
}

impl Default for IrToLyAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl FromIrAdapter for IrToLyAdapter {
    fn convert(&self, score: &Score) -> Result<String> {
        // A note's marks are written on it (`c4\\f`).
        let sunk = crate::ir::marks::sunk(score);
        let score: &Score = &sunk;
        // Resolve language: prefer score metadata, fall back to adapter config
        let lang = score.metadata.pitch_language.unwrap_or(self.language);
        let mode = score.metadata.pitch_mode;

        let mut lines: Vec<String> = Vec::new();

        // Preamble
        emit_preamble(score, &self.version, lang, &mut lines);

        // Part variables
        let meters = bar_meters(score);
        for part in score.parts() {
            // Relative octave threading only round-trips reliably for a
            // single-staff, single-voice part: a multi-staff (piano) part and a
            // multi-voice `<< \\ >>` part each resolve octaves from references
            // this linear emitter doesn't track the way LilyPond's `\relative`
            // does, which previously octave-shifted whole staves/voices on
            // re-parse. For those, emit unambiguous absolute octaves — matching
            // the always-absolute Music/CLI emit path. Simple parts keep the
            // tidy `\relative` form.
            let part_mode = if mode == PitchMode::Relative && relative_is_reliable(part) {
                PitchMode::Relative
            } else {
                PitchMode::Absolute
            };
            emit_part_variable(
                part,
                lang,
                part_mode,
                score.metadata.partial_duration.as_ref(),
                &meters,
                &mut lines,
            );
            emit_harmony_variable(part, lang, &mut lines);
            emit_figured_bass_variable(part, &mut lines);
            emit_lyrics_variable(part, lang, &mut lines);
        }

        // Score block
        emit_score_block(score, &mut lines);

        lines.push(String::new()); // trailing newline
        Ok(lines.join("\n"))
    }
}

impl super::FromMusicAdapter for IrToLyAdapter {
    fn convert_music(&self, doc: &MusicDocument) -> Result<String> {
        let lang = doc.metadata.pitch_language.unwrap_or(self.language);
        let mode = doc.metadata.pitch_mode;
        Ok(music_emit::emit_music_document(
            doc,
            &self.version,
            lang,
            mode,
        ))
    }
}

// ---------------------------------------------------------------------------
// Emission helpers
// ---------------------------------------------------------------------------

fn emit_preamble(score: &Score, version: &str, lang: PitchLanguage, lines: &mut Vec<String>) {
    lines.push(format!("\\version \"{version}\""));
    lines.push(format!("\\language \"{}\"", lang.as_str()));
    lines.push(String::new());

    lines.extend(helpers::header_block(&score.metadata));

    // Paper block / page layout
    emit_paper(score, lines);
}

fn emit_paper(score: &Score, lines: &mut Vec<String>) {
    let layout = match &score.page_layout {
        Some(l) => l,
        None => return,
    };

    if let Some(size) = layout.staff_size {
        lines.push(format!("#(set-global-staff-size {size:.1})"));
        lines.push(String::new());
    }

    let mut paper_lines: Vec<String> = Vec::new();
    if let Some(h) = layout.page_height {
        paper_lines.push(format!("  page-height = {h:.2}\\cm"));
    }
    if let Some(w) = layout.page_width {
        paper_lines.push(format!("  page-width = {w:.2}\\cm"));
    }
    if let Some(v) = layout.left_margin {
        paper_lines.push(format!("  left-margin = {v:.2}\\cm"));
    }
    if let Some(v) = layout.right_margin {
        paper_lines.push(format!("  right-margin = {v:.2}\\cm"));
    }
    if let Some(v) = layout.top_margin {
        paper_lines.push(format!("  top-margin = {v:.2}\\cm"));
    }
    if let Some(v) = layout.bottom_margin {
        paper_lines.push(format!("  bottom-margin = {v:.2}\\cm"));
    }
    if let Some(v) = layout.system_distance {
        paper_lines.push(format!("  system-system-spacing.basic-distance = #{v:.1}"));
    }
    if let Some(v) = layout.top_system_distance {
        paper_lines.push(format!("  top-system-spacing.basic-distance = #{v:.1}"));
    }

    if !paper_lines.is_empty() {
        lines.push("\\paper {".to_string());
        lines.extend(paper_lines);
        lines.push("}".to_string());
        lines.push(String::new());
    }
}

fn emit_score_block(score: &Score, lines: &mut Vec<String>) {
    lines.push("\\score {".to_string());
    lines.push("  <<".to_string());

    // Group parts by whether they appear in a PartGroup
    let mut emitted_ids: std::collections::HashSet<String> = std::collections::HashSet::new();

    for child in &score.children {
        match child {
            ScoreChild::PartGroup(group) => {
                emit_part_group_ref(group, 4, lines, &mut emitted_ids);
            }
            ScoreChild::Part(part) => {
                if emitted_ids.insert(part.part_id.clone()) {
                    emit_part_ref(part, 4, lines);
                }
            }
        }
    }

    lines.push("  >>".to_string());
    lines.push("  \\layout { }".to_string());
    // Chord symbols are marks, not notes: LilyPond would play them.
    let chords = score
        .parts()
        .iter()
        .any(|p| p.measures.iter().any(|m| !m.harmonies.is_empty()));
    if chords {
        lines.push(
            "  \\midi { \\context { \\ChordNames \\remove \"Note_performer\" } }".to_string(),
        );
    } else {
        lines.push("  \\midi { }".to_string());
    }
    lines.push("}".to_string());
}

fn emit_part_group_ref(
    group: &PartGroup,
    indent: usize,
    lines: &mut Vec<String>,
    emitted: &mut std::collections::HashSet<String>,
) {
    let pad = " ".repeat(indent);
    let context = group.group_type.ly_name();
    lines.push(format!("{pad}\\new {context} <<"));

    for child in &group.children {
        match child {
            ScoreChild::Part(part) => {
                if emitted.insert(part.part_id.clone()) {
                    emit_part_ref(part, indent + 2, lines);
                }
            }
            ScoreChild::PartGroup(sub) => {
                emit_part_group_ref(sub, indent + 2, lines, emitted);
            }
        }
    }

    lines.push(format!("{pad}>>"));
}

fn emit_part_ref(part: &Part, indent: usize, lines: &mut Vec<String>) {
    let pad = " ".repeat(indent);
    let var = part_var_name(part);

    // ChordNames context (if harmonies exist)
    let has_harmonies = part.measures.iter().any(|m| !m.harmonies.is_empty());
    if has_harmonies {
        let chords_var = format!("{var}Chords");
        lines.push(format!("{pad}\\new ChordNames \\{chords_var}"));
    }

    // FiguredBass context (if figured bass exists)
    let has_figures = part.measures.iter().any(|m| !m.figured_bass.is_empty());
    if has_figures {
        let figures_var = format!("{var}Figures");
        lines.push(format!("{pad}\\new FiguredBass \\{figures_var}"));
    }

    let has_lyrics = part_has_lyrics(part);
    let voice_name = var.clone();

    if part.staves > 1 {
        let lyric_staff = if has_lyrics {
            lyrics::lyric_staff(part)
        } else {
            None
        };
        lines.push(format!("{pad}\\new PianoStaff <<"));
        for staff_num in 1..=part.staves {
            let staff_var = format!("{}Staff{}", var, roman(staff_num));
            if Some(staff_num) == lyric_staff {
                // Name this staff's voice so \lyricsto can target it, then
                // attach the lyrics below the staff.
                lines.push(format!(
                    "{pad}  \\new Staff = \"{} {}\" << \\new Voice = \"{voice_name}\" \\{staff_var}",
                    part.name, staff_num
                ));
                emit_lyrics_refs(part, Some(staff_num), &voice_name, indent + 4, lines);
                lines.push(format!("{pad}  >>"));
            } else if lyrics::staff_sings(part, Some(staff_num)) {
                lines.push(format!(
                    "{pad}  \\new Staff = \"{} {}\" << \\{staff_var}",
                    part.name, staff_num
                ));
                emit_lyrics_refs(part, Some(staff_num), &voice_name, indent + 4, lines);
                lines.push(format!("{pad}  >>"));
            } else {
                lines.push(format!(
                    "{pad}  \\new Staff = \"{} {}\" \\{staff_var}",
                    part.name, staff_num
                ));
            }
        }
        lines.push(format!("{pad}>>"));
    } else if has_lyrics {
        // When lyrics exist, wrap in << ... >> with a named Voice so \lyricsto can target it
        if !part.name.is_empty() {
            lines.push(format!(
                "{pad}\\new Staff \\with {{ instrumentName = \"{}\" }} <<",
                helpers::escape_ly_string(&part.name)
            ));
        } else {
            lines.push(format!("{pad}\\new Staff <<"));
        }
        lines.push(format!("{pad}  \\new Voice = \"{voice_name}\" \\{var}"));
        emit_lyrics_refs(part, None, &voice_name, indent + 2, lines);
        lines.push(format!("{pad}>>"));
    } else if !part.name.is_empty() {
        lines.push(format!(
            "{pad}\\new Staff \\with {{ instrumentName = \"{}\" }} \\{var}",
            helpers::escape_ly_string(&part.name)
        ));
    } else {
        lines.push(format!("{pad}\\new Staff \\{var}"));
    }
}

/// Whether `\relative` octave emission round-trips reliably for this part.
///
/// True only for a single-staff part whose every measure has at most one voice
/// with content. Multi-staff (piano) and multi-voice `<< \\ >>` parts must be
/// emitted with absolute octaves instead (see the call site).
fn relative_is_reliable(part: &Part) -> bool {
    part.staves <= 1
        && part
            .measures
            .iter()
            .all(|m| m.voices.iter().filter(|v| voice_has_content(v)).count() <= 1)
}

/// Each bar's length by the meter in force. LilyPond keeps time for the whole
/// score: a `\time` in any part sets it for all (MuseScore may write it in
/// the first part only), and it is 4/4 until the first.
fn bar_meters(score: &Score) -> Vec<Frac> {
    let parts = score.parts();
    let bars = parts.iter().map(|p| p.measures.len()).max().unwrap_or(0);
    let mut meter = Frac::from_integer(1);
    (0..bars)
        .map(|i| {
            let time = parts
                .iter()
                .find_map(|p| p.measures.get(i)?.attributes.as_ref()?.time.as_ref());
            if let Some(ts) = time {
                meter = ts.beats_fraction();
            }
            meter
        })
        .collect()
}

/// Returns true if the voice contains any real music content (notes, rests, chords),
/// not just timing elements (forward/backup).
/// A bar's voices as the part's (or staff's) music writes them, by index:
/// those on the staff, the lyrics' voice (`lead`) first.
pub(super) fn bar_voices(
    measure: &crate::ir::measure::Measure,
    staff_filter: Option<u8>,
    lead: Option<u8>,
    homes: &HashMap<u8, u8>,
) -> Vec<usize> {
    let mut out: Vec<usize> = (0..measure.voices.len())
        .filter(|&i| {
            let v = &measure.voices[i];
            staff_filter.is_none_or(|sf| voice_matches_staff(v, sf, homes) && voice_has_content(v))
        })
        .collect();
    if let Some(at) = out
        .iter()
        .position(|&i| Some(measure.voices[i].number) == lead)
    {
        let first = out.remove(at);
        out.insert(0, first);
    }
    out
}

fn voice_has_content(voice: &Voice) -> bool {
    voice.elements.iter().any(|e| {
        matches!(
            e,
            VoiceElement::Note(_) | VoiceElement::Rest(_) | VoiceElement::Chord(_)
        )
    })
}

/// The staff each voice number of `part` is on: the one most of its sounding
/// time is on across the part (the first such staff on a tie). This writer
/// writes no `\change Staff` yet, so a voice whose notes cross staves in a bar
/// is written on this staff, where its other bars are: LilyPond plays a
/// voice's dynamics in its Voice, so a bar moved to the other staff would play
/// that staff's.
pub(super) fn voice_homes(part: &Part) -> HashMap<u8, u8> {
    let mut time: Vec<(u8, u8, Frac)> = Vec::new();
    for v in part.measures.iter().flat_map(|m| &m.voices) {
        for e in &v.elements {
            let staff = e.staff();
            if staff == 0 || matches!(e, VoiceElement::Rest(r) if r.is_spacer) {
                continue;
            }
            match time
                .iter_mut()
                .find(|(n, s, _)| (*n, *s) == (v.number, staff))
            {
                Some((_, _, t)) => *t += e.metric_duration(),
                None => time.push((v.number, staff, e.metric_duration())),
            }
        }
    }
    let mut homes: HashMap<u8, (u8, Frac)> = HashMap::new();
    for (number, staff, t) in time {
        match homes.get(&number) {
            Some(&(_, best)) if best >= t => {}
            _ => {
                homes.insert(number, (staff, t));
            }
        }
    }
    homes.into_iter().map(|(n, (s, _))| (n, s)).collect()
}

/// A voice is assigned to exactly one staff in a bar — the staff all its
/// elements carrying staff info are on, or, when they cross staves, its home
/// ([`voice_homes`]). A voice whose notes span multiple staves thus belongs to
/// one staff only, instead of being duplicated into every staff it touches. A
/// voice with no staff info (e.g. a single-staff part) matches every staff.
fn voice_matches_staff(voice: &Voice, staff_num: u8, homes: &HashMap<u8, u8>) -> bool {
    let mut staves = voice
        .elements
        .iter()
        .map(VoiceElement::staff)
        .filter(|&s| s != 0);
    let Some(first) = staves.next() else {
        return true;
    };
    let primary = if staves.all(|s| s == first) {
        first
    } else {
        homes.get(&voice.number).copied().unwrap_or(first)
    };
    primary == staff_num
}
