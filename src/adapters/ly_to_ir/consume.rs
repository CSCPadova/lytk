use num::rational::Ratio;
use tree_sitter::Node;

use crate::ir::articulation::Placement;
use crate::ir::direction::{Direction, TempoDirection};
use crate::ir::duration::{Duration, Frac};
use crate::ir::language::parse_pitch_name;
use crate::ir::note::{Chord, LineType, Note, VoiceElement};
use crate::ir::pitch::{AccidentalDisplay, Pitch};
use crate::ir::score::PageLayout;

use super::state::WalkState;
use crate::ir::duration::NoteType;
use crate::ir::timeline::Event;

/// Consume octave marks (' and ,) after a pitch symbol. Returns net marks.
pub(super) fn consume_octave_marks(state: &WalkState, children: &[Node], i: &mut usize) -> i32 {
    let mut marks = 0i32;
    while *i < children.len() {
        let node = children[*i];
        if node.kind() == "punctuation" {
            let child_text = punct_text(state, node);
            if child_text == "'" {
                marks += 1;
                *i += 1;
            } else if child_text == "," {
                marks -= 1;
                *i += 1;
            } else {
                break;
            }
        } else {
            break;
        }
    }
    marks
}

/// Consume an octave check after a pitch (`d='`, after any `!` or `?`):
/// the octave marks after the `=`, or None when there is none.
pub(super) fn consume_octave_check(
    state: &WalkState,
    children: &[Node],
    i: &mut usize,
) -> Option<i32> {
    let node = children.get(*i)?;
    if node.kind() != "punctuation" || punct_text(state, *node) != "=" {
        return None;
    }
    *i += 1;
    Some(consume_octave_marks(state, children, i))
}

/// Consume accidental forcing marks (`!` = forced, `?` = cautionary) after a pitch.
/// These are LilyPond punctuation tokens that appear between octave marks and duration.
/// Returns the resulting `AccidentalDisplay`.
pub(super) fn consume_accidental_marks(
    state: &WalkState,
    children: &[Node],
    i: &mut usize,
) -> AccidentalDisplay {
    let mut display = AccidentalDisplay::None;
    while *i < children.len() {
        let node = children[*i];
        if node.kind() == "punctuation" {
            let text = punct_text(state, node);
            if text == "!" {
                display = AccidentalDisplay::Forced;
                *i += 1;
            } else if text == "?" {
                display = AccidentalDisplay::Cautionary;
                *i += 1;
            } else {
                break;
            }
        } else {
            break;
        }
    }
    display
}

/// Consume an optional duration (unsigned_integer + dot punctuation).
/// If no duration is found, returns the last used duration.
pub(super) fn consume_duration(
    state: &mut WalkState,
    children: &[Node],
    i: &mut usize,
) -> Duration {
    // Look for unsigned_integer
    if *i < children.len() && children[*i].kind() == "unsigned_integer" {
        let node = children[*i];
        let num_text = state.text(node);
        *i += 1;
        let dots = consume_dots(state, children, i);
        // Convert LilyPond number to fraction: 4 → 1/4, 2 → 1/2, 1 → 1/1.
        // Only powers of two are durations (LilyPond reports anything else
        // as "not a duration" and reads a quarter, as here); past 1024, the
        // shortest value LilyPond draws, a denominator only feeds overflow.
        let base = match num_text.parse::<u32>() {
            Ok(num) if num.is_power_of_two() && num <= 1024 => Ratio::new(1i64, num as i64),
            Ok(num) if num.is_power_of_two() => {
                state.warn(
                    node,
                    "unsupported-value",
                    format!("lytk reads durations up to 1024: `{num}` is read as a quarter"),
                );
                Ratio::new(1, 4)
            }
            _ => {
                state.error(
                    node,
                    "invalid-duration",
                    format!("`{num_text}` is not a duration: read as a quarter"),
                );
                Ratio::new(1, 4)
            }
        };
        let dur = Duration::dotted(base, dots);
        state.last_duration = dur.clone();
        return dur;
    }
    // Long durations are escaped words: \breve, \longa, \maxima
    if *i < children.len() && children[*i].kind() == "escaped_word" {
        let base = match state.text(children[*i]) {
            "\\breve" => Some(Ratio::new(2i64, 1)),
            "\\longa" => Some(Ratio::new(4i64, 1)),
            "\\maxima" => Some(Ratio::new(8i64, 1)),
            _ => None,
        };
        if let Some(base) = base {
            *i += 1;
            let dots = consume_dots(state, children, i);
            let dur = Duration::dotted(base, dots);
            state.last_duration = dur.clone();
            return dur;
        }
    }
    state.last_duration.clone()
}

