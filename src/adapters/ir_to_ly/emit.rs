//! Measure, voice element, note/chord/rest emission.

use crate::ir::articulation::{
    ArticulationType, BeamValue, OrnamentType, StartStop, TupletDisplay,
};
use crate::ir::duration::{Duration, Frac};
use crate::ir::language::{PitchLanguage, PitchMode};
use crate::ir::note::{ArpeggioType, Chord, LineType, Note, Rest, StemDirection, VoiceElement};
use crate::ir::pitch::Pitch;
use crate::ir::voice::Voice;
use crate::ir::Part;

use super::maps::{
    articulation_to_ly, clef_to_ly, duration_to_ly, key_to_ly, length_to_ly, ornament_to_ly,
    pitch_to_ly, tempo_to_ly, time_to_ly, tremolo_suffix,
};
use crate::ir::direction::EndingType;
use crate::ir::direction::OctaveShiftType;

/// Persistent state across measure boundaries during LilyPond emission.
#[derive(Default)]
pub(super) struct EmitState {
    pub(super) prev_pitch: Option<Pitch>,
    pub(super) auto_beam_off: bool,
    pub(super) in_melisma: bool,
    /// Graces ending a bar: they lead to the next bar's first note, so they
    /// are written after its bar check (a bar check between two grace
    /// groups aborts LilyPond).
    pub(super) grace_carry: Option<String>,
    /// The main voice's stem command in force (none: LilyPond's own).
    pub(super) stem: Option<StemDirection>,
    /// `\mark \default` marks written so far.
    pub(super) marks: u32,
}

/// A bar's marks for its first voice, by place in the bar: commands
/// written before the note there (`\\mark`, `\\tempo`, `\\break`) and
/// post-events after it (dynamics, hairpins, text).
#[derive(Default)]
struct Marks {
    before: std::collections::BTreeMap<Frac, Vec<String>>,
    after: std::collections::BTreeMap<Frac, Vec<String>>,
}

/// Extract the tuplet display hint from a voice element, if present.
fn element_tuplet(elem: &VoiceElement) -> Option<&TupletDisplay> {
    match elem {
        VoiceElement::Note(n) => n.tuplet.as_ref(),
        VoiceElement::Chord(c) => c.notes.first().and_then(|n| n.tuplet.as_ref()),
        VoiceElement::Rest(r) => r.tuplet.as_ref(),
    }
}

