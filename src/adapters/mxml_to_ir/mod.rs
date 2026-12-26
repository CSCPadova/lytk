//! MusicXML → IR adapter.
//!
//! Parses MusicXML (both `.xml` and `.mxl`) into the lytk IR tree,
//! using the `musicxml` crate for XML/MXL parsing.

mod direction;
mod note;
mod part;
#[cfg(test)]
#[path = "tests.rs"]
mod tests;

use std::collections::HashMap;
use std::io::{Cursor, Read, Seek};
use std::path::Path;

use num::rational::Ratio;

use super::{AdapterError, Result, ToIrAdapter};
use crate::ir::duration::Duration;
use crate::ir::note::*;
use crate::ir::score::ContextType;
use crate::ir::score::*;
use crate::ir::voice::Voice;

use musicxml::elements as mxml;

use part::convert_part;

// ---------------------------------------------------------------------------
// Adapter struct
// ---------------------------------------------------------------------------

/// Adapter that reads MusicXML and produces an IR [`Score`].
pub struct MxmlToIrAdapter;

impl MxmlToIrAdapter {
    pub fn new() -> Self {
        Self
    }

    /// Parse MusicXML or compressed MXL from raw bytes into a [`Score`],
    /// auto-detecting an `.mxl` ZIP archive vs plain XML (with the same bomb /
    /// panic firewalls as the file/string paths).
    pub fn convert_bytes(&self, bytes: &[u8]) -> Result<Score> {
        read_partwise_bytes(bytes.to_vec())
    }
}

impl Default for MxmlToIrAdapter {
    fn default() -> Self {
        Self::new()
    }
}

/// Run a `musicxml`-crate read, converting a panic into a normal error.
///
/// We feed the crate only plain XML (`.mxl` is decompressed by us first, see
/// [`xml_bytes_from_input`], which avoids its panic-prone ZIP reader entirely),
/// but its XML parser can still panic on malformed input. This firewall turns
/// such a panic into a clean `AdapterError::Parse` instead of letting it cross
/// the PyO3 boundary as an opaque `PanicException`.
fn catch_read<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(r) => r,
        Err(_) => Err(AdapterError::Parse(
            "malformed MusicXML/MXL: the reader panicked (rejected)".into(),
        )),
    }
}

/// Maximum accepted raw input size (compressed `.mxl` or plain `.xml`).
const MAX_INPUT_BYTES: usize = 64 * 1024 * 1024; // 64 MiB
/// Maximum decompressed MusicXML size — caps a `.mxl` decompression bomb.
const MAX_XML_BYTES: u64 = 256 * 1024 * 1024; // 256 MiB
/// ZIP local-file-header magic, identifying an `.mxl` archive.
const ZIP_MAGIC: &[u8; 4] = b"PK\x03\x04";

/// First `full-path="…"` value from an MXL `META-INF/container.xml`.
fn container_full_path(xml: &str) -> Option<String> {
    let rest = &xml[xml.find("full-path")?..];
    let qpos = rest.find(['"', '\''])?;
    let quote = rest.as_bytes()[qpos] as char;
    let after = &rest[qpos + 1..];
    let end = after.find(quote)?;
    Some(after[..end].to_string())
}

/// Name of the root MusicXML part inside an MXL archive: the `full-path` declared
/// in `META-INF/container.xml`, else the first non-`META-INF` `.xml`/`.musicxml`.
fn mxl_rootfile_name<R: Read + Seek>(zip: &mut zip::ZipArchive<R>) -> Result<String> {
    if let Ok(mut c) = zip.by_name("META-INF/container.xml") {
        let mut s = String::new();
        if c.by_ref().take(1 << 20).read_to_string(&mut s).is_ok() {
            if let Some(p) = container_full_path(&s) {
                return Ok(p);
            }
        }
    }
    zip.file_names()
        .find(|n| !n.starts_with("META-INF/") && (n.ends_with(".xml") || n.ends_with(".musicxml")))
        .map(str::to_string)
        .ok_or_else(|| AdapterError::Parse("MXL archive has no MusicXML part".into()))
}

/// If `bytes` is an MXL (ZIP) archive, decompress its root MusicXML part with a
/// bounded reader (rejecting a decompression bomb); otherwise return the bytes
/// unchanged (plain XML). This deliberately bypasses the vendored `musicxml`
/// crate's unbounded, panic-prone ZIP reader for `.mxl`.
fn xml_bytes_from_input(bytes: Vec<u8>) -> Result<Vec<u8>> {
    xml_bytes_from_input_capped(bytes, MAX_XML_BYTES)
}