/// Consume trailing duration dots (`.` punctuation nodes). Saturating so a note
/// followed by 256+ `.` tokens in a crafted file can't overflow the `u8`
/// counter; [`crate::ir::duration::dot_multiplier`] clamps the effective value.
fn consume_dots(state: &WalkState, children: &[Node], i: &mut usize) -> u8 {
    let mut dots = 0u8;
    while *i < children.len() {
        let node = children[*i];
        if node.kind() == "punctuation" && punct_text(state, node) == "." {
            dots = dots.saturating_add(1);
            *i += 1;
        } else {
            break;
        }
    }
    dots
}

/// Largest duration multiplier numerator (`R1*16777216`). Past it no note
/// value stays under the reader's length bound, and the bound keeps duration
/// arithmetic far from `i64` overflow.
pub(super) const MAX_MULTIPLIER: u32 = 1 << 24;

/// Consume an optional `*N` or `*N/M` duration scaling factor.
/// Returns the fractional scale (e.g. `*8/7` → 8/7, `*3` → 3/1).
/// Returns `None` if no multiplier is present.
/// Use this for notes/chords where `*N/M` scales the sounding duration.
///
/// Tree-sitter may produce `*N/M` as either:
/// - `punctuation("*")` `fraction("N/M")` (single fraction token), or
/// - `punctuation("*")` `unsigned_integer("N")` `punctuation("/")` `unsigned_integer("M")`
pub(super) fn consume_duration_scale(
    state: &mut WalkState,
    children: &[Node],
    i: &mut usize,
) -> Option<Frac> {
    // A multiplier numerator past MAX_MULTIPLIER stops the reading; a 0,
    // unreadable or oversized denominator drops the multiplier.
    let numer_or_refuse = |state: &mut WalkState, text: &str| -> Option<i64> {
        match text.parse::<u32>() {
            Ok(n) if n <= MAX_MULTIPLIER => Some(i64::from(n)),
            _ => {
                state.refuse(format!(
                    "duration multiplier *{text} is above the limit of {MAX_MULTIPLIER}"
                ));
                None
            }
        }
    };
    let denom_of = |state: &mut WalkState, node: Node, text: &str| match text.parse::<u32>() {
        Ok(d) if d != 0 && d <= MAX_MULTIPLIER => Some(i64::from(d)),
        Ok(0) => {
            state.error(
                node,
                "invalid-ratio",
                "a duration multiplier with a zero denominator: dropped".to_string(),
            );
            None
        }
        _ => {
            state.warn(
                node,
                "unsupported-value",
                format!("a duration multiplier denominator above {MAX_MULTIPLIER}: dropped"),
            );
            None
        }
    };
    if *i < children.len() && children[*i].kind() == "punctuation" {
        let ptext = punct_text(state, children[*i]);
        if ptext == "*" {
            *i += 1;
            // Case 1: fraction token (e.g. "8/7")
            if *i < children.len() && children[*i].kind() == "fraction" {
                let node = children[*i];
                let frac_text = state.text(node);
                *i += 1;
                let (num, den) = frac_text.split_once('/')?;
                let numer = numer_or_refuse(state, num)?;
                return Some(Frac::new(numer, denom_of(state, node, den)?));
            }
            // Case 2: unsigned_integer, optionally followed by / and unsigned_integer
            if *i < children.len() && children[*i].kind() == "unsigned_integer" {
                let num_text = state.text(children[*i]).to_string();
                *i += 1;
                let numer = numer_or_refuse(state, &num_text)?;
                // Check for fraction: *N/M as separate tokens
                if *i + 1 < children.len()
                    && children[*i].kind() == "punctuation"
                    && punct_text(state, children[*i]) == "/"
                {
                    *i += 1; // skip "/"
                    if *i < children.len() && children[*i].kind() == "unsigned_integer" {
                        let node = children[*i];
                        let denom_text = state.text(node);
                        *i += 1;
                        return Some(Frac::new(numer, denom_of(state, node, denom_text)?));
                    }
                }
                return Some(Frac::from_integer(numer));
            }
        }
    }
    None
}

/// Consume an optional tremolo suffix `:N` (e.g. `c4:32`) after a duration.
/// Returns the number of tremolo marks (0 if none found).
/// Formula: marks = log2(N / base_dur_denom), e.g. `:32` on a quarter note (4) → 3 marks.
pub(super) fn consume_tremolo(
    state: &WalkState,
    children: &[Node],
    i: &mut usize,
    base_dur: &Duration,
) -> u8 {
    if *i < children.len() && children[*i].kind() == "punctuation" {
        let ptext = punct_text(state, children[*i]);
        if ptext == ":" {
            *i += 1;
            if *i < children.len() && children[*i].kind() == "unsigned_integer" {
                let num_text = state.text(children[*i]).to_string();
                *i += 1;
                if let Ok(n) = num_text.parse::<u32>() {
                    // Whole/half/quarter notes have 0 stem beams so `:32` is 3
                    // strokes (`32 / 4 = 8 = 2^3`); beamed notes (8th, 16th, ...)
                    // add marks beyond their stem beams.
                    let eff_denom = (*base_dur.base.denom() as u32).max(4);
                    // `:N` is a duration, as LilyPond reads it: up to 1024.
                    if n > eff_denom && n.is_power_of_two() && n <= 1024 {
                        return (n / eff_denom).trailing_zeros() as u8;
                    }
                }
            }
        }
    }
    0
}