/// Extract the tuplet ratio (actual, normal) from a voice element's duration.
fn element_tuplet_ratio(elem: &VoiceElement) -> (u8, u8) {
    let dur = match elem {
        VoiceElement::Note(n) => &n.duration,
        VoiceElement::Rest(r) => &r.duration,
        VoiceElement::Chord(c) => &c.duration,
    };
    (dur.tuplet_actual, dur.tuplet_normal)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_measures(
    part: &Part,
    lang: PitchLanguage,
    mode: PitchMode,
    staff_filter: Option<u8>,
    lead: Option<u8>,
    partial_dur: Option<&Duration>,
    meters: &[Frac],
    relative_ref: Option<&Pitch>,
    indent: usize,
    lines: &mut Vec<String>,
) {
    let pad = " ".repeat(indent);
    let mut emit_state = EmitState::default();
    // The stems LilyPond draws by itself: a stem command only where the
    // source's differ.
    let defaults = crate::ir::beams::default_stems(part);
    // In relative mode the body is wrapped in `\relative REF { … }` (REF is the
    // part's first pitch, chosen in parts.rs). The first note's octave marks must
    // be computed relative to REF, not absolute — otherwise `\relative a' { a' }`
    // re-parses an octave high. Seeding prev_pitch with REF makes the first note
    // (== REF for staff 1) emit with no spurious octave tick.
    if mode == PitchMode::Relative {
        emit_state.prev_pitch = relative_ref.cloned();
    }
    let mut is_first_measure = true;

    // Repeat-brace balancing. `repeat_depth` counts open `\repeat volta {` blocks
    // (the non-alternative ones); `section_start` marks where the current section
    // began in `lines`, so a backward repeat with no matching forward `|:` (a
    // MusicXML repeat-to-top) can be wrapped retroactively instead of emitting an
    // unmatched `}` that truncates the variable and drops every later note.
    let mut repeat_depth: i32 = 0;
    let mut section_start = lines.len();
    // True between `\alternative {` and its closing `}`. The block is closed
    // when a measure arrives that neither starts another ending nor continues
    // an open (multi-measure) ending — not by the backward repeat on ending 1,
    // which is implicit in LilyPond's \alternative semantics.
    let mut in_alternative = false;
    // Number of the ending whose `{` (left "start" barline) is open, until its
    // `}` (right "stop"/"discontinue" barline) — endings may span several
    // measures, and merged multi-voice parts may carry redundant start/stop
    // markers on every measure of an ending.
    let mut open_ending: Option<u8> = None;

    // Ending-start marker of a measure's left barline, if any.
    let ending_start_of = |m: &crate::ir::measure::Measure| -> Option<u8> {
        m.left_barline
            .as_ref()
            .filter(|bl| bl.ending_type == Some(EndingType::Start))
            .and_then(|bl| bl.ending_number)
    };

    for (mi, measure) in part.measures.iter().enumerate() {
        let starts_ending = ending_start_of(measure).is_some();
        if in_alternative && open_ending.is_none() && !starts_ending {
            lines.push(format!("{pad}}}"));
            in_alternative = false;
            section_start = lines.len();
        }
        // What the bar sets (partial, key, time, clef, marks, breaks) goes
        // inside a repeat or an alternative opening here: between two
        // alternatives LilyPond reads it as one more.
        let pre_start = lines.len();
        // Anacrusis: emit \partial before first measure
        if is_first_measure {
            if let Some(dur) = partial_dur {
                lines.push(format!("{pad}\\partial {}", length_to_ly(dur)));
            }
            is_first_measure = false;
        }

        // Attributes
        if let Some(attrs) = &measure.attributes {
            if let Some(key) = &attrs.key {
                lines.push(format!("{pad}{}", key_to_ly(key, lang)));
            }
            if let Some(ts) = &attrs.time {
                lines.push(format!("{pad}{}", time_to_ly(ts)));
            }
            // What a written c' sounds (absolute, outside `\relative`).
            if let Some(t) = &attrs.transpose {
                let p = pitch_to_ly(&t.sounding_c(), lang, None, PitchMode::Absolute);
                lines.push(format!("{pad}\\transposition {p}"));
            }
            // Clef for our staff
            let staff_num = staff_filter.unwrap_or(1);
            if let Some(clef) = attrs.clefs.get(&staff_num) {
                lines.push(format!("{pad}{}", clef_to_ly(clef)));
            } else if staff_filter.is_none() {
                // Single-staff: emit first clef
                if let Some(clef) = attrs.clefs.values().next() {
                    lines.push(format!("{pad}{}", clef_to_ly(clef)));
                }
            }
        }

        // A bar that is not as long as its meter (an unmarked pickup, a bar
        // split around a repeat, MuseScore's bars of their own length) says
        // how long it is, after its `\time`: its bar check failed otherwise
        // and, after a pickup, every later bar line was out of place.
        let bar_len = measure.content_length();
        let opening_pickup = mi == 0 && partial_dur.is_some();
        if bar_len > Frac::from_integer(0)
            && meters.get(mi).is_some_and(|meter| *meter != bar_len)
            && !measure.senza_misura
            && !opening_pickup
        {
            let len = length_to_ly(&Duration::new(bar_len));
            lines.push(format!("{pad}\\partial {len}"));
        }

        // Score-wide marks (tempo, rehearsal marks, D.C., breaks) go in the
        // part's first staff only, a staff's own marks in that staff: a piano
        // part's tempo was written into both staves and read back twice.
        let first_staff = staff_filter.is_none_or(|s| s == 1);
        let mut marks = Marks::default();
        for dir in &measure.directions {
            let at = dir.offset;
            if first_staff {
                let before = marks.before.entry(at).or_default();
                if let Some(tempo) = &dir.tempo {
                    before.push(tempo_to_ly(tempo));
                }
                // `\mark \default` where it prints the mark's text, else
                // the text.
                if let Some(r) = &dir.rehearsal {
                    before.push(super::helpers::rehearsal_to_ly(
                        &r.text,
                        &mut emit_state.marks,
                    ));
                }
                if dir.coda {
                    before.push("\\mark \\markup { \\musicglyph \"scripts.coda\" }".to_string());
                }
                if dir.segno {
                    before.push("\\mark \\markup { \\musicglyph \"scripts.segno\" }".to_string());
                }
                for text in dir.da_capo.iter().chain(&dir.dal_segno) {
                    let text = super::helpers::escape_ly_string(text);
                    before.push(format!("\\mark \"{text}\""));
                }
                if let Some(lb) = &dir.layout_break {
                    before.push(
                        match lb {
                            crate::ir::direction::LayoutBreakType::System => "\\break",
                            crate::ir::direction::LayoutBreakType::Page => "\\pageBreak",
                            crate::ir::direction::LayoutBreakType::Section => "\\section",
                        }
                        .to_string(),
                    );
                }
            }
            if staff_filter.is_some_and(|sf| dir.staff.max(1) != sf) {
                continue;
            }
            if let Some(clef) = &dir.clef {
                marks.before.entry(at).or_default().push(clef_to_ly(clef));
            }
            // `\ottava` is music, before the note the shift starts or ends
            // at: after a note, it shifted one note late, and glued to the
            // note's next post-event Guile read `#1\pp` as one token.
            if let Some(oct) = &dir.octave_shift {
                if oct.shift_type != OctaveShiftType::Continue {
                    let cmd = format!("\\ottava #{}", oct.octaves());
                    marks.before.entry(at).or_default().push(cmd);
                }
            }
            // Dynamics, wedges, text, pedal must attach to a note
            let mut parts: Vec<String> = Vec::new();
            if let Some(dyn_mark) = &dir.dynamic {
                parts.push(super::maps::dynamic_to_ly(&dyn_mark.sign));
            }
            if let Some(wedge) = &dir.wedge {
                let cmd = super::maps::wedge_to_ly(wedge.wedge_type);
                if !cmd.is_empty() {
                    parts.push(cmd.to_string());
                }
            }
            if let Some(text) = &dir.text {
                if !text.text.is_empty() {
                    let dir_char = match dir.placement {
                        crate::ir::articulation::Placement::Above => "^",
                        crate::ir::articulation::Placement::Below => "_",
                        crate::ir::articulation::Placement::Unspecified => "^",
                    };
                    parts.push(format!(
                        "{dir_char}\\markup {{ \"{}\" }}",
                        super::helpers::escape_ly_string(&text.text)
                    ));
                }
            }
            if let Some(pedal) = &dir.pedal {
                let cmd = super::maps::pedal_to_ly(pedal.pedal_type);
                if !cmd.is_empty() {
                    parts.push(cmd.to_string());
                }
            }
            marks.after.entry(at).or_default().extend(parts);
        }
        marks.before.retain(|_, v| !v.is_empty());
        marks.after.retain(|_, v| !v.is_empty());

        let pre = lines.split_off(pre_start);
        // Left barline
        if let Some(bl) = &measure.left_barline {
            if bl.repeat_direction.is_some() && bl.ending_number.is_none() {
                let times = bl.repeat_times.unwrap_or(2);
                lines.push(format!("{pad}\\repeat volta {times} {{"));
                repeat_depth += 1;
            }
            if bl.ending_number.is_some() && bl.ending_type == Some(EndingType::Start) {
                if !in_alternative {
                    // Close the repeat body and open \alternative. If no
                    // forward `|:` was ever emitted (repeat from the top of
                    // the section, e.g. MusicXML with endings but no forward
                    // repeat), wrap the section retroactively instead of
                    // pushing a stray unmatched `}`.
                    if repeat_depth > 0 {
                        lines.push(format!("{pad}}}"));
                        repeat_depth -= 1;
                    } else {
                        let times = bl.repeat_times.unwrap_or(2);
                        lines.insert(section_start, format!("{pad}\\repeat volta {times} {{"));
                        lines.push(format!("{pad}}}"));
                    }
                    lines.push(format!("{pad}\\alternative {{"));
                    in_alternative = true;
                }
                // Open this alternative's block — unless one is already open
                // (a redundant re-start marker inside a multi-measure ending).
                if open_ending.is_none() {
                    lines.push(format!("{pad}  {{"));
                    open_ending = bl.ending_number;
                }
            }
        }
        lines.extend(pre);

        // Voices
        let mut voices: Vec<(&Voice, &Voice)> = super::bar_voices(measure, staff_filter, lead)
            .into_iter()
            .map(|i| (&measure.voices[i], &defaults.measures[mi].voices[i]))
            .collect();
        // The staff's bar lasts what the part's does. A staff with no voice
        // in the bar skips it (with the marks that fall there); written as
        // nothing, the staff's later music came a bar early.
        let silent;
        if voices.is_empty() && bar_len > Frac::from_integer(0) {
            let staff = staff_filter.unwrap_or(1);
            silent = Voice {
                number: 1,
                elements: vec![VoiceElement::spacer(bar_len, 1, staff)],
            };
            voices.push((&silent, &silent));
        }
        let staff_len = voices.iter().map(|(v, _)| v.length()).max();

        if voices.len() <= 1 {
            if let Some(&(voice, default)) = voices.first() {
                emit_voice_elements(
                    voice,
                    default,
                    None,
                    lang,
                    mode,
                    &mut emit_state,
                    &pad,
                    &marks,
                    lines,
                );
            }
        } else {
            // Multi-voice: `<< { } \\ { } >>`. With lyrics, the voice they
            // follow goes on through the bar and the others are new voices:
            // every `\\` voice is new, and lyrics skip it.
            lines.push(format!("{pad}<<"));
            let no_marks = Marks::default();
            for (i, &(voice, default)) in voices.iter().enumerate() {
                if lead.is_some() {
                    let cmd = ["\\voiceOne", "\\voiceTwo", "\\voiceThree", "\\voiceFour"][i.min(3)];
                    let new = if i > 0 { "\\new Voice " } else { "" };
                    lines.push(format!("{pad}  {new}{{ {cmd}"));
                } else {
                    if i > 0 {
                        lines.push(format!("{pad}  \\\\"));
                    }
                    lines.push(format!("{pad}  {{"));
                }
                let inner_pad = format!("{pad}    ");
                // Only attach directions to the first voice
                let marks_for_voice = if i == 0 { &marks } else { &no_marks };
                emit_voice_elements(
                    voice,
                    default,
                    Some(i),
                    lang,
                    mode,
                    &mut emit_state,
                    &inner_pad,
                    marks_for_voice,
                    lines,
                );
                // Only a lone voice carries graces on.
                if let Some(g) = emit_state.grace_carry.take() {
                    lines.push(format!("{inner_pad}{g}"));
                }
                lines.push(format!("{pad}  }}"));
            }
            lines.push(format!("{pad}>>"));
            if lead.is_some() {
                lines.push(format!("{pad}\\oneVoice"));
            }
        }
        // And one whose voices stop before the bar's end skips the rest.
        if let Some(missing) = staff_len
            .map(|l| bar_len - l)
            .filter(|m| *m > Frac::from_integer(0))
        {
            let len = length_to_ly(&Duration::new(missing));
            lines.push(format!("{pad}s{len}"));
        }

        // Right barline
        let mut checked = false;
        if let Some(bl) = &measure.right_barline {
            if bl.ending_number.is_some() {
                // Close this alternative's block — unless the next measure
                // re-starts the same ending (redundant markers on every
                // measure of a merged multi-voice ending). The backward
                // repeat on ending 1 is implicit in \alternative.
                let next_continues_same = open_ending.is_some()
                    && part.measures.get(mi + 1).and_then(ending_start_of) == open_ending;
                if matches!(
                    bl.ending_type,
                    Some(EndingType::Stop | EndingType::Discontinue)
                ) && open_ending.is_some()
                    && !next_continues_same
                {
                    // The bar check goes inside: between the alternatives
                    // LilyPond would count it as one more.
                    if measure.number > 0 {
                        lines.push(format!("{pad}| % {}", measure.number));
                        checked = true;
                    }
                    lines.push(format!("{pad}  }}"));
                    open_ending = None;
                }
            } else if bl.repeat_direction.is_some() {
                if repeat_depth > 0 {
                    // Matching close for a forward `|:` opened earlier.
                    lines.push(format!("{pad}}}"));
                    repeat_depth -= 1;
                } else {
                    // Backward repeat with no forward `|:` = repeat from the top
                    // of the section. Wrap the section retroactively rather than
                    // emit an unmatched `}` (which truncated the variable and lost
                    // every later note). LilyPond ignores indentation, so the
                    // inserted opener needs no re-flow.
                    let times = bl.repeat_times.unwrap_or(2);
                    lines.insert(section_start, format!("{pad}\\repeat volta {times} {{"));
                    lines.push(format!("{pad}}}"));
                    // Anything after this is a new section.
                    section_start = lines.len();
                }
            } else {
                let bar_cmd = match bl.style {
                    crate::ir::direction::BarlineType::Final => Some("\\bar \"|.\""),
                    crate::ir::direction::BarlineType::Double => Some("\\bar \"||\""),
                    crate::ir::direction::BarlineType::Dashed => Some("\\bar \"!\""),
                    crate::ir::direction::BarlineType::Dotted => Some("\\bar \";\""),
                    crate::ir::direction::BarlineType::Tick => Some("\\bar \"'\""),
                    crate::ir::direction::BarlineType::Short => Some("\\bar \",\""),
                    crate::ir::direction::BarlineType::RepeatBoth => Some("\\bar \":|.|:\""),
                    _ => None,
                };
                if let Some(cmd) = bar_cmd {
                    lines.push(format!("{pad}{cmd}"));
                }
            }
        }

        // Measure separator comment
        if measure.number > 0 && !checked {
            lines.push(format!("{pad}| % {}", measure.number));
        }
    }

    if let Some(g) = emit_state.grace_carry.take() {
        lines.push(format!("{pad}{g}"));
    }

    // Close a still-open ending and \alternative (part ends on the last ending).
    if open_ending.is_some() {
        lines.push(format!("{pad}  }}"));
    }
    if in_alternative {
        lines.push(format!("{pad}}}"));
    }
    // Close any forward `|:` that never got a matching backward repeat (e.g. a
    // MusicXML forward repeat with no end), so the variable's braces stay
    // balanced instead of leaving an unmatched `{`.
    while repeat_depth > 0 {
        lines.push(format!("{pad}}}"));
        repeat_depth -= 1;
    }
}

/// One voice's music in a bar: `default` is the voice as LilyPond would
/// stem it, `branch` its place in a `<< \\ >>` block (`None` for the main
/// voice).
#[allow(clippy::too_many_arguments)]
fn emit_voice_elements(
    voice: &Voice,
    default: &Voice,
    branch: Option<usize>,
    lang: PitchLanguage,
    mode: PitchMode,
    state: &mut EmitState,
    pad: &str,
    marks: &Marks,
    lines: &mut Vec<String>,
) {
    let dir_at_offset = &marks.after;
    // Commands go before the note at their place (before its graces); those
    // at the bar's start before graces carried from the bar before too.
    let mut commands = marks.before.iter().peekable();
    let mut tokens: Vec<String> = Vec::new();
    while let Some((_, c)) = commands.next_if(|(at, _)| **at <= Frac::from_integer(0)) {
        tokens.extend(c.iter().cloned());
    }
    tokens.extend(state.grace_carry.take());
    let mut in_tuplet = false;
    let mut open_ratio: (u8, u8) = (1, 1);
    // Open duration-ratio tuplet (actual, normal) for elements that carry a
    // tuplet ratio in their Duration but no explicit TupletDisplay — see the
    // fallback below.
    let mut dur_tuplet: Option<(u8, u8)> = None;
    // The stem command in force: the main voice's carries on from bar to
    // bar; a `\\` voice starts at its own direction, which `reset` restores.
    let mut current_stem = match branch {
        None => state.stem.take(),
        Some(_) => None,
    };
    let reset = match branch {
        None => "\\stemNeutral",
        Some(k) if k % 2 == 0 => "\\stemUp",
        Some(_) => "\\stemDown",
    };

    // Running position in the bar, in wholes (grace notes take none).
    let mut fwd_pos = Frac::from_integer(0);
    // Index in `tokens` of the most recent non-grace note/chord token (for
    // `\melismaEnd` and `\afterGrace` wrapping).
    let mut last_note_token: Option<usize> = None;

    // Helper: collect direction strings whose offset matches `pos` and return
    // them concatenated (to append after a note token).
    let dirs_at = |pos: Frac| -> String {
        if let Some(parts) = dir_at_offset.get(&pos) {
            parts.join("")
        } else {
            String::new()
        }
    };

    let mut idx = 0;
    while idx < voice.elements.len() {
        let elem = &voice.elements[idx];
        while let Some((_, c)) = commands.next_if(|(at, _)| **at <= fwd_pos) {
            tokens.extend(c.iter().cloned());
        }

        // Two-note tremolo: a start note paired with the following stop note
        // emits `\repeat tremolo N { a b }` (both consumed together).
        if let VoiceElement::Note(n1) = elem {
            if n1.two_note_tremolo && n1.tremolo_start {
                if let Some(VoiceElement::Note(n2)) = voice.elements.get(idx + 1) {
                    if n2.two_note_tremolo && !n2.tremolo_start {
                        if let Some((token, last_pitch)) =
                            two_note_tremolo_to_ly(n1, n2, lang, mode, state.prev_pitch.as_ref())
                        {
                            let suffix = dirs_at(fwd_pos);
                            tokens.push(if suffix.is_empty() {
                                token
                            } else {
                                format!("{token}{suffix}")
                            });
                            state.prev_pitch = Some(last_pitch);
                            fwd_pos += n1.duration.actual_duration();
                            fwd_pos += n2.duration.actual_duration();
                            idx += 2;
                            continue;
                        }
                    }
                }
            }
        }

        // Duration-ratio tuplet fallback. Elements carrying a tuplet ratio in
        // their Duration but no explicit TupletDisplay (imported from MIDI, or
        // from MusicXML `<time-modification>` with no `<tuplet>` bracket) still
        // need a `\tuplet a/b { … }` wrapper — otherwise three triplet eighths
        // print as three plain eighths and overfill the bar (invalid LilyPond).
        // Group consecutive same-ratio elements into one wrapper. Skipped while
        // an explicit TupletDisplay tuplet is open (it manages its own braces).
        // An open tuplet ends before an element outside its ratio (a
        // one-element tuplet, `\tuplet 4/2 { r1 } la4`, has no stop mark).
        let grace = elem.is_grace();
        if in_tuplet && !grace && element_tuplet_ratio(elem) != open_ratio {
            tokens.push("}".to_string());
            in_tuplet = false;
        }
        if !in_tuplet && element_tuplet(elem).is_none() {
            let (actual, normal) = element_tuplet_ratio(elem);
            let desired = if actual != normal && actual != 0 && normal != 0 {
                Some((actual, normal))
            } else {
                None
            };
            if desired != dur_tuplet {
                if dur_tuplet.is_some() {
                    tokens.push("}".to_string());
                }
                if let Some((a, b)) = desired {
                    tokens.push(format!("\\tuplet {a}/{b} {{"));
                }
                dur_tuplet = desired;
            }
        }

        // Check for tuplet start
        if let Some(td) = element_tuplet(elem) {
            if td.tuplet_type == StartStop::Start && !in_tuplet {
                // An explicit tuplet supersedes any open duration-ratio wrapper.
                if dur_tuplet.is_some() {
                    tokens.push("}".to_string());
                    dur_tuplet = None;
                }
                let (actual, normal) = element_tuplet_ratio(elem);
                tokens.push(format!("\\tuplet {actual}/{normal} {{"));
                in_tuplet = true;
                open_ratio = (actual, normal);
            }
        }

        // Collect any directions that should attach at the current position.
        let dir_suffix = dirs_at(fwd_pos);

        // A stem command where the source's stem isn't LilyPond's own
        // (grace notes keep theirs: up, or their voice's).
        let graced = elem.notes().first().is_some_and(|n| n.is_grace);
        if !matches!(elem, VoiceElement::Rest(_)) && !graced {
            let source = crate::ir::beams::stem_of(elem);
            let own = default
                .elements
                .get(idx)
                .and_then(crate::ir::beams::stem_of);
            let want = source.filter(|s| {
                matches!(s, StemDirection::Up | StemDirection::Down) && Some(*s) != own
            });
            if want != current_stem {
                tokens.push(
                    match want {
                        Some(StemDirection::Up) => "\\stemUp",
                        Some(StemDirection::Down) => "\\stemDown",
                        _ => reset,
                    }
                    .to_string(),
                );
                current_stem = want;
            }
        }

        // Emit \autoBeamOff / \autoBeamOn state changes
        if let VoiceElement::Note(note) = elem {
            if note.no_auto_beam && !state.auto_beam_off && !note.is_grace {
                tokens.push("\\autoBeamOff".to_string());
                state.auto_beam_off = true;
            } else if !note.no_auto_beam && state.auto_beam_off && !note.is_grace {
                tokens.push("\\autoBeamOn".to_string());
                state.auto_beam_off = false;
            }
        }

        match elem {
            VoiceElement::Note(note) => {
                // Glissando style override (must precede the note)
                if note.glissando == Some(StartStop::Start) {
                    if let Some(lt) = &note.glissando_line_type {
                        let style = match lt {
                            LineType::Dashed => Some("dashed-line"),
                            LineType::Dotted => Some("dotted-line"),
                            LineType::Wavy => Some("trill"),
                            LineType::Solid => None,
                        };
                        if let Some(s) = style {
                            tokens.push(format!("\\once \\override Glissando.style = #'{s}"));
                        }
                    }
                }
                let mut token = note_to_ly(note, lang, mode, state.prev_pitch.as_ref());
                if !dir_suffix.is_empty() {
                    token = format!("{token}{dir_suffix}");
                }
                // Append \melisma / \melismaEnd state changes to the note token
                if !note.is_grace {
                    if note.in_melisma && !state.in_melisma {
                        token = format!("{token}\\melisma");
                        state.in_melisma = true;
                    } else if !note.in_melisma && state.in_melisma {
                        // \melismaEnd goes on the last melisma note -- patch the
                        // previous note token (or the previous bar's last note).
                        if let Some(prev_idx) = last_note_token {
                            tokens[prev_idx].push_str("\\melismaEnd");
                        } else if let Some(prev_line) = lines.iter_mut().rev().find(|l| {
                            let t = l.trim();
                            !t.is_empty() && !t.starts_with('|') && !t.starts_with('\\')
                        }) {
                            prev_line.push_str("\\melismaEnd");
                        }
                        state.in_melisma = false;
                    }
                }
                state.prev_pitch = Some(note.pitch);
                fwd_pos += elem.metric_duration();
                if note.is_grace && note.after_grace {
                    push_after_grace(&mut tokens, last_note_token, token);
                } else if note.is_grace {
                    push_grace(&mut tokens, token);
                } else {
                    last_note_token = Some(tokens.len());
                    tokens.push(token);
                }
            }
            VoiceElement::Rest(rest) => {
                let mut token = rest_to_ly(rest);
                if !dir_suffix.is_empty() {
                    token = format!("{token}{dir_suffix}");
                }
                fwd_pos += elem.metric_duration();
                tokens.push(token);
            }
            VoiceElement::Chord(chord) => {
                // Arpeggio direction / style override (must precede the chord)
                if let Some(arp) = &chord.arpeggio {
                    match arp {
                        ArpeggioType::Up => {
                            tokens.push("\\arpeggioArrowUp".to_string());
                        }
                        ArpeggioType::Down => {
                            tokens.push("\\arpeggioArrowDown".to_string());
                        }
                        ArpeggioType::NonArpeggio => {
                            tokens.push("\\arpeggioBracket".to_string());
                        }
                    }
                }
                let is_grace = chord.notes.first().is_some_and(|n| n.is_grace);
                let is_after_grace = chord.notes.first().is_some_and(|n| n.after_grace);
                let is_slash = chord.notes.first().is_some_and(|n| n.grace_slash);
                let (mut token, first_pitch) =
                    chord_to_ly(chord, lang, mode, state.prev_pitch.as_ref());
                if !dir_suffix.is_empty() {
                    token = format!("{token}{dir_suffix}");
                }
                state.prev_pitch = first_pitch;
                fwd_pos += elem.metric_duration();
                if is_grace && is_after_grace {
                    push_after_grace(&mut tokens, last_note_token, token);
                } else if is_grace {
                    let cmd = if is_slash {
                        "\\slashedGrace"
                    } else {
                        "\\grace"
                    };
                    push_grace(&mut tokens, format!("{cmd} {token}"));
                } else {
                    last_note_token = Some(tokens.len());
                    tokens.push(token);
                }
            }
        }

        // Check for tuplet stop
        if let Some(td) = element_tuplet(elem) {
            if td.tuplet_type == StartStop::Stop && in_tuplet {
                tokens.push("}".to_string());
                in_tuplet = false;
            }
        }

        idx += 1;
    }

    // Attach any remaining directions that didn't match a note position
    // (e.g. at the very end of the measure): append to the last token.
    for (&off, parts) in dir_at_offset.iter() {
        if off >= fwd_pos && !parts.is_empty() {
            let suffix = parts.join("");
            if let Some(last) = tokens.last_mut() {
                *last = format!("{last}{suffix}");
            }
        }
    }

    // Commands at the bar's end (a D.C.) come after its last note.
    for (_, c) in commands {
        tokens.extend(c.iter().cloned());
    }

    // Safety: close any unclosed tuplet (explicit or duration-ratio).
    if in_tuplet || dur_tuplet.is_some() {
        tokens.push("}".to_string());
    } else if matches!(voice.elements.last(), Some(VoiceElement::Note(n)) if n.is_grace && !n.after_grace)
    {
        state.grace_carry = tokens.pop();
    }

    if branch.is_none() {
        state.stem = current_stem;
    }

    // Group tokens into lines of ~72 chars.
    super::helpers::push_wrapped(&tokens, pad, lines);
}

/// Emit a two-note tremolo as `\repeat tremolo N { a b }` from a start/stop
/// note pair. The written unit duration is `1/2^(marks+2)` (marks = beam
/// count) and `N = total_span / (2·unit)`. Returns the token and the pitch to
/// carry forward, or `None` if the pair doesn't form an integer repeat count.
fn two_note_tremolo_to_ly(
    n1: &Note,
    n2: &Note,
    lang: PitchLanguage,
    mode: PitchMode,
    prev: Option<&Pitch>,
) -> Option<(String, Pitch)> {
    let marks = n1
        .tremolo_marks
        .max(n2.tremolo_marks)
        .min(crate::ir::note::MAX_TREMOLO_MARKS);
    if marks == 0 {
        return None;
    }
    let unit = Duration::new(Frac::new(1, 1i64 << (marks as u32 + 2)));
    let total = n1.duration.actual_duration() + n2.duration.actual_duration();
    let reps = total * Frac::from_integer(1i64 << (marks as u32 + 1));
    if *reps.denom() != 1 || *reps.numer() <= 0 {
        return None;
    }
    let n = *reps.numer();
    let d = duration_to_ly(&unit);
    let p1 = pitch_to_ly(&n1.pitch, lang, prev, mode);
    let p2 = pitch_to_ly(&n2.pitch, lang, Some(&n1.pitch), mode);
    let token = format!("\\repeat tremolo {n} {{ {p1}{d} {p2}{d} }}");
    Some((token, n2.pitch))
}

/// A grace note right after another joins its group: `\acciaccatura { a16
/// b16 }`. Two grace commands in a row break LilyPond's grace timing (it
/// aborts on `is_grace_fixup_sane`).
fn push_grace(tokens: &mut Vec<String>, token: String) {
    // Mixed kinds join the group too (it keeps the first one's command).
    let joined = token.split_once(' ').and_then(|(_, body)| {
        let last = tokens.last()?;
        let (cmd, prev) = ["\\slashedGrace", "\\grace"]
            .into_iter()
            .find_map(|c| Some((c, last.strip_prefix(c)?.strip_prefix(' ')?)))?;
        let group = match prev.strip_prefix("{ ").and_then(|p| p.strip_suffix(" }")) {
            Some(inner) => format!("{cmd} {{ {inner} {body} }}"),
            None => format!("{cmd} {{ {prev} {body} }}"),
        };
        Some(group)
    });
    match joined {
        Some(group) => *tokens.last_mut().expect("joined onto the last token") = group,
        None => tokens.push(token),
    }
}

/// Wrap the preceding main note/chord as `\afterGrace <main> { <graces> }`,
/// merging consecutive after-grace elements into the same `{ … }` group.
fn push_after_grace(tokens: &mut Vec<String>, main_idx: Option<usize>, grace_body: String) {
    if let Some(idx) = main_idx.filter(|&i| i < tokens.len()) {
        if let Some(prefix) = tokens[idx]
            .strip_suffix(" }")
            .filter(|s| s.starts_with("\\afterGrace "))
        {
            tokens[idx] = format!("{prefix} {grace_body} }}");
            return;
        }
        let main = std::mem::take(&mut tokens[idx]);
        tokens[idx] = format!("\\afterGrace {main} {{ {grace_body} }}");
    } else {
        push_grace(tokens, format!("\\grace {grace_body}"));
    }
}

fn note_to_ly(note: &Note, lang: PitchLanguage, mode: PitchMode, prev: Option<&Pitch>) -> String {
    if note.is_grace {
        return grace_note_to_ly(note, lang, mode, prev);
    }

    let p = pitch_to_ly(&note.pitch, lang, prev, mode);
    let d = duration_to_ly(&note.duration);
    let trem = tremolo_suffix(note);
    let attach = attachments_to_ly(note);
    format!("{p}{d}{trem}{attach}")
}

fn grace_note_to_ly(
    note: &Note,
    lang: PitchLanguage,
    mode: PitchMode,
    prev: Option<&Pitch>,
) -> String {
    let p = pitch_to_ly(&note.pitch, lang, prev, mode);
    let d = duration_to_ly(&note.duration);
    let attach = attachments_to_ly(note);
    if note.after_grace {
        // `push_after_grace` wraps this with the preceding main note.
        return format!("{p}{d}{attach}");
    }
    // No slur implied: one the source has is written as a slur.
    let cmd = if note.grace_slash {
        "\\slashedGrace"
    } else {
        "\\grace"
    };
    format!("{cmd} {p}{d}{attach}")
}

pub(super) fn rest_to_ly(rest: &Rest) -> String {
    let d = duration_to_ly(&rest.duration);
    if rest.is_measure_rest {
        let mut s = format!("R{d}");
        if rest.fermata.is_some() {
            s.push_str("\\fermata");
        }
        s
    } else if rest.is_spacer {
        format!("s{d}")
    } else {
        let mut s = format!("r{d}");
        if rest.fermata.is_some() {
            s.push_str("\\fermata");
        }
        s
    }
}

pub(super) fn chord_to_ly(
    chord: &Chord,
    lang: PitchLanguage,
    mode: PitchMode,
    prev: Option<&Pitch>,
) -> (String, Option<Pitch>) {
    if chord.notes.is_empty() {
        return (format!("r{}", duration_to_ly(&chord.duration)), None);
    }

    let mut pitch_strs: Vec<String> = Vec::new();
    let mut last_pitch = prev.cloned();
    for n in &chord.notes {
        let p = pitch_to_ly(&n.pitch, lang, last_pitch.as_ref(), mode);
        pitch_strs.push(p);
        last_pitch = Some(n.pitch);
    }

    let d = duration_to_ly(&chord.duration);
    let trem = tremolo_suffix(&chord.notes[0]);
    let attach = attachments_to_ly(&chord.notes[0]);
    let arp = if chord.arpeggio.is_some() {
        "\\arpeggio"
    } else {
        ""
    };
    let result = format!("<{}>{d}{trem}{attach}{arp}", pitch_strs.join(" "));
    // In LilyPond relative mode, the pitch following a chord is relative to the
    // chord's *first* note, not its last.
    (result, chord.notes.first().map(|n| n.pitch))
}

pub(super) fn attachments_to_ly(note: &Note) -> String {
    let mut parts: Vec<String> = Vec::new();

    // Beam brackets (must come immediately after pitch+duration)
    // Look at level-1 beam only; `[` for begin, `]` for end
    for beam in &note.beams {
        if beam.number == 1 {
            match beam.beam_type {
                BeamValue::Begin => parts.push("[".into()),
                BeamValue::End => parts.push("]".into()),
                _ => {}
            }
        }
    }

    // Ties
    for tie in &note.ties {
        if tie.tie_type == StartStop::Start {
            parts.push("~".into());
        }
    }

    // Slurs
    for slur in &note.slurs {
        match slur.slur_type {
            StartStop::Start => parts.push(placed(slur.placement, "(")),
            StartStop::Stop => parts.push(")".into()),
            _ => {}
        }
    }

    // Articulations; `\breathe` is no post-event, so it takes no direction
    // (`_\breathe` was a syntax error: OpenScore's Lieder)
    for art in &note.articulations {
        let ly = articulation_to_ly(&art.name);
        if art.name == ArticulationType::BreathMark {
            parts.push(ly.to_string());
        } else if !ly.is_empty() {
            parts.push(placed(art.placement, ly));
        }
    }

    // Fermata (below: inverted)
    if let Some(f) = &note.fermata {
        parts.push(
            if f.inverted {
                "_\\fermata"
            } else {
                "\\fermata"
            }
            .into(),
        );
    }

    // Ornaments
    for orn in &note.ornaments {
        // Tremolo is handled by tremolo_suffix(), not as an attachment
        if orn.name == OrnamentType::Tremolo {
            continue;
        }
        let ly = ornament_to_ly(&orn.name);
        if !ly.is_empty() {
            parts.push(placed(orn.placement, ly));
        }
    }

    // Dynamics (note-attached)
    for dyn_mark in &note.dynamics {
        parts.push(placed(
            dyn_mark.placement,
            &super::maps::dynamic_to_ly(&dyn_mark.sign),
        ));
    }

    // Wedges (note-attached)
    for wedge in &note.wedges {
        let cmd = super::maps::wedge_to_ly(wedge.wedge_type);
        if !cmd.is_empty() {
            parts.push(placed(wedge.placement, cmd));
        }
    }

    // Glissando (the style override is emitted as a prefix in emit_voice_elements)
    if note.glissando == Some(StartStop::Start) || note.slide == Some(StartStop::Start) {
        parts.push("\\glissando".into());
    }

    // Technicals (fingering, bow marks, etc.)
    parts.extend(
        note.technicals
            .iter()
            .filter_map(super::maps::technical_to_ly),
    );

    // Text written at the note (`^\markup { "dolce" }`)
    for td in &note.text_directions {
        let text = super::helpers::escape_ly_string(&td.text);
        parts.push(placed(td.placement, &format!("-\\markup {{ \"{text}\" }}")));
    }

    parts.concat()
}

/// A post-event with its direction: `^` above, `_` below, LilyPond's own
/// choice (`-`, or nothing) when unspecified.
fn placed(placement: crate::ir::articulation::Placement, mark: &str) -> String {
    use crate::ir::articulation::Placement;
    let dir = match placement {
        Placement::Above => '^',
        Placement::Below => '_',
        Placement::Unspecified => return mark.to_string(),
    };
    match mark.strip_prefix('-') {
        Some(rest) => format!("{dir}{rest}"),
        None => format!("{dir}{mark}"),
    }
}