/// [`xml_bytes_from_input`] with an explicit decompressed-size cap (parameterised
/// so tests can exercise bomb rejection without allocating the production cap).
fn xml_bytes_from_input_capped(bytes: Vec<u8>, max_xml: u64) -> Result<Vec<u8>> {
    if bytes.len() < 4 || &bytes[..4] != ZIP_MAGIC {
        return Ok(bytes); // plain XML
    }
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| AdapterError::Parse(format!("invalid MXL archive: {e}")))?;
    let root = mxl_rootfile_name(&mut zip)?;
    let mut entry = zip
        .by_name(&root)
        .map_err(|e| AdapterError::Parse(format!("MXL root part '{root}' not found: {e}")))?;
    // Read at most max_xml + 1: anything larger is rejected as a decompression
    // bomb rather than allowed to exhaust memory.
    let mut out = Vec::new();
    entry
        .by_ref()
        .take(max_xml + 1)
        .read_to_end(&mut out)
        .map_err(|e| AdapterError::Parse(format!("MXL decompression failed: {e}")))?;
    if out.len() as u64 > max_xml {
        return Err(AdapterError::Parse(format!(
            "MXL decompresses past the {} MiB limit (possible decompression bomb)",
            max_xml / (1024 * 1024)
        )));
    }
    Ok(out)
}

/// Parse raw MusicXML/MXL bytes into a [`Score`] with bomb/panic firewalls.
fn read_partwise_bytes(bytes: Vec<u8>) -> Result<Score> {
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(AdapterError::Parse(format!(
            "MusicXML input exceeds the {} MiB limit",
            MAX_INPUT_BYTES / (1024 * 1024)
        )));
    }
    let xml = xml_bytes_from_input(bytes)?;
    // UTF-8 whatever the file's encoding (UTF-16, ISO-8859-1), entities and
    // line breaks in text decoded for the crate's raw parser.
    let text = super::normalize_attribute_quotes(super::decode_text_bytes(xml));
    let (text, stand_ins) = match super::decode_xml_text(&text) {
        Some(decoded) => {
            let used = decoded.contains(|c| super::XML_STAND_INS.iter().any(|(_, s)| *s == c));
            (decoded, used)
        }
        None => (text, false),
    };
    // Bridge fractional <alter> values (microtones) past the crate's i16 —
    // see `adapters::encode_fractional_alters`. Also give an id-less <part>
    // a sentinel id: the crate requires the attribute and silently drops the
    // whole part otherwise (spec allows omission when one score-part
    // describes the one part).
    let xml = super::encode_fractional_alters(text)
        .replace("<part>", "<part id=\"__lytk-noid\">")
        .into_bytes();
    // The firewall covers conversion too: panics there would otherwise escape
    // to the PyO3 boundary as aborts instead of AdapterError::Parse.
    let mut score = catch_read(|| {
        let mxml_score = musicxml::read_score_data_partwise(xml).map_err(AdapterError::Parse)?;
        convert_mxml_score(&mxml_score)
    })?;
    // Before any JSON round trip: element marks aren't serialized.
    crate::ir::marks::hoist(&mut score);
    let mut score = if stand_ins {
        restore_score_text(score)
    } else {
        score
    };
    beaming_decided(&mut score);
    super::check_score_length(&score)?;
    Ok(score)
}

/// A file that beams any note decides every note's beaming (MuseScore reads
/// it so too): a note it leaves unbeamed stays so, not auto-beamed.
fn beaming_decided(score: &mut Score) {
    let mut notes: Vec<&mut crate::ir::note::Note> = score
        .parts_mut()
        .into_iter()
        .flat_map(|p| &mut p.measures)
        .flat_map(|m| &mut m.voices)
        .flat_map(|v| &mut v.elements)
        .flat_map(|e| e.notes_mut())
        .collect();
    if notes.iter().any(|n| !n.beams.is_empty()) {
        notes.iter_mut().for_each(|n| n.no_auto_beam = true);
    }
}