/// Consume post-note attachments: dynamics, ties, slurs, articulations, etc.
/// Returns a list of attachment tokens.
pub(super) fn consume_attachments(
    state: &WalkState,
    children: &[Node],
    i: &mut usize,
) -> Vec<String> {
    let mut attachments = Vec::new();
    while *i < children.len() {
        let node = children[*i];
        match node.kind() {
            "dynamic" => {
                let dyn_text = state.text(node);
                attachments.push(dyn_text.to_string());
                *i += 1;
            }
            "escaped_word" => {
                let text = state.text(node);
                if is_post_note_command(text) {
                    attachments.push(text.to_string());
                    *i += 1;
                } else {
                    break;
                }
            }
            "punctuation" => {
                let ptext = punct_text(state, node);
                match ptext.as_str() {
                    "(" | ")" | "~" | "[" | "]" => {
                        attachments.push(ptext);
                        *i += 1;
                    }
                    "^" | "_" | "-" => {
                        // A direction (`^` above, `_` below, `-` either) and
                        // the mark it places, which goes after a `^`/`_`
                        // marker the attachment reader applies to it.
                        let Some(&next) = children.get(*i + 1) else {
                            break;
                        };
                        let placement = match ptext.as_str() {
                            "^" => "above",
                            "_" => "below",
                            _ => "unspecified",
                        };
                        match next.kind() {
                            "escaped_word" if state.text(next) == "\\markup" => {
                                // \markup { "text" } text direction
                                if let Some(block) = children.get(*i + 2) {
                                    if block.kind() == "expression_block" {
                                        let text = extract_markup_text(state, *block);
                                        if !text.is_empty() {
                                            attachments.push(format!("text:{placement}:{text}"));
                                        }
                                        *i += 3;
                                        continue;
                                    }
                                }
                            }
                            "escaped_word" if is_post_note_command(state.text(next)) => {
                                // Direction + escaped command, e.g. ^\fermata
                                push_placed(&mut attachments, &ptext, state.text(next).to_string());
                                *i += 2;
                                continue;
                            }
                            "string" => {
                                // A text script: c^"dolce"
                                let text = extract_string_value(state, next);
                                attachments.push(format!("text:{placement}:{text}"));
                                *i += 2;
                                continue;
                            }
                            "dynamic" => {
                                push_placed(&mut attachments, &ptext, state.text(next).to_string());
                                *i += 2;
                                continue;
                            }
                            "punctuation" => {
                                let short = punct_text(state, next);
                                if matches!(short.as_str(), "(" | ")" | "~" | "[" | "]") {
                                    push_placed(&mut attachments, &ptext, short);
                                    *i += 2;
                                    continue;
                                }
                                // Shorthand articulation: -. -> -_ -^ -! -+ --
                                if let Some(art) = shorthand_articulation(&short) {
                                    push_placed(&mut attachments, &ptext, art.to_string());
                                    *i += 2;
                                    continue;
                                }
                            }
                            // A dynamic LilyPond doesn't predefine:
                            // `-#(make-dynamic-script "pppppp")`.
                            "embedded_scheme" => {
                                if let Some(sign) = made_dynamic(state.text(next)) {
                                    push_placed(
                                        &mut attachments,
                                        &ptext,
                                        format!("dynamic:{sign}"),
                                    );
                                    *i += 2;
                                    continue;
                                }
                            }
                            "unsigned_integer" => {
                                // Fingering: -1, -2, -3, etc.
                                let finger = state.text(next).to_string();
                                push_placed(&mut attachments, &ptext, format!("finger:{finger}"));
                                *i += 2;
                                continue;
                            }
                            _ => {}
                        }
                        break;
                    }
                    _ => break,
                }
            }
            _ => break,
        }
    }
    attachments
}

/// The sign of `#(make-dynamic-script "sign")` (a plain string only).
fn made_dynamic(scheme: &str) -> Option<String> {
    let rest = scheme.trim_start_matches('#').trim();
    let rest = rest
        .strip_prefix('(')?
        .trim_start()
        .strip_prefix("make-dynamic-script")?;
    let quoted = rest.trim().strip_suffix(')')?.trim();
    let sign = quoted.strip_prefix('"')?.strip_suffix('"')?;
    (!sign.is_empty() && !sign.contains(['"', '\\'])).then(|| sign.to_string())
}

/// A mark with its direction: `^` or `_` first (the attachment reader places
/// the next mark by it), nothing for `-`.
fn push_placed(attachments: &mut Vec<String>, direction: &str, mark: String) {
    if direction != "-" {
        attachments.push(direction.to_string());
    }
    attachments.push(mark);
}

/// Map a LilyPond shorthand articulation character to its long-form escaped command.
pub(super) fn shorthand_articulation(ch: &str) -> Option<&'static str> {
    match ch {
        "." => Some("\\staccato"),
        ">" => Some("\\accent"),
        "_" => Some("\\portato"),
        "^" => Some("\\marcato"),
        "!" => Some("\\staccatissimo"),
        "+" => Some("\\stopped"),
        "-" => Some("\\tenuto"),
        _ => None,
    }
}

/// Whether an escaped_word is a post-note attachment rather than a new command.
pub(super) fn is_post_note_command(text: &str) -> bool {
    matches!(
        text,
        "\\fermata"
            | "\\trill"
            | "\\mordent"
            | "\\prall"
            | "\\turn"
            | "\\reverseturn"
            | "\\shake"
            | "\\breathe"
            | "\\staccato"
            | "\\staccatissimo"
            | "\\tenuto"
            | "\\accent"
            | "\\marcato"
            | "\\portato"
            | "\\stopped"
            | "\\espressivo"
            | "\\glissando"
            | "\\arpeggio"
            | "\\rest"
            | "\\upbow"
            | "\\downbow"
            | "\\flageolet"
            | "\\open"
            | "\\snappizzicato"
            | "\\noBeam"
    ) || is_dynamic_name(text)
}

/// The sibling before `children[i]`, skipping comments.
pub(super) fn previous<'a>(children: &[Node<'a>], i: usize) -> Option<Node<'a>> {
    children[..i]
        .iter()
        .rev()
        .find(|n| n.kind() != "comment")
        .copied()
}

/// The index past a markup expression starting at `i` (just after `\markup`);
/// see [`super::text::markup_end`].
pub(super) fn skip_markup(state: &WalkState, children: &[Node], i: usize) -> usize {
    super::text::markup_end(state.source, children, i)
}

/// Get the text of a punctuation node (which may have a child).
pub(super) fn punct_text(state: &WalkState, node: Node) -> String {
    if node.child_count() > 0 {
        let mut c = node.walk();
        // The explicit binding keeps the cursor borrow alive until the result
        // (an owned String) is materialised — returning the chain directly
        // would drop `c` too early.
        let result = node
            .children(&mut c)
            .next()
            .map(|n| state.text(n).to_string())
            .unwrap_or_default();
        result
    } else {
        state.text(node).to_string()
    }
}

/// Consume a `\tempo` command (various forms).
pub(super) fn consume_tempo(state: &mut WalkState, children: &[Node], mut i: usize) -> usize {
    let mut text_label: Option<String> = None;
    let mut beat_unit: Option<NoteType> = None;
    let mut per_minute: Option<u32> = None;
    let mut dots: u8 = 0;

    // \tempo "Allegro" 4 = 120
    // \tempo 4. = 60
    // \tempo 4 = 120
    // \tempo "Allegro"
    while i < children.len() {
        let node = children[i];
        match node.kind() {
            "string" => {
                text_label = Some(extract_string_value(state, node));
                i += 1;
            }
            "unsigned_integer" => {
                let num_text = state.text(node);
                if beat_unit.is_none() {
                    beat_unit = Some(ly_number_to_beat_unit(num_text));
                    i += 1;
                } else {
                    // This is the BPM value
                    per_minute = num_text.parse().ok();
                    i += 1;
                    break;
                }
            }
            "punctuation" => {
                let pt = punct_text(state, node);
                if pt == "=" {
                    i += 1; // skip equals sign
                } else if pt == "." && beat_unit.is_some() && per_minute.is_none() {
                    dots += 1;
                    i += 1;
                } else {
                    break;
                }
            }
            _ => break,
        }
    }

    if text_label.is_some() || beat_unit.is_some() || per_minute.is_some() {
        let tempo_dir = TempoDirection {
            text: text_label,
            beat_unit,
            dots,
            per_minute: per_minute.map(|v| v as f64),
            placement: Placement::Unspecified,
        };
        let dir = Direction {
            placement: Placement::Above,
            tempo: Some(tempo_dir),
            ..Default::default()
        };
        state.add_event(Event::direction(dir));
    }
    i
}

/// Convert LilyPond duration number to beat unit string.
pub(super) fn ly_number_to_beat_unit(num: &str) -> NoteType {
    match num {
        "1" => NoteType::Whole,
        "2" => NoteType::Half,
        "8" => NoteType::Eighth,
        "16" => NoteType::Sixteenth,
        "32" => NoteType::ThirtySecond,
        "64" => NoteType::SixtyFourth,
        _ => NoteType::Quarter,
    }
}

/// The decoded text of a `string` node (see [`super::text::string_value`]).
pub(super) fn extract_string_value(state: &WalkState, node: Node) -> String {
    super::text::string_value(state.source, node)
}