/// Restore [`super::XML_STAND_INS`] in every text field of `score` in place
/// without round-tripping through `serde_json::Value`.
fn restore_score_text(mut score: Score) -> Score {
    let fix = |s: &mut String| {
        if s.contains(|c| super::XML_STAND_INS.iter().any(|(_, st)| *st == c)) {
            *s = super::restore_xml_text(s);
        }
    };
    let fix_opt = |o: &mut Option<String>| {
        if let Some(s) = o {
            fix(s);
        }
    };
    let m = &mut score.metadata;
    fix_opt(&mut m.title);
    fix_opt(&mut m.subtitle);
    fix_opt(&mut m.composer);
    fix_opt(&mut m.arranger);
    fix_opt(&mut m.lyricist);
    for (k, v) in &mut m.rights {
        fix(k);
        fix(v);
    }
    let old_extra = std::mem::take(&mut m.extra);
    for (mut k, mut v) in old_extra {
        fix(&mut k);
        fix(&mut v);
        m.extra.insert(k, v);
    }
    fn fix_children(children: &mut [ScoreChild], fix: &impl Fn(&mut String)) {
        for child in children {
            match child {
                ScoreChild::PartGroup(pg) => {
                    fix(&mut pg.name);
                    fix_children(&mut pg.children, fix);
                }
                ScoreChild::Part(p) => {
                    fix(&mut p.name);
                    fix(&mut p.abbreviation);
                    fix(&mut p.part_id);
                    fix(&mut p.midi_instrument);
                    for meas in &mut p.measures {
                        if let Some(lbl) = &mut meas.number_label {
                            fix(lbl);
                        }
                        for d in &mut meas.directions {
                            if let Some(t) = &mut d.text {
                                fix(&mut t.text);
                            }
                            if let Some(r) = &mut d.rehearsal {
                                fix(&mut r.text);
                            }
                            if let Some(tp) = &mut d.tempo {
                                if let Some(s) = &mut tp.text {
                                    fix(s);
                                }
                            }
                            if let Some(s) = &mut d.da_capo {
                                fix(s);
                            }
                            if let Some(s) = &mut d.dal_segno {
                                fix(s);
                            }
                            if let Some(ic) = &mut d.instrument_change {
                                fix(&mut ic.instrument_id);
                                if let Some(s) = &mut ic.instrument_name {
                                    fix(s);
                                }
                            }
                        }
                        for h in &mut meas.harmonies {
                            if let Some(s) = &mut h.function {
                                fix(s);
                            }
                        }
                        for v in &mut meas.voices {
                            for e in &mut v.elements {
                                match e {
                                    VoiceElement::Rest(r) => {
                                        for td in &mut r.text_directions {
                                            fix(&mut td.text);
                                        }
                                    }
                                    _ => {
                                        for n in e.notes_mut() {
                                            for l in &mut n.lyrics {
                                                fix(&mut l.text);
                                                if let Some(nm) = &mut l.name {
                                                    fix(nm);
                                                }
                                            }
                                            for t in &mut n.technicals {
                                                fix(&mut t.value);
                                            }
                                            for td in &mut n.text_directions {
                                                fix(&mut td.text);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    fix_children(&mut score.children, &fix);
    score
}

impl ToIrAdapter for MxmlToIrAdapter {
    fn convert_file(&self, path: &Path) -> Result<Score> {
        let bytes = std::fs::read(path)?;
        read_partwise_bytes(bytes)
    }

    fn convert_str(&self, text: &str) -> Result<Score> {
        read_partwise_bytes(text.as_bytes().to_vec())
    }
}

// ---------------------------------------------------------------------------
// Part-list helper struct
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub(super) struct PartInfo {
    pub id: String,
    pub name: String,
    pub abbreviation: String,
    pub midi_instrument: String,
    pub midi_channel: u8,
    pub midi_program: u8,
}

// ---------------------------------------------------------------------------
// Score-level conversion
// ---------------------------------------------------------------------------

fn convert_mxml_score(score: &mxml::ScorePartwise) -> Result<Score> {
    let metadata = parse_metadata(score);
    let page_layout = parse_defaults(score);
    let mut ir_score = Score {
        metadata,
        page_layout,
        children: Vec::new(),
    };

    // Parse part-list preserving document order and matching nested part-groups by number.
    enum ListNode {
        Part(String),
        Group(PartGroup, Vec<ListNode>),
    }
    let mut part_info: HashMap<String, PartInfo> = HashMap::new();
    let mut top_nodes: Vec<ListNode> = Vec::new();
    let mut open_groups: Vec<(PartGroup, Vec<ListNode>)> = Vec::new();

    for item in &score.content.part_list.content.content {
        match item {
            mxml::PartListElement::ScorePart(sp) => {
                let info = parse_score_part(sp);
                let id = info.id.clone();
                part_info.insert(id.clone(), info);
                let target = open_groups
                    .last_mut()
                    .map_or(&mut top_nodes, |(_, children)| children);
                target.push(ListNode::Part(id));
            }
            mxml::PartListElement::PartGroup(pg) => {
                use musicxml::datatypes::StartStop;
                match pg.attributes.r#type {
                    StartStop::Start => {
                        open_groups.push((parse_part_group(pg), Vec::new()));
                    }
                    StartStop::Stop => {
                        let stop_num: Option<u8> =
                            pg.attributes.number.as_ref().and_then(|n| n.0.parse().ok());
                        let pos = stop_num
                            .and_then(|n| open_groups.iter().rposition(|(g, _)| g.number == n))
                            .or_else(|| open_groups.len().checked_sub(1));
                        if let Some(idx) = pos {
                            let (group, children) = open_groups.remove(idx);
                            let target = open_groups.last_mut().map_or(&mut top_nodes, |(_, c)| c);
                            target.push(ListNode::Group(group, children));
                        }
                    }
                }
            }
        }
    }
    // Close any unclosed part-groups gracefully.
    while let Some((group, children)) = open_groups.pop() {
        let target = open_groups.last_mut().map_or(&mut top_nodes, |(_, c)| c);
        target.push(ListNode::Group(group, children));
    }

    // Parse each <part> element.
    let mut parsed_parts: HashMap<String, crate::ir::part::Part> = HashMap::new();
    let mut doc_order: Vec<String> = Vec::new();
    for mxml_part in &score.content.part {
        // In partwise, part.content contains PartElement::Measure(...)
        let mut id = mxml_part.attributes.id.0.clone();
        if id == "__lytk-noid" {
            id.clear(); // sentinel injected in read_partwise_bytes
        }
        let info = if id.is_empty() {
            if part_info.len() == 1 {
                part_info.values().next().cloned().unwrap_or_default()
            } else {
                PartInfo::default()
            }
        } else {
            part_info.get(&id).cloned().unwrap_or_else(|| PartInfo {
                id: id.clone(),
                ..Default::default()
            })
        };
        let resolved_id = if id.is_empty() { info.id.clone() } else { id };
        let part = convert_part(mxml_part, &info)?;
        doc_order.push(resolved_id.clone());
        parsed_parts.insert(resolved_id, part);
    }

    // Materialize score children in original <part-list> document order.
    fn build_children(
        nodes: Vec<ListNode>,
        parsed_parts: &mut HashMap<String, crate::ir::part::Part>,
    ) -> Vec<ScoreChild> {
        let mut out = Vec::new();
        for node in nodes {
            match node {
                ListNode::Part(id) => {
                    if let Some(part) = parsed_parts.remove(&id) {
                        out.push(ScoreChild::Part(part));
                    }
                }
                ListNode::Group(mut pg, children) => {
                    pg.children = build_children(children, parsed_parts);
                    if !pg.children.is_empty() {
                        out.push(ScoreChild::PartGroup(pg));
                    }
                }
            }
        }
        out
    }
    ir_score.children = build_children(top_nodes, &mut parsed_parts);

    // Orphan parts (an id missing from <part-list>, or no id at all) are still
    // real music — keep them, in document order, instead of dropping them.
    for id in &doc_order {
        if let Some(part) = parsed_parts.remove(id) {
            ir_score.children.push(ScoreChild::Part(part));
        }
    }

    fill_short_bars(&mut ir_score);

    // Detect anacrusis: check if the first measure is implicit (pickup)
    detect_anacrusis(&mut ir_score);

    Ok(ir_score)
}

/// MusicXML's parts go together bar by bar: a bar is as long as its longest
/// part. A part that is shorter there (an empty `<measure>`, a voice that
/// stops early) gets a spacer for the rest, or its later music would come
/// that much early in a format that writes each part as one run.
fn fill_short_bars(score: &mut Score) {
    let mut parts = score.parts_mut();
    let bars = parts.iter().map(|p| p.measures.len()).max().unwrap_or(0);
    for i in 0..bars {
        let Some(len) = parts
            .iter()
            .filter_map(|p| p.measures.get(i))
            .map(|m| m.content_length())
            .max()
        else {
            continue;
        };
        for part in &mut parts {
            let Some(measure) = part.measures.get_mut(i) else {
                continue;
            };
            let missing = len - measure.content_length();
            if missing <= Ratio::from_integer(0) {
                continue;
            }
            // The longest voice takes the spacer: the bar is then `len` long.
            let longest = measure.voices.iter_mut().max_by_key(|v| v.length());
            match longest {
                Some(voice) => {
                    let staff = voice.elements.last().map_or(1, VoiceElement::staff);
                    let spacer = VoiceElement::spacer(missing, voice.number, staff);
                    voice.elements.push(spacer);
                }
                None => measure.voices.push(Voice {
                    number: 1,
                    elements: vec![VoiceElement::spacer(missing, 1, 1)],
                }),
            }
        }
    }
}

/// Detect anacrusis (pickup measure) and set `score.metadata.partial_duration`.
fn detect_anacrusis(score: &mut Score) {
    let first_measure = score.parts().first().and_then(|p| p.measures.first());

    if let Some(measure) = first_measure {
        if !measure.implicit {
            return;
        }
        if let Some(voice) = measure.voices.first() {
            let mut total = Ratio::new(0i64, 1);
            for elem in &voice.elements {
                let dur = match elem {
                    VoiceElement::Note(n) => &n.duration,
                    VoiceElement::Rest(r) => &r.duration,
                    VoiceElement::Chord(c) => &c.duration,
                };
                total += dur.actual_duration();
            }
            if total > Ratio::new(0i64, 1) {
                let partial = Duration::new(total);
                score.metadata.partial_duration = Some(partial);
            }
        }
    }
}

fn parse_metadata(score: &mxml::ScorePartwise) -> ScoreMetadata {
    let mut meta = ScoreMetadata::default();

    // Work title
    if let Some(ref work) = score.content.work {
        if let Some(ref wt) = work.content.work_title {
            meta.title = Some(wt.content.clone());
        }
    }
    // Movement title as fallback
    if meta.title.is_none() {
        if let Some(ref mt) = score.content.movement_title {
            meta.title = Some(mt.content.clone());
        }
    }

    // Identification
    if let Some(ref ident) = score.content.identification {
        for creator in &ident.content.creator {
            let creator_type = creator
                .attributes
                .r#type
                .as_ref()
                .map(|t| t.0.as_str())
                .unwrap_or("");
            let text = creator.content.clone();
            match creator_type {
                "composer" => meta.composer = Some(text),
                "arranger" => meta.arranger = Some(text),
                "lyricist" => meta.lyricist = Some(text),
                _ => {
                    meta.extra.insert(creator_type.to_string(), text);
                }
            }
        }
        for rights in &ident.content.rights {
            let rights_type = rights
                .attributes
                .r#type
                .as_ref()
                .map(|t| t.0.as_str())
                .unwrap_or("")
                .to_string();
            meta.rights.push((rights_type, rights.content.clone()));
        }
    }

    // Fallback: <credit> elements
    for credit in &score.content.credit {
        let credit_type = credit
            .content
            .credit_type
            .first()
            .map(|ct| ct.content.to_lowercase())
            .unwrap_or_default();
        let words = match &credit.content.credit {
            mxml::CreditSubcontents::Text(text) => text
                .credit_words
                .as_ref()
                .map(|cw| cw.content.clone())
                .unwrap_or_default(),
            mxml::CreditSubcontents::Image(_) => String::new(),
        };
        if words.is_empty() {
            continue;
        }
        match credit_type.as_str() {
            "title" => {
                if meta.title.is_none() {
                    meta.title = Some(words);
                }
            }
            "subtitle" => {
                if meta.subtitle.is_none() {
                    meta.subtitle = Some(words);
                }
            }
            "composer" => {
                if meta.composer.is_none() {
                    meta.composer = Some(words);
                }
            }
            "arranger" => {
                if meta.arranger.is_none() {
                    meta.arranger = Some(words);
                }
            }
            "lyricist" | "poet" if meta.lyricist.is_none() => {
                meta.lyricist = Some(words);
            }
            _ => {}
        }
    }

    meta
}

// ---------------------------------------------------------------------------
// Defaults / page layout parsing
// ---------------------------------------------------------------------------

fn parse_defaults(score: &mxml::ScorePartwise) -> Option<PageLayout> {
    let defaults = score.content.defaults.as_ref()?;

    let scaling = defaults.content.scaling.as_ref()?;
    let mm: f64 = scaling.content.millimeters.content.0;
    let tenths_val: f64 = scaling.content.tenths.content.0;
    if !mm.is_finite() || !tenths_val.is_finite() || mm <= 0.0 || tenths_val <= 0.0 {
        return None;
    }

    let scale = mm / tenths_val;
    let to_cm = |val: f64| val * scale / 10.0;
    let staff_size = 40.0 * scale * 72.27 / 25.4;

    let mut layout = PageLayout {
        page_height: None,
        page_width: None,
        left_margin: None,
        right_margin: None,
        top_margin: None,
        bottom_margin: None,
        system_distance: None,
        top_system_distance: None,
        staff_size: Some(staff_size),
    };

    if let Some(ref pl) = defaults.content.page_layout {
        layout.page_height = pl.content.page_height.as_ref().map(|h| to_cm(h.content.0));
        layout.page_width = pl.content.page_width.as_ref().map(|w| to_cm(w.content.0));

        if let Some(margins) = pl.content.page_margins.first() {
            layout.left_margin = Some(to_cm(margins.content.left_margin.content.0));
            layout.right_margin = Some(to_cm(margins.content.right_margin.content.0));
            layout.top_margin = Some(to_cm(margins.content.top_margin.content.0));
            layout.bottom_margin = Some(to_cm(margins.content.bottom_margin.content.0));
        }
    }

    if let Some(ref sl) = defaults.content.system_layout {
        layout.system_distance = sl
            .content
            .system_distance
            .as_ref()
            .map(|d| to_cm(d.content.0));
        layout.top_system_distance = sl
            .content
            .top_system_distance
            .as_ref()
            .map(|d| to_cm(d.content.0));
    }

    Some(layout)
}

// ---------------------------------------------------------------------------
// Part-list parsing
// ---------------------------------------------------------------------------

/// A part name with the accidental glyph names MuseScore 4 writes into it
/// (`BaccidentalFlat Trumpet`, from its SMuFL `<sym>`) as the accidentals.
fn accidental_glyphs(name: &str) -> String {
    if !name.contains("accidental") {
        return name.to_string();
    }
    [
        ("accidentalDoubleFlat", "𝄫"),
        ("accidentalDoubleSharp", "𝄪"),
        ("accidentalFlat", "♭"),
        ("accidentalSharp", "♯"),
        ("accidentalNatural", "♮"),
    ]
    .iter()
    .fold(name.to_string(), |n, (glyph, symbol)| {
        n.replace(glyph, symbol)
    })
}

fn parse_score_part(sp: &mxml::ScorePart) -> PartInfo {
    let mut info = PartInfo {
        id: sp.attributes.id.0.clone(),
        ..Default::default()
    };

    info.name = accidental_glyphs(&sp.content.part_name.content);

    if let Some(ref abbrev) = sp.content.part_abbreviation {
        info.abbreviation = accidental_glyphs(&abbrev.content);
    }

    // MIDI instrument info (first <midi-instrument> child).
    if let Some(midi) = sp.content.midi_instrument.first() {
        if let Some(ref ch) = midi.content.midi_channel {
            info.midi_channel = ch.content.0;
        }
        // MusicXML `<midi-program>` is 1-indexed (1–128); the IR stores the
        // 0-indexed MIDI program (matching the MIDI Program Change value).
        let program_0 = midi
            .content
            .midi_program
            .as_ref()
            .map(|p| p.content.0.saturating_sub(1));
        if let Some(p) = program_0 {
            info.midi_program = p;
        }
        if let Some(ref name) = midi.content.midi_name {
            info.midi_instrument = name.content.clone();
        } else if let Some(gm) = program_0.and_then(crate::adapters::gm::gm_name_from_program) {
            // No `<midi-name>`: recover the GM name from the program so the
            // instrument still survives to LilyPond (which carries only a name).
            info.midi_instrument = gm.to_string();
        }
    }

    info
}

fn parse_part_group(pg: &mxml::PartGroup) -> PartGroup {
    let mut group = PartGroup::new(ContextType::StaffGroup);

    if let Some(ref name) = pg.content.group_name {
        group.name = name.content.clone();
    }
    if let Some(ref sym) = pg.content.group_symbol {
        use musicxml::datatypes::GroupSymbolValue as G;
        let (bracket, group_type) = match sym.content {
            G::Brace => (GroupSymbol::Brace, ContextType::PianoStaff),
            G::Bracket => (GroupSymbol::Bracket, ContextType::StaffGroup),
            G::Line => (GroupSymbol::Line, ContextType::ChoirStaff),
            G::Square => (GroupSymbol::Square, ContextType::StaffGroup),
            G::None => (GroupSymbol::NoSymbol, ContextType::StaffGroup),
        };
        group.bracket = bracket;
        group.group_type = group_type;
    }
    if let Some(ref num) = pg.attributes.number {
        group.number = num.0.parse().unwrap_or(1);
    }

    group
}