/// The plain text of a markup block like `{ \italic dolce }`: its words and
/// strings (see [`super::text::markup_text`]).
pub(super) fn extract_markup_text(state: &WalkState, block: Node) -> String {
    super::text::markup_text(state.source, &[block])
}

/// Parse a `\with { ... }` expression block and extract known properties.
/// Returns a map of property name -> value (e.g. "instrumentName" -> "Violin").
pub(super) fn parse_with_block(
    state: &WalkState,
    block: Node,
) -> std::collections::HashMap<String, String> {
    let mut props = std::collections::HashMap::new();
    let mut cursor = block.walk();
    let children: Vec<Node> = block.children(&mut cursor).collect();
    let mut i = 0;
    while i < children.len() {
        let child = children[i];
        if child.kind() == "assignment_lhs" || child.kind() == "symbol" {
            let key = state.text(child).to_string();
            // Strip context prefix like "Staff."
            let prop_name = key
                .rsplit_once('.')
                .map(|(_, k)| k)
                .unwrap_or(&key)
                .to_string();
            i += 1;
            // Skip "="
            if i < children.len()
                && children[i].kind() == "punctuation"
                && state.text(children[i]) == "="
            {
                i += 1;
            }
            // Read value
            if i < children.len() {
                let val_node = children[i];
                let val = if val_node.kind() == "string" {
                    extract_string_value(state, val_node)
                } else if val_node.kind() == "embedded_scheme" {
                    let t = state.text(val_node).to_string();
                    t.trim_start_matches("#\"")
                        .trim_end_matches('"')
                        .trim_start_matches("#'")
                        .trim_start_matches('#')
                        .to_string()
                } else {
                    state.text(val_node).to_string()
                };
                props.insert(prop_name, val);
                i += 1;
                continue;
            }
        }
        i += 1;
    }
    props
}

/// Consume a `\mark` command with its argument.
/// Handles:
///   `\mark \markup { \musicglyph "scripts.coda" }`   → coda
///   `\mark \markup { \musicglyph "scripts.segno" }`  → segno
///   `\mark "D.C."` / `\mark "D.S. al Coda"` etc.     → da_capo / dal_segno
pub(super) fn consume_mark(state: &mut WalkState, children: &[Node], mut i: usize) -> usize {
    let Some(&node) = children.get(i) else {
        return i;
    };
    let rehearsal = |text: String| Direction {
        rehearsal: Some(crate::ir::direction::RehearsalMark { text }),
        ..Default::default()
    };
    let dir = match node.kind() {
        "escaped_word" if state.text(node) == "\\default" => {
            i += 1;
            state.mark_count += 1;
            Some(rehearsal(
                crate::ir::direction::RehearsalMark::lilypond_default(state.mark_count),
            ))
        }
        "unsigned_integer" | "embedded_scheme" => {
            // `\mark 3`, `\mark #3`: the third mark, C.
            let n = state
                .text(node)
                .trim_start_matches(['#', '$'])
                .parse::<u32>()
                .ok();
            i += 1;
            n.map(|n| {
                state.mark_count = n;
                rehearsal(crate::ir::direction::RehearsalMark::lilypond_default(n))
            })
        }
        "escaped_word" if state.text(node) == "\\markup" => {
            // \mark \markup { \musicglyph "scripts.coda" } is a coda sign;
            // any other markup is the mark's text.
            let block_text = children.get(i + 1).map(|b| state.text(*b)).unwrap_or("");
            let dir = if block_text.contains("scripts.coda") {
                Some(Direction {
                    coda: true,
                    ..Default::default()
                })
            } else if block_text.contains("scripts.segno") {
                Some(Direction {
                    segno: true,
                    ..Default::default()
                })
            } else {
                mark_text(state, children, i).map(rehearsal)
            };
            i = skip_markup(state, children, i + 1);
            dir
        }
        "string" => {
            // \mark "D.C." or \mark "D.S. al Coda", else a text mark
            let text = extract_string_value(state, node);
            i += 1;
            Some(if text.starts_with("D.S.") {
                Direction {
                    dal_segno: Some(text),
                    ..Default::default()
                }
            } else if text.starts_with("D.C.") {
                Direction {
                    da_capo: Some(text),
                    ..Default::default()
                }
            } else {
                rehearsal(text)
            })
        }
        _ => None,
    };
    if let Some(d) = dir {
        state.add_event(Event::direction(d));
    }
    i
}

/// The text of a string or `\markup` at `children[i]`.
pub(super) fn mark_text(state: &WalkState, children: &[Node], i: usize) -> Option<String> {
    let node = children.get(i)?;
    match node.kind() {
        "string" => Some(extract_string_value(state, *node)),
        "escaped_word" if state.text(*node) == "\\markup" => {
            let block = children.get(i + 1)?;
            let text = if block.kind() == "expression_block" {
                extract_markup_text(state, *block)
            } else {
                extract_string_value(state, *block)
            };
            (!text.is_empty()).then_some(text)
        }
        _ => None,
    }
}

/// Consume a `\override` command.
/// Recognises `Glissando.style = #'<style>` and sets pending state.
pub(super) fn consume_override(state: &mut WalkState, children: &[Node], mut i: usize) -> usize {
    // Collect tokens to build property path and value
    // Expected pattern: <symbol>.<symbol> = <scheme_value>
    // We read the raw text span from the first symbol through a few tokens.
    let start_i = i;
    let mut symbols: Vec<String> = Vec::new();
    let mut value = String::new();
    let mut saw_eq = false;

    // Consume up to ~10 tokens looking for the pattern
    let limit = (i + 10).min(children.len());
    while i < limit {
        let node = children[i];
        match node.kind() {
            "symbol" if !saw_eq => {
                symbols.push(state.text(node).to_string());
                i += 1;
            }
            // Property paths with 3+ components (e.g.
            // `Staff.NoteCollision.merge-differently-dotted`) parse as a
            // single assignment_lhs/property_expression node.
            "assignment_lhs" | "property_expression" if !saw_eq => {
                for component in state.text(node).split('.') {
                    symbols.push(component.trim().to_string());
                }
                i += 1;
            }
            "punctuation" => {
                let pt = punct_text(state, node);
                if pt == "." && !saw_eq {
                    i += 1; // skip dot in property path
                } else if pt == "=" {
                    saw_eq = true;
                    i += 1;
                } else {
                    break;
                }
            }
            _ if saw_eq => {
                // Whatever follows the "=" is the value — grab its raw text
                value = state.text(node).to_string();
                i += 1;
                if matches!(value.as_str(), "\\markup" | "\\markuplist") {
                    i = skip_markup(state, children, i);
                }
                break;
            }
            _ => break,
        }
    }

    // Check for known Glissando.style overrides (with or without context prefix)
    if saw_eq
        && symbols
            .windows(2)
            .any(|w| w[0] == "Glissando" && w[1] == "style")
    {
        // value is e.g. "#'dashed-line", "#'dotted-line", "#'trill"
        let style = value
            .trim_start_matches("#'")
            .trim_start_matches("#\u{2018}"); // curly quote edge case
        match style {
            "dashed-line" => state.pending_glissando_style = Some(LineType::Dashed),
            "dotted-line" => state.pending_glissando_style = Some(LineType::Dotted),
            "trill" => state.pending_slide = true,
            // `'line` is the default, and no writer draws `'zigzag`.
            _ => {}
        }
    }

    // If we didn't consume anything useful, at least advance past start
    if i == start_i {
        // Skip unknown override — jump past its remnants, but never past
        // nodes that carry music (a parallel_music or expression_block here
        // is the next bar, not part of the override).
        while i < children.len() {
            let node = children[i];
            match node.kind() {
                "escaped_word" | "symbol" | "expression_block" | "parallel_music" | "chord"
                | "named_context" | "dynamic" => break,
                _ => i += 1,
            }
        }
    }
    i
}

/// Check if an expression_block directly contains a `named_context` child
/// (i.e., `\new Staff`, `\new ChoirStaff`, etc., but NOT `\new Voice` or `\new Lyrics`).
pub(super) fn block_contains_named_context(state: &WalkState, block: Node) -> bool {
    let mut cursor = block.walk();
    for child in block.children(&mut cursor) {
        if child.kind() == "named_context" {
            let (context, _) = super::walk::extract_named_context(state, child);
            // Only part-creating or grouping contexts count
            if matches!(
                context.as_str(),
                "Staff" | "ChoirStaff" | "StaffGroup" | "GrandStaff" | "PianoStaff"
            ) {
                return true;
            }
        }
    }
    false
}

/// Check if a `\score { ... }` expression_block contains `\layout` and/or `\midi`.
/// Returns (has_layout, has_midi).
pub(super) fn score_block_output_types(state: &WalkState, block: Node) -> (bool, bool) {
    let mut has_layout = false;
    let mut has_midi = false;
    let mut cursor = block.walk();
    for child in block.children(&mut cursor) {
        if child.kind() == "escaped_word" {
            let text = state.text(child);
            if text == "\\layout" {
                has_layout = true;
            } else if text == "\\midi" {
                has_midi = true;
            }
        }
    }
    (has_layout, has_midi)
}

/// Parse a `\paper { ... }` block and populate `state.page_layout`.
pub(super) fn parse_paper_block(state: &mut WalkState, block: Node) {
    let mut layout = state.page_layout.take().unwrap_or(PageLayout {
        page_height: None,
        page_width: None,
        left_margin: None,
        right_margin: None,
        top_margin: None,
        bottom_margin: None,
        system_distance: None,
        top_system_distance: None,
        staff_size: None,
    });

    let mut cursor = block.walk();
    let children: Vec<Node> = block.children(&mut cursor).collect();
    let mut i = 0;

    while i < children.len() {
        let node = children[i];
        if node.kind() == "assignment_lhs" {
            // Extract the property name (may be compound like
            // "system-system-spacing.basic-distance")
            let key = state.text(node).trim().to_string();
            // Skip "=" punctuation and find the value
            let mut j = i + 1;
            while j < children.len() {
                let val_node = children[j];
                if val_node.kind() == "punctuation" && punct_text(state, val_node) == "=" {
                    j += 1;
                    continue;
                }
                // The value could be an unsigned_integer/decimal followed by a
                // unit (`\cm`, `\mm`, `\in`) or a scheme expression like `#15.0`.
                let mut raw = state.text(val_node).to_string();
                let mut unit_scale = 1.0f64;
                if let Some(next_node) = children.get(j + 1).filter(|n| n.kind() == "escaped_word")
                {
                    match state.text(*next_node) {
                        "\\mm" => {
                            unit_scale = 0.1;
                            j += 1;
                        }
                        "\\in" => {
                            unit_scale = 2.54;
                            j += 1;
                        }
                        "\\cm" => {
                            j += 1;
                        }
                        _ => {}
                    }
                }
                if raw.contains("\\mm") {
                    unit_scale = 0.1;
                    raw = raw.replace("\\mm", "");
                } else if raw.contains("\\in") {
                    unit_scale = 2.54;
                    raw = raw.replace("\\in", "");
                } else if raw.contains("\\cm") {
                    raw = raw.replace("\\cm", "");
                }
                let cleaned = raw.trim_start_matches('#').trim();
                if let Ok(v) = cleaned.parse::<f64>() {
                    let v_cm = v * unit_scale;
                    match key.as_str() {
                        "paper-height" => layout.page_height = Some(v_cm),
                        "paper-width" => layout.page_width = Some(v_cm),
                        "left-margin" => layout.left_margin = Some(v_cm),
                        "right-margin" => layout.right_margin = Some(v_cm),
                        "top-margin" => layout.top_margin = Some(v_cm),
                        "bottom-margin" => layout.bottom_margin = Some(v_cm),
                        _ => {
                            if key.contains("system-system-spacing") {
                                layout.system_distance = Some(v);
                            } else if key.contains("top-system-spacing") {
                                layout.top_system_distance = Some(v);
                            }
                        }
                    }
                }
                i = j;
                break;
            }
        }
        i += 1;
    }

    state.page_layout = Some(layout);
}

/// Parse a fraction string like "4/4" into (numerator, denominator). A zero
/// denominator is `None`: every caller would build a ratio from it.
pub(super) fn parse_fraction(text: &str) -> Option<(u32, u32)> {
    let parts: Vec<&str> = text.split('/').collect();
    if parts.len() == 2 {
        let num = parts[0].parse::<u32>().ok()?;
        let den = parts[1].parse::<u32>().ok()?;
        Some((num, den))
    } else {
        None
    }
}

/// Parse `#(ly:make-moment N D)` from a Scheme expression text.
/// Returns (numerator, denominator) if successful, a zero denominator included.
pub(super) fn parse_ly_make_moment(text: &str) -> Option<(u32, u32)> {
    let (num, den) = parse_ly_make_moment_signed(text)?;
    Some((u32::try_from(num).ok()?, den))
}

/// [`parse_ly_make_moment`] with a sign: `#(ly:make-moment -1/8)` or
/// `#(ly:make-moment -1 8)`, as a `measurePosition` may be.
pub(super) fn parse_ly_make_moment_signed(text: &str) -> Option<(i64, u32)> {
    // Text looks like: #(ly:make-moment 3 4) or #(ly:make-moment 3/4)
    let inner = text.trim_start_matches('#').trim();
    let inner = inner.strip_prefix('(')?.strip_suffix(')')?;
    let inner = inner.trim();
    if !inner.starts_with("ly:make-moment") {
        return None;
    }
    let args = inner.strip_prefix("ly:make-moment")?.trim();
    let (negative, args) = match args.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, args),
    };
    // Try "N D" format first
    let parts: Vec<&str> = args.split_whitespace().collect();
    let (num, den) = if parts.len() == 2 {
        (parts[0].parse::<u32>().ok()?, parts[1].parse::<u32>().ok()?)
    } else {
        // Try "N/D" format
        parse_fraction(args)?
    };
    let num = i64::from(num);
    Some((if negative { -num } else { num }, den))
}

/// The string of a Scheme string literal like `#"flute"`, escapes decoded;
/// `None` for any other Scheme value.
pub(super) fn extract_scheme_string(text: &str) -> Option<String> {
    super::text::scheme_string(text)
}

/// Build a Chord from a `chord` node (< ... >).
///
/// LilyPond relative-mode chord semantics (from quickly `relative.py`):
///   - Within a chord, each note is relative to the **previous** note (stack).
///   - After the chord, `prev_pitch` resets to the chord's **first** pitch.
pub(super) fn build_chord(state: &mut WalkState, chord_node: Node, dur: Duration) -> Chord {
    let mut notes = Vec::new();
    let mut cursor = chord_node.walk();
    let children: Vec<Node> = chord_node.children(&mut cursor).collect();
    let mut i = 0;
    let mut first_pitch: Option<Pitch> = None;

    while i < children.len() {
        let child = children[i];
        if child.kind() == "symbol" {
            let sym = state.text(child);
            let pitch = if state.drum_mode > 0 {
                // A drum chord (`<bd hh>`): absolute, and no reference for
                // `\relative`.
                state.drum_pitch(sym).inspect(|_| i += 1)
            } else if let Some((step, alter)) = parse_pitch_name(sym, state.language) {
                i += 1;
                let octave_marks = consume_octave_marks(state, &children, &mut i);
                let acc_display = consume_accidental_marks(state, &children, &mut i);
                let check = consume_octave_check(state, &children, &mut i);
                let mut pitch = state.resolve_pitch(step, alter, octave_marks, check);
                pitch.accidental = acc_display;
                first_pitch.get_or_insert(pitch);
                Some(pitch)
            } else {
                None
            };
            if let Some(pitch) = pitch {
                let mut note = Note::new(pitch, dur.clone());
                // A member's own post-events: `<dis-4-!>`, `<c~ e>`.
                let attachments = consume_attachments(state, &children, &mut i);
                super::apply::apply_note_attachments(state, &mut note, &attachments);
                notes.push(note);
                continue;
            }
        }
        i += 1;
    }
    // After a chord, the next note is relative to the chord's first pitch.
    if let Some(fp) = first_pitch {
        if state.in_relative {
            state.prev_pitch = Some(fp);
        }
    }
    Chord::new(dur, notes)
}

/// The grace notes and chords of a `{ ... }` block (nested blocks too),
/// each with its marks, not yet pushed.
pub(super) fn parse_grace_block(state: &mut WalkState, block: Node) -> Vec<VoiceElement> {
    let mut cursor = block.walk();
    let children: Vec<Node> = block.children(&mut cursor).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < children.len() {
        match children[i].kind() {
            "symbol" | "chord" => {
                let before = i;
                out.extend(grace_one(state, &children, &mut i));
                if i > before {
                    continue;
                }
            }
            "expression_block" => out.extend(parse_grace_block(state, children[i])),
            _ => {}
        }
        i += 1;
    }
    out
}

/// One unbraced grace note or chord at `children[*i]`, with its marks.
pub(super) fn grace_one(
    state: &mut WalkState,
    children: &[Node],
    i: &mut usize,
) -> Vec<VoiceElement> {
    let Some(&node) = children.get(*i) else {
        return Vec::new();
    };
    match node.kind() {
        "symbol" => {
            let Some((step, alter)) = parse_pitch_name(state.text(node), state.language) else {
                return Vec::new();
            };
            *i += 1;
            let octave_marks = consume_octave_marks(state, children, i);
            let acc_display = consume_accidental_marks(state, children, i);
            let check = consume_octave_check(state, children, i);
            let dur = consume_duration(state, children, i);
            let attachments = consume_attachments(state, children, i);
            let mut pitch = state.resolve_pitch(step, alter, octave_marks, check);
            pitch.accidental = acc_display;
            let mut note = Note::new(pitch, dur);
            super::apply::apply_note_attachments(state, &mut note, &attachments);
            vec![VoiceElement::Note(Box::new(note))]
        }
        "chord" => {
            *i += 1;
            let dur = consume_duration(state, children, i);
            let attachments = consume_attachments(state, children, i);
            let mut chord = build_chord(state, node, dur);
            super::apply::apply_chord_attachments(state, &mut chord, &attachments);
            // A one-note chord (`<gisis-1>`, for its fingering) is a note.
            if chord.notes.len() == 1 {
                let note = chord.notes.remove(0);
                vec![VoiceElement::Note(Box::new(note))]
            } else {
                vec![VoiceElement::Chord(chord)]
            }
        }
        _ => Vec::new(),
    }
}

/// Whether a `\xxx` string is a known dynamic marking.
pub(super) fn is_dynamic_name(text: &str) -> bool {
    matches!(
        text,
        "\\ppppp"
            | "\\pppp"
            | "\\ppp"
            | "\\pp"
            | "\\p"
            | "\\mp"
            | "\\mf"
            | "\\f"
            | "\\ff"
            | "\\fff"
            | "\\ffff"
            | "\\fffff"
            | "\\fp"
            | "\\sf"
            | "\\sfz"
            | "\\sff"
            | "\\sp"
            | "\\spp"
            | "\\rfz"
            | "\\fz"
            | "\\sfp"
            | "\\n"
    )
}
