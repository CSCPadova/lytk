use tree_sitter::Node;

use crate::ir::duration::Frac;
use crate::ir::language::{parse_pitch_name, PitchMode};
use crate::ir::pitch::Pitch;

use super::chord_mode::parse_chordmode_block;
use super::consume::{
    block_contains_named_context, extract_string_value, parse_paper_block, parse_with_block,
    score_block_output_types, skip_markup,
};
use super::figured_bass::parse_figuremode_block;
use super::lyrics::{
    add_lyrics, extract_lyricsto_voice, lyricsto_name, parse_lyric_block, LyricJob, LyricTarget,
};
use super::merge::{assign_piano_direction_staff, part_is_dynamics_only};
use super::modifiers::{consume_relative, consume_transpose, relative_start};
use super::music::walk_music_block;
use super::parallel::consume_parallel_music;
use super::parallel::undealt;
use super::state::{PartBuild, VarDef, WalkState};
use super::text::header_block_fields;
use crate::diagnostics::{Diagnostic, Severity};
use crate::ir::timeline::{Event, Timeline};

/// Walk the `lilypond_program` root node. Each top-level music expression
/// and each `\score` block is a movement, in order, as LilyPond makes a score
/// of each.
pub(super) fn walk_program<'a>(state: &mut WalkState<'a>, root: Node<'a>) {
    walk_top(state, root);
    close_movement(state);
}

/// The top level, or the inside of a `\book` or `\bookpart` block.
fn walk_top<'a>(state: &mut WalkState<'a>, parent: Node<'a>) {
    let mut cursor = parent.walk();
    let children: Vec<Node> = parent.children(&mut cursor).collect();
    let mut i = 0;

    while i < children.len() {
        let node = children[i];
        match node.kind() {
            "escaped_word" => {
                let text = state.text(node);
                match text {
                    "\\version" => {
                        // Its string: the syntax check judges it, and
                        // read_here reads it from the tree.
                        if children.get(i + 1).is_some_and(|n| n.kind() == "string") {
                            i += 1;
                        }
                    }
                    "\\language" => {
                        // \language "english"
                        if let Some(&next) = children.get(i + 1).filter(|n| n.kind() == "string") {
                            state.set_language(next);
                            i += 1; // skip string
                        }
                    }
                    "\\header" => {
                        // The book's \header: every movement's, unless it
                        // sets the field itself.
                        if let Some(next) = children.get(i + 1) {
                            if next.kind() == "expression_block" {
                                let fields = header_block_fields(state.source, *next);
                                state
                                    .book_header
                                    .extend(fields.into_iter().map(|f| (f.key, f.value)));
                                i += 1;
                            }
                        }
                    }
                    "\\score" => {
                        // \score { ... } — each score block becomes a separate movement
                        if let Some(next) = children.get(i + 1) {
                            if next.kind() == "expression_block" {
                                // Skip MIDI-only score blocks (have \midi but no \layout)
                                let (has_layout, has_midi) = score_block_output_types(state, *next);
                                if has_midi && !has_layout {
                                    state.warn(
                                        node,
                                        "skipped-score",
                                        "a `\\score` with `\\midi` and no `\\layout` prints nothing: \
                                         not read"
                                            .to_string(),
                                    );
                                    i += 1; // skip the expression_block
                                    i += 1;
                                    continue;
                                }
                                // Each \score block is its own movement, with
                                // its own \header.
                                close_movement(state);
                                let saved_metadata = std::mem::take(&mut state.metadata);
                                walk_score_block(state, *next);
                                finish_movement(state, node);
                                state.metadata = saved_metadata;
                                i += 1;
                            }
                        }
                    }
                    "\\parallelMusic" => {
                        i = consume_parallel_music(state, &children, i + 1);
                        continue;
                    }
                    "\\relative" => {
                        // Top-level \relative c' { ... }
                        begin_movement(state, node);
                        i += 1;
                        i = consume_relative(state, &children, i);
                        continue;
                    }
                    "\\transpose" => {
                        begin_movement(state, node);
                        i += 1;
                        i = consume_transpose(state, &children, i);
                        continue;
                    }
                    "\\addlyrics" => {
                        // `\new Staff { … } \addlyrics { … }` at top level:
                        // the lyrics attach to that staff (and are not music).
                        if let Some(next) = children.get(i + 1) {
                            if add_lyrics(state, *next) {
                                i += 1;
                            }
                        }
                    }
                    "\\paper" => {
                        // Top-level \paper { ... }
                        if let Some(next) = children.get(i + 1) {
                            if next.kind() == "expression_block" {
                                parse_paper_block(state, *next);
                                i += 1;
                            }
                        }
                    }
                    "\\layout" | "\\midi" => {
                        // Output settings and context definitions: not music.
                        if children
                            .get(i + 1)
                            .is_some_and(|n| n.kind() == "expression_block")
                        {
                            i += 1;
                        }
                    }
                    "\\markup" | "\\markuplist" => {
                        // Top-level text: not music.
                        i = skip_markup(state, &children, i + 1);
                        continue;
                    }
                    "\\book" | "\\bookpart" => {
                        // A book's scores and top-level music are movements
                        // too, and its \header is the book's.
                        if let Some(&next) = children.get(i + 1) {
                            if next.kind() == "expression_block" {
                                walk_top(state, next);
                                i += 1;
                            }
                        }
                    }
                    _ => {
                        // A music variable at the top level is a music
                        // expression (a movement); other commands aren't read.
                        let name = text.trim_start_matches('\\');
                        if state.definitions.contains_key(name) {
                            begin_movement(state, node);
                            state.resolve_variable(name);
                        } else {
                            state.unread_command(node, name);
                        }
                    }
                }
            }
            "expression_block" => {
                // Bare { ... } at top level: a movement of its own
                begin_movement(state, node);
                walk_music_block(state, node);
            }
            "parallel_music" => {
                // Top-level `<< ... >>` (e.g. emitted multi-staff music with no
                // explicit \score wrapper) is a movement. Walk it directly.
                begin_movement(state, node);
                walk_parallel_music(state, node);
            }
            "named_context" => {
                // Top-level `\new Staff { ... }` etc. — a movement.
                begin_movement(state, node);
                let (context, name) = extract_named_context(state, node);
                i += 1;
                i = walk_context_body(state, &children, i, &context, &name);
                continue;
            }
            "assignment_lhs" => {
                // Variable definition: name = { ... }
                // Extract the variable name from the assignment_lhs node
                let var_name = {
                    let mut c = node.walk();
                    let result = node
                        .children(&mut c)
                        .find(|n| n.kind() == "symbol")
                        .map(|n| state.text(n).to_string())
                        .unwrap_or_default();
                    result
                };
                if !var_name.is_empty() {
                    state.assigned.insert(var_name.clone());
                    // Skip the "=" punctuation, then capture the body
                    if let Some(eq) = children.get(i + 1) {
                        if eq.kind() == "punctuation" && state.text(*eq) == "=" {
                            let mut j = i + 2;
                            // Skip \lyricmode, \notemode, \relative, \figuremode etc. before the expression_block
                            let mut is_lyricmode = false;
                            let mut is_figuremode = false;
                            let mut is_chordmode = false;
                            let mut is_markup = false;
                            let mut is_relative = false;
                            let mut relative = None;
                            while j < children.len() {
                                let candidate = children[j];
                                if candidate.kind() == "escaped_word" {
                                    let ew = state.text(candidate);
                                    if ew == "\\markup" || ew == "\\markuplist" {
                                        // Markup variable — skip the entire definition.
                                        // Consume \markup plus any trailing escaped_words
                                        // (markup formatters) and the following expression_block.
                                        j += 1;
                                        while j < children.len()
                                            && children[j].kind() == "escaped_word"
                                        {
                                            j += 1;
                                        }
                                        if j < children.len()
                                            && (children[j].kind() == "expression_block"
                                                || children[j].kind() == "string")
                                        {
                                            j += 1;
                                        }
                                        is_markup = true;
                                        break;
                                    }
                                    if ew == "\\lyricmode" || ew == "\\notemode" {
                                        is_lyricmode = ew == "\\lyricmode";
                                        j += 1;
                                        continue;
                                    }
                                    // Read from the block, which knows its mode.
                                    if ew == "\\drummode" || ew == "\\drums" {
                                        j += 1;
                                        continue;
                                    }
                                    if ew == "\\fixed" {
                                        // Its pitch and marks; the block reads them.
                                        j += 1;
                                        while children.get(j).is_some_and(|n| {
                                            n.kind() == "symbol"
                                                || matches!(state.text(*n), "'" | ",")
                                        }) {
                                            j += 1;
                                        }
                                        continue;
                                    }
                                    if ew == "\\relative" {
                                        // Its start pitch: the value is read
                                        // from it below (enter_assignment).
                                        state.mode = PitchMode::Relative;
                                        is_relative = true;
                                        j += 1;
                                        relative = Some(relative_start(state, &children, &mut j));
                                        continue;
                                    }
                                    if ew == "\\figuremode" || ew == "\\figures" {
                                        is_figuremode = true;
                                        j += 1;
                                        continue;
                                    }
                                    if ew == "\\chordmode" || ew == "\\chords" {
                                        is_chordmode = true;
                                        j += 1;
                                        continue;
                                    }
                                }
                                break;
                            }
                            // For chordmode variables, also capture the harmonies
                            // (the block is still parsed as music below so that
                            // referencing it in a Voice context still yields notes).
                            if is_chordmode {
                                if let Some(blk) = children.get(j) {
                                    if blk.kind() == "expression_block" {
                                        let entries = parse_chordmode_block(state, *blk);
                                        state.harmony_definitions.insert(var_name.clone(), entries);
                                    }
                                }
                            }
                            if is_markup {
                                // Skip the whole markup definition; advance i past it.
                                i = j;
                                continue;
                            }
                            if let Some(next) = children.get(j) {
                                if next.kind() == "expression_block" && is_figuremode {
                                    // Parse figuremode block into figured bass entries
                                    let fb_measures = parse_figuremode_block(state, *next);
                                    state.spend(fb_measures.len() as u64);
                                    state
                                        .definitions
                                        .insert(var_name, VarDef::FiguredBass(fb_measures));
                                    i = j + 1;
                                    continue;
                                } else if next.kind() == "expression_block" {
                                    if is_lyricmode {
                                        // Parse lyrics variable
                                        let lyrics = parse_lyric_block(state, *next);
                                        state.lyric_definitions.insert(var_name, lyrics);
                                    } else {
                                        // A block holding `\new Staff` defines parts;
                                        // anything else is positioned music.
                                        let has_named_context =
                                            block_contains_named_context(state, *next);
                                        let block = *next;
                                        // A `\relative` definition keeps its own
                                        // reference; a plain block is read again
                                        // where it's used inside `\relative`.
                                        let range = (!is_relative).then(|| {
                                            (block.start_byte(), block.end_byte(), state.language)
                                        });
                                        let depth = u32::from(is_relative);
                                        // A chord-mode block, read above as
                                        // harmonies, is read as notes too.
                                        let quiet = u32::from(is_chordmode);
                                        let (def, ()) = capture_variable(
                                            state,
                                            has_named_context,
                                            range,
                                            |state| {
                                                enter_assignment(state, relative);
                                                state.relative_depth += depth;
                                                state.quiet += quiet;
                                                walk_music_block(state, block);
                                                state.quiet -= quiet;
                                                state.relative_depth -= depth;
                                            },
                                        );
                                        state.definitions.insert(var_name, def);
                                    }
                                    i = j + 1; // skip to after block
                                    continue;
                                } else if next.kind() == "escaped_word"
                                    && !(is_lyricmode || is_figuremode || is_chordmode)
                                    && matches!(
                                        state
                                            .definitions
                                            .get(state.text(*next).trim_start_matches('\\')),
                                        Some(VarDef::Music { .. })
                                    )
                                {
                                    // `name = \other`: the other variable's
                                    // music; `name = \relative c' \other`
                                    // makes it relative.
                                    let other = state.text(*next).trim_start_matches('\\');
                                    let def = if is_relative {
                                        capture_variable(state, false, None, |state| {
                                            enter_assignment(state, relative);
                                            state.relative_depth += 1;
                                            walk_body(state, &children, j);
                                            state.relative_depth -= 1;
                                        })
                                        .0
                                    } else {
                                        let def = &state.definitions[other];
                                        if let VarDef::Music { tl, .. } = def {
                                            // A copy holds its music again.
                                            let count = tl.element_count() as u64;
                                            if !state.spend(count) {
                                                return;
                                            }
                                        }
                                        state.definitions[other].clone()
                                    };
                                    state.definitions.insert(var_name, def);
                                    i = j + 1;
                                    continue;
                                } else if next.kind() == "parallel_music" {
                                    // `name = << ... >>` (possibly after `\relative`)
                                    let node = *next;
                                    let has_named = block_contains_named_context(state, node);
                                    let depth = u32::from(is_relative);
                                    let (def, ()) =
                                        capture_variable(state, has_named, None, |state| {
                                            enter_assignment(state, relative);
                                            state.relative_depth += depth;
                                            walk_parallel_music(state, node);
                                            state.relative_depth -= depth;
                                        });
                                    state.definitions.insert(var_name, def);
                                    i = j + 1;
                                    continue;
                                } else if next.kind() == "escaped_word"
                                    && matches!(state.text(*next), "\\transpose" | "\\repeat")
                                {
                                    // `name = \transpose c d { ... }` or `name = \repeat ...`
                                    let kw = state.text(*next).to_string();
                                    let depth = u32::from(is_relative);
                                    let (def, end) =
                                        capture_variable(state, false, None, |state| {
                                            enter_assignment(state, relative);
                                            state.relative_depth += depth;
                                            let end = if kw == "\\transpose" {
                                                consume_transpose(state, &children, j + 1)
                                            } else {
                                                super::modifiers::consume_repeat(
                                                    state,
                                                    &children,
                                                    j + 1,
                                                )
                                            };
                                            state.relative_depth -= depth;
                                            end
                                        });
                                    state.definitions.insert(var_name, def);
                                    i = end;
                                    continue;
                                } else if next.kind() == "named_context" {
                                    // Variable is `name = \new Staff { ... }`
                                    let node = *next;
                                    let (def, end) = capture_variable(state, true, None, |state| {
                                        enter_assignment(state, relative);
                                        let (context, ctx_name) =
                                            extract_named_context(state, node);
                                        walk_context_body(
                                            state,
                                            &children,
                                            j + 1,
                                            &context,
                                            &ctx_name,
                                        )
                                    });
                                    state.definitions.insert(var_name, def);
                                    i = end;
                                    continue;
                                }
                            }
                        }
                    }
                }
            }
            "string" if children.get(i + 1).is_some_and(|n| state.text(*n) == "=") => {
                // `"name" = …`, a quoted identifier: `"\\|" = …` defines `\|`.
                let raw = state.text(node);
                let name = raw
                    .get(1..raw.len().saturating_sub(1))
                    .unwrap_or("")
                    .replace("\\\\", "\\");
                let name = name.strip_prefix('\\').unwrap_or(&name).to_string();
                state.assigned.insert(name);
            }
            "embedded_scheme" => {
                // `#(define (name …) …)` and its kin define `\name` too.
                let names: Vec<String> = scheme_definitions(state.text(node))
                    .map(str::to_string)
                    .collect();
                state.assigned.extend(names);
            }
            "symbol" => top_level_word(state, &children, i),
            _ => {}
        }
        i += 1;
    }
}

/// The names a Scheme expression defines: `(define name …)`, `(define (name
/// …) …)`, `(define-public …)`, `(define-markup-command (name …) …)`.
fn scheme_definitions(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices("(define").filter_map(|(at, _)| {
        // Past the rest of the keyword (`-public`, `-markup-command`, …).
        let rest = text[at + "(define".len()..]
            .split_once(char::is_whitespace)?
            .1;
        let rest = rest.trim_start();
        let rest = rest.strip_prefix('(').unwrap_or(rest);
        let end = rest
            .find(|c: char| c.is_whitespace() || c == '(' || c == ')')
            .unwrap_or(rest.len());
        (end > 0).then(|| &rest[..end])
    })
}

/// Start a movement for the top-level music expression at `node`, closing
/// the one before it (`\addlyrics` after an expression still belongs to it).
fn begin_movement<'a>(state: &mut WalkState<'a>, node: Node<'a>) {
    close_movement(state);
    state.open_movement = Some(node);
}

/// Close the top-level music expression being read, if any, into a movement.
fn close_movement(state: &mut WalkState) {
    if let Some(anchor) = state.open_movement.take() {
        finish_movement(state, anchor);
    }
}

/// Assemble what was walked into a movement, and start afresh: each
/// movement has its own parts, positions and lyrics.
fn finish_movement(state: &mut WalkState, anchor: Node) {
    if let Some(score) = super::assemble_score(state) {
        state.completed_scores.push(score);
        let n = state.completed_scores.len();
        if n > 1 {
            state.later_movements.push(Diagnostic::at(
                state.source,
                anchor,
                Severity::Warning,
                "dropped-music",
                format!("movement {n} is not read: this reading takes the first movement only"),
            ));
        }
    }
    state.parts.clear();
    state.current_voice.clear();
    state.part_counter = 0;
    state.pending_lyrics.clear();
    state.pending_harmonies.clear();
    state.voice_tags.clear();
    state.voice_staff.clear();
    state.staff_changes.clear();
    state.null_voices.clear();
    state.last_tag = 0;
    let zero = Frac::from_integer(0);
    (state.pos, state.voice_start, state.origin) = (zero, zero, zero);
    state.last_duration = crate::ir::duration::Duration::quarter();
    state.last_element_onset = zero;
    state.last_chord_pitches.clear();
    state.in_relative = false;
    state.relative_ref = None;
    state.prev_pitch = None;
    state.relative_depth = 0;
    state.fixed_octaves = 0;
    state.stem_direction = None;
    state.once_stem = None;
    state.slur_placement = Default::default();
    state.mark_count = 0;
    state.grace_slur_to_main = false;
    state.in_beam_group = false;
    state.tuplet_stack.clear();
    state.auto_beam_off = false;
    state.melisma_active = false;
    state.transpose_stack.clear();
    state.current_voice_number = 1;
    state.metadata.partial_duration = None;
}

/// A top-level word starting the file, or following `\version "…"` (or
/// `\include`, `\language`): text that is not LilyPond, or notes outside
/// braces, which LilyPond rejects too. Elsewhere a word may be a command's
/// argument or an assignment's value: not judged.
fn top_level_word(state: &mut WalkState, children: &[Node], i: usize) {
    let significant = |j: usize| (0..j).rev().find(|&k| children[k].kind() != "comment");
    let at_start = match significant(i) {
        None => true,
        Some(p) => {
            children[p].kind() == "string"
                && significant(p).is_some_and(|q| {
                    matches!(
                        state.text(children[q]),
                        "\\version" | "\\include" | "\\language"
                    )
                })
        }
    };
    if !at_start {
        return;
    }
    // The run of words, numbers and marks from here (`violin.1 = …` is an
    // assignment).
    let run: Vec<Node> = children[i..]
        .iter()
        .copied()
        .filter(|n| n.kind() != "comment")
        .take_while(|n| {
            matches!(
                n.kind(),
                "symbol" | "punctuation" | "unsigned_integer" | "decimal_number"
            ) && state.text(*n) != "="
        })
        .collect();
    let assigns = children[i..]
        .iter()
        .filter(|n| n.kind() != "comment")
        .nth(run.len())
        .is_some_and(|n| state.text(*n) == "=");
    if assigns {
        return;
    }
    let is_note = |text: &str| {
        parse_pitch_name(text, state.language).is_some() || matches!(text, "r" | "R" | "s" | "q")
    };
    let word = run
        .iter()
        .find(|n| n.kind() == "symbol" && !is_note(state.text(**n)));
    match word {
        Some(&w) => {
            let text = state.text(w);
            state.error(
                w,
                "not-lilypond",
                format!("`{text}` is not LilyPond: a bare word at the top level"),
            );
        }
        // LilyPond: "syntax error, unexpected NOTENAME_PITCH".
        None => state.error(
            children[i],
            "syntax-error",
            "notes outside braces: music at the top level goes in `{ }`".to_string(),
        ),
    }
}

/// Walk a `\score`'s `\header { ... }` block into the movement's metadata.
pub(super) fn walk_header(state: &mut WalkState, block: Node) {
    for field in header_block_fields(state.source, block) {
        set_header_field(&mut state.metadata, &field.key, field.value, true);
    }
}

/// Set a header field in `meta`: the fields the IR names (`poet` is the
/// lyricist) or one of `extra`. Unless `overwrite`, a field already set stays.
pub(super) fn set_header_field(
    meta: &mut crate::ir::score::ScoreMetadata,
    key: &str,
    value: String,
    overwrite: bool,
) {
    let slot = match key {
        "title" => &mut meta.title,
        "subtitle" => &mut meta.subtitle,
        "composer" => &mut meta.composer,
        "arranger" => &mut meta.arranger,
        "poet" | "lyricist" => &mut meta.lyricist,
        _ => {
            if overwrite || !meta.extra.contains_key(key) {
                meta.extra.insert(key.to_string(), value);
            }
            return;
        }
    };
    if overwrite || slot.is_none() {
        *slot = Some(value);
    }
}

/// Walk a `\score { ... }` block.
pub(super) fn walk_score_block(state: &mut WalkState, block: Node) {
    let mut cursor = block.walk();
    let children: Vec<Node> = block.children(&mut cursor).collect();
    let mut i = 0;

    while i < children.len() {
        let node = children[i];
        match node.kind() {
            "named_context" => {
                // \new Staff ..., \new Voice ..., etc.
                let (context, name) = extract_named_context(state, node);
                i += 1;
                // Check what follows: \relative, expression_block, etc.
                i = walk_context_body(state, &children, i, &context, &name);
                continue; // walk_context_body already advanced i
            }
            "escaped_word" => {
                let text = state.text(node).to_string();
                match text.as_str() {
                    "\\relative" => {
                        i += 1;
                        // May be followed by a reference pitch, then expression_block
                        i = consume_relative(state, &children, i);
                        continue;
                    }
                    "\\transpose" => {
                        i += 1;
                        i = consume_transpose(state, &children, i);
                        continue;
                    }
                    "\\repeat" => {
                        // `\score { \repeat unfold 2 { … } }`: read as a
                        // variable named `repeat`, the repeat was lost and its
                        // body walked once.
                        i = super::modifiers::consume_repeat(state, &children, i + 1);
                        continue;
                    }
                    "\\layout" | "\\midi" => {
                        // Skip these blocks
                        if let Some(next) = children.get(i + 1) {
                            if next.kind() == "expression_block" {
                                i += 1;
                            }
                        }
                    }
                    "\\language" => {
                        if let Some(&next) = children.get(i + 1).filter(|n| n.kind() == "string") {
                            state.set_language(next);
                            i += 1;
                        }
                    }
                    "\\addlyrics" => {
                        // `MUSIC \addlyrics { ... }` — lyrics attach to the music
                        // expression that immediately precedes. Flush the pending
                        // measure so the preceding notes land in the part, then
                        // attach the syllables to that (most recent) part.
                        if let Some(next) = children.get(i + 1) {
                            if add_lyrics(state, *next) {
                                i += 1;
                            }
                        }
                    }
                    "\\unfoldRepeats" => {
                        // Transparent wrapper — just skip the keyword
                    }
                    "\\paper" => {
                        // \paper { ... } inside \score
                        if let Some(next) = children.get(i + 1) {
                            if next.kind() == "expression_block" {
                                parse_paper_block(state, *next);
                                i += 1;
                            }
                        }
                    }
                    "\\header" => {
                        if let Some(next) = children.get(i + 1) {
                            if next.kind() == "expression_block" {
                                walk_header(state, *next);
                                i += 1;
                            }
                        }
                    }
                    "\\set" | "\\override" | "\\revert" => {
                        // \set Context.prop = value / \override / \revert
                        // Skip tokens until the next escaped_word, named_context,
                        // expression_block, or parallel_music.
                        i += 1;
                        while i < children.len() {
                            let peek = children[i].kind();
                            if matches!(
                                peek,
                                "escaped_word"
                                    | "named_context"
                                    | "expression_block"
                                    | "parallel_music"
                            ) {
                                break;
                            }
                            i += 1;
                        }
                        continue;
                    }
                    _ => {
                        let var_name = text.trim_start_matches('\\');
                        if !state.resolve_variable(var_name) {
                            state.unread_command(node, var_name);
                        }
                    }
                }
            }
            "expression_block" => {
                // Music inside score block without explicit context
                walk_music_block(state, node);
            }
            "parallel_music" => {
                walk_parallel_music(state, node);
            }
            _ => {}
        }
        i += 1;
    }
}

/// Walk a `<< ... >>` parallel music block.
///
/// If the block contains `\\` separators (voice splitting within one staff),
/// delegates to `walk_parallel_music_voices` which parses each voice branch
/// independently and merges them measure-by-measure.
///
/// Otherwise delegates to `walk_parallel_music_staves` which handles
/// simultaneous staves/contexts (the original behaviour).
pub(super) fn walk_parallel_music(state: &mut WalkState, node: Node) {
    let mut cursor = node.walk();
    let children: Vec<Node> = node.children(&mut cursor).collect();

    let has_voice_separator = children
        .iter()
        .any(|c| c.kind() == "parallel_music_separator");

    // Inside a `\parallelMusic` block, LilyPond splits each branch at its own
    // bar checks; here they split nothing.
    undealt(state, |state| {
        if has_voice_separator {
            walk_parallel_music_voices(state, &children);
        } else {
            walk_parallel_music_staves(state, &children);
        }
    });
}

/// Walk a `<< ... >>` block that contains `\\` voice separators.
///
/// Each branch starts where the block starts and writes its own voice lane
/// (branch *k* → voice *k*); the block ends where its longest branch ends.
fn walk_parallel_music_voices(state: &mut WalkState, children: &[Node]) {
    state.flush_voice();
    let start = state.pos;
    let saved_prev_pitch = state.prev_pitch;
    let saved_relative_ref = state.relative_ref;
    let saved_in_relative = state.in_relative;
    let saved_stem_direction = state.stem_direction;
    let saved_voice_number = state.current_voice_number;
    let saved_tuplet_stack = state.tuplet_stack.clone();
    let saved_auto_beam_off = state.auto_beam_off;
    let saved_voice_tag = state.voice_tag;

    // Split children at parallel_music_separator nodes into voice branches
    let mut branches: Vec<Vec<usize>> = vec![vec![]]; // indices into children
    for (idx, child) in children.iter().enumerate() {
        if child.kind() == "parallel_music_separator" {
            branches.push(vec![]);
        } else {
            branches.last_mut().unwrap().push(idx);
        }
    }
    branches.retain(|b| !b.is_empty());

    let mut end = start;
    for (voice_idx, branch_indices) in branches.iter().enumerate() {
        state.set_pos(start);
        // LilyPond relative mode: within << { v1 } \\ { v2 } >>, pitch context
        // flows sequentially — voice 2 starts from voice 1's last note, etc.
        // Only the first voice resets to saved_prev_pitch; subsequent voices
        // continue from the previous voice's ending pitch. This matches
        // python-ly / quickly's left-to-right sequential processing.
        // Durations carry on in the order written too: in
        // `<< { d'16 e' } \\ { g' } >>` the g' is a sixteenth.
        if voice_idx == 0 {
            state.prev_pitch = saved_prev_pitch;
        }
        state.relative_ref = saved_relative_ref;
        state.in_relative = saved_in_relative;
        state.stem_direction = saved_stem_direction;
        state.current_voice_number = u8::try_from(voice_idx + 1).unwrap_or(u8::MAX);
        state.tuplet_stack = saved_tuplet_stack.clone();
        state.auto_beam_off = saved_auto_beam_off;
        // Each branch is a new Voice (LilyPond's "1", "2", …).
        state.voice_tag = saved_voice_tag;
        state.open_voice();

        walk_voice_branch(state, children, branch_indices);
        state.flush_voice();
        end = end.max(state.pos);
    }

    // prev_pitch is NOT restored — it continues from the last voice's final
    // note (LilyPond/python-ly's left-to-right pitch processing).
    state.relative_ref = saved_relative_ref;
    state.in_relative = saved_in_relative;
    state.stem_direction = saved_stem_direction;
    state.current_voice_number = saved_voice_number;
    state.tuplet_stack = saved_tuplet_stack;
    state.auto_beam_off = saved_auto_beam_off;
    state.voice_tag = saved_voice_tag;
    state.set_pos(end);
}

/// Walk the children of a single voice branch within `<< \\ >>`.
///
/// `branch_indices` contains indices into `children` for this voice's nodes.
/// LilyPond makes each side of `\\` simultaneous music, so every element on
/// it starts where the side starts, as a branch of `<< >>` does: in
/// `<< c'4 d' \\ e'2 >>`, `c'` and `d'` sound together, and in
/// `<< { e'4 f' } { c'4 d' } \\ { a2 } >>` so do the two blocks. The side
/// ends where its longest element ends. Pitch and duration go on in the order
/// written.
fn walk_voice_branch(state: &mut WalkState, children: &[Node], branch_indices: &[usize]) {
    let branch: Vec<Node> = branch_indices.iter().map(|&idx| children[idx]).collect();
    let start = state.pos;
    let mut end = start;
    let lane = state.current_voice_number;
    let tag = state.voice_tag;
    let begin_element = |state: &mut WalkState| {
        state.set_pos(start);
        state.current_voice_number = lane;
        state.voice_tag = tag;
    };
    let end_element = |state: &mut WalkState, end: &mut Frac| {
        state.flush_voice();
        *end = (*end).max(state.pos);
    };
    let mut bi = 0;
    while bi < branch_indices.len() {
        let ci = branch_indices[bi];
        let child = children[ci];
        match child.kind() {
            "symbol" | "chord" => {
                begin_element(state);
                bi = super::music::walk_one(state, &branch, bi).max(bi + 1);
                end_element(state, &mut end);
                continue;
            }
            "named_context" => {
                let (context, name) = extract_named_context(state, child);
                begin_element(state);
                let consumed = walk_context_body(state, &branch[bi + 1..], 0, &context, &name);
                end_element(state, &mut end);
                bi += 1 + consumed;
                continue;
            }
            "expression_block" => {
                begin_element(state);
                walk_music_block(state, child);
                end_element(state, &mut end);
            }
            "parallel_music" => {
                begin_element(state);
                walk_parallel_music(state, child);
                end_element(state, &mut end);
            }
            "escaped_word" => {
                let text = state.text(child).to_string();
                if text == "\\relative" || text == "\\transpose" {
                    begin_element(state);
                    let consumed = if text == "\\relative" {
                        consume_relative(state, &branch[bi + 1..], 0)
                    } else {
                        consume_transpose(state, &branch[bi + 1..], 0)
                    };
                    end_element(state, &mut end);
                    bi += 1 + consumed;
                    continue;
                } else if text == "\\unfoldRepeats" {
                    // Transparent wrapper — just skip the keyword
                } else if matches!(text.as_str(), "\\set" | "\\override" | "\\revert") {
                    // Skip property assignments
                    bi += 1;
                    while bi < branch_indices.len() {
                        let peek = children[branch_indices[bi]].kind();
                        if matches!(
                            peek,
                            "escaped_word"
                                | "named_context"
                                | "expression_block"
                                | "parallel_music"
                        ) {
                            break;
                        }
                        bi += 1;
                    }
                    continue;
                } else {
                    begin_element(state);
                    if state.resolve_variable(text.trim_start_matches('\\')) {
                        // A variable, even one named as a command is (`gitarre =
                        // << \voiceOne \\ \voiceTwo >>`): the source's own wins.
                        bi += 1;
                    } else {
                        // A command with its arguments (`\clef bass`, `\repeat
                        // unfold 4 { … }`): read as a variable, its words were notes.
                        bi = super::music::handle_escaped_word(state, &branch, bi, &text)
                            .max(bi + 1);
                    }
                    end_element(state, &mut end);
                    continue;
                }
            }
            _ => {}
        }
        bi += 1;
    }
    state.set_pos(end);
}

/// Walk a `<< ... >>` block that does NOT contain `\\` separators: its children
/// (staves, voices, blocks, variables) all start where the block starts. Music
/// sharing a staff overlays by position, each branch in its own voice lane.
fn walk_parallel_music_staves(state: &mut WalkState, children: &[Node]) {
    let mut i = 0;
    // Track parts that existed before this block so we can apply deferred
    // \set properties to all parts created within it.
    let parts_before = state.parts.len();
    let mut deferred_props: Vec<(String, String)> = Vec::new();

    state.flush_voice();
    let start = state.pos;
    let lane = state.current_voice_number;
    let saved_origin = std::mem::replace(&mut state.origin, start);
    let mut end = start;
    // Every branch starts at the block's start, in the lane it was entered in.
    // A branch's Voice is its own: music after the block is not in it.
    let tag = state.voice_tag;
    let begin_branch = |state: &mut WalkState| {
        state.set_pos(start);
        state.current_voice_number = lane;
        state.voice_tag = tag;
    };

    while i < children.len() {
        let child = children[i];
        match child.kind() {
            "named_context" => {
                let (context, name) = extract_named_context(state, child);
                begin_branch(state);
                i = walk_context_body(state, children, i + 1, &context, &name);
                state.flush_voice();
                end = end.max(state.pos);
                continue;
            }
            "symbol" | "chord" => {
                // A note or chord alone is a branch too (`<< bes2. { … } >>`,
                // `<< c4 e g >>`); pitch and duration go on in the order written.
                begin_branch(state);
                i = super::music::walk_one(state, children, i).max(i + 1);
                state.flush_voice();
                end = end.max(state.pos);
                continue;
            }
            "expression_block" | "parallel_music" => {
                begin_branch(state);
                if child.kind() == "expression_block" {
                    walk_music_block(state, child);
                } else {
                    walk_parallel_music(state, child);
                }
                state.flush_voice();
                end = end.max(state.pos);
            }
            "escaped_word" => {
                let text = state.text(child).to_string();
                if text == "\\relative" || text == "\\transpose" {
                    begin_branch(state);
                    if text == "\\relative" {
                        i = consume_relative(state, children, i + 1);
                    } else {
                        i = consume_transpose(state, children, i + 1);
                    }
                    state.flush_voice();
                    end = end.max(state.pos);
                    continue;
                } else if text == "\\unfoldRepeats" {
                    // Transparent wrapper — just skip the keyword
                } else if text == "\\set" {
                    // Handle \set property assignments (e.g. midiInstrument)
                    // AST: escaped_word(\set) assignment_lhs punctuation(=) value
                    i += 1; // skip past \set
                    if let Some(lhs) = children.get(i) {
                        if lhs.kind() == "assignment_lhs" {
                            let prop_text = state.text(*lhs).to_string();
                            i += 1;
                            // Skip "="
                            if let Some(eq) = children.get(i) {
                                if eq.kind() == "punctuation" && state.text(*eq) == "=" {
                                    i += 1;
                                }
                            }
                            // Read value (string or scheme)
                            if let Some(val_node) = children.get(i) {
                                let val_opt = if val_node.kind() == "string" {
                                    let v =
                                        crate::adapters::ly_to_ir::consume::extract_string_value(
                                            state, *val_node,
                                        );
                                    i += 1;
                                    Some(v)
                                } else if val_node.kind() == "embedded_scheme" {
                                    let scheme_text = state.text(*val_node).to_string();
                                    i += 1;
                                    crate::adapters::ly_to_ir::consume::extract_scheme_string(
                                        &scheme_text,
                                    )
                                } else {
                                    i += 1;
                                    None
                                };
                                if let Some(val) = val_opt {
                                    // Check if this is a grouping-context property
                                    // (e.g. PianoStaff.midiInstrument) that should propagate
                                    // to child staves created later in this block.
                                    let ctx_prefix = prop_text.split('.').next().unwrap_or("");
                                    let is_grouping = matches!(
                                        ctx_prefix,
                                        "PianoStaff" | "GrandStaff" | "StaffGroup" | "ChoirStaff"
                                    );
                                    if !is_grouping && !state.parts.is_empty() {
                                        // Staff-level \set — apply to existing current part
                                        crate::adapters::ly_to_ir::music::apply_set_property(
                                            state, &prop_text, &val,
                                        );
                                    } else {
                                        // Grouping-level or no part yet — defer
                                        deferred_props.push((prop_text, val));
                                    }
                                }
                            }
                        }
                    }
                    continue;
                } else if matches!(text.as_str(), "\\override" | "\\revert") {
                    // Skip property assignments
                    i += 1;
                    while i < children.len() {
                        let peek = children[i].kind();
                        if matches!(
                            peek,
                            "escaped_word"
                                | "named_context"
                                | "expression_block"
                                | "parallel_music"
                        ) {
                            break;
                        }
                        i += 1;
                    }
                    continue;
                } else if text == "\\addlyrics" {
                    // `STAFF \addlyrics { ... }` inside <<...>>: lyrics attach
                    // to the preceding staff. Without this case the lyric
                    // block fell through to the music walker and syllables
                    // that are valid pitch names became phantom notes.
                    if let Some(next) = children.get(i + 1) {
                        if add_lyrics(state, *next) {
                            i += 1;
                        }
                    }
                } else {
                    // A plain music variable is a simultaneous branch; so is a
                    // command, whose events belong to the staff from the
                    // block's start (`\new Staff << \time 2/4 \transposition c
                    // \music >>`, Mutopia's way): read as unknown variables,
                    // they were lost.
                    begin_branch(state);
                    i = super::music::handle_escaped_word(state, children, i, &text);
                    state.flush_voice();
                    end = end.max(state.pos);
                    continue;
                }
            }
            _ => {}
        }
        i += 1;
    }

    // Apply deferred \set properties to all parts created in this block
    if !deferred_props.is_empty() {
        for pb in state.parts[parts_before..].iter_mut() {
            for (prop, val) in &deferred_props {
                let prop_name = prop.split('.').next_back().unwrap_or(prop);
                match prop_name {
                    "instrumentName" => pb.part.name = val.clone(),
                    "shortInstrumentName" => pb.part.abbreviation = val.clone(),
                    "midiInstrument" => pb.part.midi_instrument = val.clone(),
                    _ => {}
                }
            }
        }
    }

    state.origin = saved_origin;
    state.current_voice_number = lane;
    state.voice_tag = tag;
    state.set_pos(end);
}

/// Extract context type and context name from a `named_context` node.
/// For `\new Staff`, returns ("Staff", "").
/// For `\context Voice = "melodySop"`, returns ("Voice", "melodySop").
pub(super) fn extract_named_context<'a>(state: &WalkState<'a>, node: Node<'a>) -> (String, String) {
    state
        .context_reentry
        .set(state.text(node).trim_start().starts_with("\\context"));
    let mut context = String::new();
    let mut name = String::new();
    let mut cursor = node.walk();
    let children: Vec<_> = node.children(&mut cursor).collect();
    let mut found_symbol = false;
    let mut found_eq = false;
    for child in &children {
        match child.kind() {
            "symbol" if !found_symbol => {
                context = state.text(*child).to_string();
                found_symbol = true;
            }
            "punctuation" if found_symbol && state.text(*child) == "=" => {
                found_eq = true;
            }
            "string" if found_eq => {
                name = extract_string_value(state, *child);
            }
            "symbol" if found_eq => {
                name = state.text(*child).to_string();
            }
            _ => {}
        }
    }
    (context, name)
}

/// After parsing a `named_context` node, consume the body (which might be
/// `\relative { ... }`, `{ ... }`, `\with { ... } { ... }`, etc.).
/// Returns the next index to process.
pub(super) fn walk_context_body(
    state: &mut WalkState,
    children: &[Node],
    mut i: usize,
    context: &str,
    name: &str,
) -> usize {
    // After a comment the grammar leaves `= name` out of the node: it comes
    // next, and was read as music (`\new Voice = c { … }`, a note).
    let mut name = name.to_string();
    if children.get(i).is_some_and(|n| state.text(*n) == "=") {
        i += 1;
        match children.get(i) {
            Some(n) if n.kind() == "string" => {
                name = extract_string_value(state, *n);
                i += 1;
            }
            Some(n) if n.kind() == "symbol" => {
                name = state.text(*n).to_string();
                i += 1;
            }
            _ => {}
        }
    }
    let name = name.as_str();
    // Lyrics context: don't create a music part, parse lyrics instead
    if context == "Lyrics" {
        return walk_lyrics_context(state, children, i, name);
    }

    // Voice context: no new part — the voice's music goes into the current
    // staff (its own lane when it overlaps music already there).
    if context == "Voice" || context == "DrumVoice" {
        i = skip_with_block(state, children, i);
        // Its own voice for lyrics: a named one continues where it was met
        // before. Music after it in the staff stays in it (LilyPond keeps
        // the Voice), unless it was a branch of a `<< >>`.
        state.voice_tag = match state.voice_tags.get(name) {
            Some(&tag) => tag,
            None => {
                state.open_voice();
                let tag = state.voice_tag;
                if !name.is_empty() {
                    state.voice_tags.insert(name.to_string(), tag);
                }
                tag
            }
        };
        return walk_body(state, children, i);
    }

    // NullVoice: invisible notes that only carry lyric timing. Walk them for
    // their side effects, then drop them; lyrics sent to it land on the staff.
    if context == "NullVoice" {
        i = skip_with_block(state, children, i);
        state.flush_voice();
        let host_voice = state.voice_tag;
        let (pos, voice_start) = (state.pos, state.voice_start);
        let before = state.parts.len();
        state.new_part("NullVoice", "");
        let tag = state.voice_tag;
        state.pos = pos;
        state.voice_start = pos;
        i = walk_body(state, children, i);
        state.flush_voice();
        let end = state.pos;
        // Its notes are not music: kept aside for the lyrics sung on it.
        let mut shadow: Vec<(Frac, crate::ir::note::VoiceElement)> = state
            .parts
            .drain(before..)
            .flat_map(|pb| pb.tl.lanes.into_values().flatten())
            .collect();
        shadow.sort_by_key(|(on, _)| *on);
        state.null_voices.insert(tag, shadow);
        state.pos = end;
        state.voice_start = voice_start.max(end);
        state.voice_tag = host_voice;
        if !name.is_empty() {
            state.voice_tags.insert(name.to_string(), tag);
        }
        return i;
    }

    // Dynamics: a lane of spacers carrying dynamics, hairpins and pedals. It is
    // its own part until assembly folds it into the staff it belongs to.
    if context == "Dynamics" {
        i = skip_with_block(state, children, i);
        state.new_part(context, name);
        return walk_body(state, children, i);
    }

    // ChordNames context: parse chordmode harmonies (inline or via variable) and
    // queue them to be attached to the melody part once the score is assembled.
    // Does not create a part of its own.
    if context == "ChordNames" {
        // Skip optional \with { ... }
        while i < children.len() {
            let node = children[i];
            if node.kind() == "escaped_word" && state.text(node) == "\\with" {
                if let Some(next) = children.get(i + 1) {
                    if next.kind() == "expression_block" {
                        i += 2;
                        continue;
                    }
                }
            }
            break;
        }
        // Body: `\chordmode { ... }` | `\chords { ... }` | `{ ... }` | `\var`
        if let Some(node) = children.get(i) {
            match node.kind() {
                "escaped_word" => {
                    let text = state.text(*node).to_string();
                    if text == "\\chordmode" || text == "\\chords" {
                        i += 1;
                        if let Some(blk) = children.get(i) {
                            if blk.kind() == "expression_block" {
                                let entries = parse_chordmode_block(state, *blk);
                                state.pending_harmonies.extend(entries);
                                i += 1;
                            }
                        }
                    } else {
                        // Variable reference: pull harmonies if the variable was a chordmode.
                        let var_name = text.trim_start_matches('\\');
                        if let Some(entries) = state.harmony_definitions.get(var_name) {
                            let entries = entries.clone();
                            state.pending_harmonies.extend(entries);
                        }
                        i += 1;
                    }
                }
                "expression_block" => {
                    let entries = parse_chordmode_block(state, *node);
                    state.pending_harmonies.extend(entries);
                    i += 1;
                }
                _ => {
                    i += 1;
                }
            }
        }
        return i;
    }

    // Grouping contexts (ChoirStaff, StaffGroup, etc.) don't produce a part;
    // they just wrap inner staves. Walk their body like a score block.
    let is_grouping = matches!(
        context,
        "ChoirStaff" | "StaffGroup" | "GrandStaff" | "PianoStaff"
    );

    if is_grouping {
        let is_piano_staff = matches!(context, "PianoStaff" | "GrandStaff");
        let mut with_props = std::collections::HashMap::new();

        // Parse optional \with { ... }
        while i < children.len() {
            let node = children[i];
            if node.kind() == "escaped_word" && state.text(node) == "\\with" {
                if let Some(next) = children.get(i + 1) {
                    if next.kind() == "expression_block" {
                        with_props = parse_with_block(state, *next);
                        i += 2;
                        continue;
                    }
                }
            }
            break;
        }

        state.flush_voice();
        let parts_before = state.parts.len();

        // Consume the body block (parallel music, expression_block, or variable)
        if let Some(node) = children.get(i) {
            match node.kind() {
                "parallel_music" => {
                    walk_parallel_music(state, *node);
                    i += 1;
                }
                "expression_block" => {
                    walk_score_block(state, *node);
                    i += 1;
                }
                "escaped_word" => {
                    i = walk_body(state, children, i);
                }
                _ => {}
            }
        }

        // For PianoStaff/GrandStaff: combine the newly created parts into one
        // multi-staff part. The function counts only real Staff parts as staves
        // and folds any interleaved Dynamics contexts in as directions.
        state.flush_voice();
        if is_piano_staff && state.parts.len() > parts_before {
            merge_piano_staff_parts(state, parts_before, &with_props);
        }

        return i;
    }

    // Remember old relative state
    let was_relative = state.in_relative;
    let old_ref = state.relative_ref;
    let old_prev = state.prev_pitch;

    // `\context Staff` inside that staff continues it; `\new Staff` starts one.
    let reenter = state.context_reentry.take()
        && state.parts.last().is_some_and(|pb| {
            pb.context == context && (name.is_empty() || pb.id == name || pb.part.name == name)
        });
    if !reenter {
        state.new_part(context, name);
        if context == "DrumStaff" {
            super::music::add_percussion_clef(state);
        }
    }
    let inside = state
        .parts
        .last()
        .map(|pb| (pb.context.clone(), pb.id.clone()));
    let outside = std::mem::replace(&mut state.enclosing, inside);

    while i < children.len() {
        let node = children[i];
        match node.kind() {
            "escaped_word" => {
                let text = state.text(node).to_string();
                match text.as_str() {
                    "\\relative" => {
                        i += 1;
                        i = consume_relative(state, children, i);
                        continue;
                    }
                    "\\transpose" => {
                        i += 1;
                        i = consume_transpose(state, children, i);
                        continue;
                    }
                    "\\with" => {
                        // Parse \with { ... } for known properties
                        if let Some(next) = children.get(i + 1) {
                            if next.kind() == "expression_block" {
                                let props = parse_with_block(state, *next);
                                if let Some(part) = state.parts.last_mut().map(|pb| &mut pb.part) {
                                    if let Some(v) = props.get("instrumentName") {
                                        part.name = v.clone();
                                    }
                                    if let Some(v) = props.get("shortInstrumentName") {
                                        part.abbreviation = v.clone();
                                    }
                                    if let Some(v) = props.get("midiInstrument") {
                                        part.midi_instrument = v.clone();
                                    }
                                }
                                i += 2;
                                continue;
                            }
                        }
                    }
                    _ => {
                        i = walk_body(state, children, i);
                        break;
                    }
                }
            }
            _ => {
                i = walk_body(state, children, i);
                break;
            }
        }
        i += 1;
    }

    state.enclosing = outside;
    // Restore relative state for other parts
    state.in_relative = was_relative;
    state.relative_ref = old_ref;
    state.prev_pitch = old_prev;

    i
}

/// `\new Lyrics [\with { … }] [\lyricmode] [\lyricsto VOICE] { … }` (or a
/// lyric variable): a lyric line sung on VOICE, which may be named inside
/// the block.
fn walk_lyrics_context(
    state: &mut WalkState,
    children: &[Node],
    mut i: usize,
    _name: &str,
) -> usize {
    i = skip_with_block(state, children, i);
    let mut voice: Option<String> = None;
    while let Some(&node) = children.get(i) {
        match node.kind() {
            "escaped_word" => match state.text(node) {
                "\\lyricmode" | "\\lyrics" => i += 1,
                "\\lyricsto" => {
                    voice = lyricsto_name(state, children, i + 1);
                    i += 1 + usize::from(voice.is_some());
                }
                var => {
                    if let Some(tokens) = state
                        .lyric_definitions
                        .get(var.trim_start_matches('\\'))
                        .cloned()
                    {
                        let target = match voice {
                            Some(v) => LyricTarget::Voice(v),
                            None => LyricTarget::Timed {
                                tag: state.last_tag,
                                start: state.pos,
                            },
                        };
                        state.pending_lyrics.push(LyricJob { target, tokens });
                    }
                    return i + 1;
                }
            },
            "expression_block" => {
                let tokens = parse_lyric_block(state, node);
                // Without `\lyricsto`, the syllables' own lengths place them.
                let target = match voice.or_else(|| extract_lyricsto_voice(state, node)) {
                    Some(voice) => LyricTarget::Voice(voice),
                    None => LyricTarget::Timed {
                        tag: state.last_tag,
                        start: state.pos,
                    },
                };
                state.pending_lyrics.push(LyricJob { target, tokens });
                return i + 1;
            }
            _ => break,
        }
    }
    i
}

/// Merge the parts created inside a PianoStaff/GrandStaff into a single
/// multi-staff part. `parts_before` is the index of the first new part.
///
/// Only real **Staff** parts become staves; interleaved **Dynamics** contexts
/// (spacer-only parts carrying dynamics/pedal/markup) are folded into the
/// combined part as directions, regardless of their position. This is
/// essential for scores like repeats.ly where a `\new Dynamics` lane appears
/// before/between the staves.
///
/// Everything is positioned, so the staves simply overlay: each staff's lanes
/// are renumbered past the staves before it and its elements and clefs are
/// stamped with its staff number.
fn merge_piano_staff_parts(
    state: &mut WalkState,
    parts_before: usize,
    with_props: &std::collections::HashMap<String, String>,
) {
    let window: Vec<PartBuild> = state.parts.drain(parts_before..).collect();
    // A staff of spacers is a staff still when `\change Staff` moves music
    // onto it, and no staff with music has its name (as the variable's
    // staff does in `\context Staff = "upper" << \global \upper >>`).
    let mut targets = state.staff_change_targets(&window);
    for pb in window.iter().filter(|pb| !part_is_dynamics_only(pb)) {
        targets.remove(&pb.id);
    }
    let (mut dynamics, staves): (Vec<PartBuild>, Vec<PartBuild>) =
        window.into_iter().partition(|pb| {
            part_is_dynamics_only(pb) && !(pb.context != "Dynamics" && targets.contains(&pb.id))
        });

    if staves.is_empty() {
        // Degenerate PianoStaff with no real staves — restore the parts.
        state.parts.extend(dynamics);
        return;
    }

    // Staff numbers are `u8`: a group of more staves cannot be one part.
    let Ok(num_staves) = u8::try_from(staves.len()) else {
        state.refuse(format!(
            "a staff group has {} staves; at most 255 fit in one part",
            staves.len()
        ));
        return;
    };
    let mut staves = staves.into_iter();
    let first = staves.next().unwrap();
    let mut base = PartBuild {
        tl: Timeline::default(),
        ..first.clone()
    };
    let staves: Vec<PartBuild> = std::iter::once(first).chain(staves).collect();
    // `\change Staff` names a staff of the group; k < num_staves ≤ 255.
    let names: std::collections::HashMap<String, u8> = staves
        .iter()
        .enumerate()
        .filter(|(_, pb)| !pb.id.is_empty())
        .map(|(k, pb)| (pb.id.clone(), k as u8 + 1))
        .collect();
    let mut lane_offset = 0u8;
    for (k, mut pb) in staves.into_iter().enumerate() {
        pb.tl.fold_spacer_lanes();
        let top_lane = pb.tl.lanes.keys().copied().max().unwrap_or(0);
        let mut tl = pb.tl.into_staff(k as u8 + 1, lane_offset);
        state.place_staff_changes(&mut tl, &names);
        base.tl.absorb(tl);
        lane_offset = lane_offset.saturating_add(top_lane);
    }
    for d in &mut dynamics {
        d.tl.fold_spacer_lanes();
        base.tl.events.append(&mut d.tl.events);
    }
    base.part.staves = num_staves;

    // Apply \with properties, or derive name from the staff.
    if let Some(v) = with_props.get("instrumentName") {
        base.part.name = v.clone();
    } else if !base.part.name.is_empty() {
        // Strip trailing " N" suffix (e.g. "Piano 1" → "Piano")
        let name = base.part.name.trim_end();
        if let Some(pos) = name.rfind(' ') {
            let suffix = &name[pos + 1..];
            if suffix.chars().all(|c| c.is_ascii_digit()) {
                base.part.name = name[..pos].to_string();
            }
        }
    }
    if let Some(v) = with_props.get("shortInstrumentName") {
        base.part.abbreviation = v.clone();
    }
    if let Some(v) = with_props.get("midiInstrument") {
        base.part.midi_instrument = v.clone();
    }

    // Assign each direction to a staff with the right placement for a piano
    // grand staff (pedal below the bottom staff; dynamics/hairpins below the
    // top staff). Note-attached dynamics are emitted separately.
    for (_, ev) in &mut base.tl.events {
        if let Event::Direction(dir) = ev {
            assign_piano_direction_staff(dir, num_staves);
        }
    }

    // Put the combined part back where the window started.
    state.parts.insert(parts_before, base);
}

/// Skip an optional `\with { ... }` block at `i`.
fn skip_with_block(state: &WalkState, children: &[Node], mut i: usize) -> usize {
    while i + 1 < children.len()
        && children[i].kind() == "escaped_word"
        && state.text(children[i]) == "\\with"
        && children[i + 1].kind() == "expression_block"
    {
        i += 2;
    }
    i
}

/// Walk a context's body — `{ … }`, `<< … >>`, `\relative`/`\transpose …`, or
/// a variable — into the current part. Returns the index after it.
pub(super) fn walk_body(state: &mut WalkState, children: &[Node], i: usize) -> usize {
    let Some(&node) = children.get(i) else {
        return i;
    };
    match node.kind() {
        "expression_block" => {
            walk_music_block(state, node);
            i + 1
        }
        "parallel_music" => {
            walk_parallel_music(state, node);
            i + 1
        }
        // `\new Staff \new Voice { … }`
        "named_context" => {
            let (context, name) = extract_named_context(state, node);
            walk_context_body(state, children, i + 1, &context, &name)
        }
        "escaped_word" => {
            let text = state.text(node).to_string();
            match text.as_str() {
                "\\relative" => consume_relative(state, children, i + 1),
                "\\transpose" => consume_transpose(state, children, i + 1),
                // The block after a mode reads the mode itself.
                "\\drummode" | "\\chordmode" | "\\figuremode" | "\\lyricmode" | "\\notemode"
                | "\\drums" | "\\chords" | "\\figures" | "\\lyrics" => {
                    walk_body(state, children, i + 1)
                }
                "\\fixed" => {
                    let mut j = i + 1;
                    let mut marks = 0i32;
                    while let Some(n) = children.get(j) {
                        if n.kind() == "symbol" {
                            j += 1;
                        } else if n.kind() == "punctuation" && state.text(*n) == "'" {
                            marks += 1;
                            j += 1;
                        } else if n.kind() == "punctuation" && state.text(*n) == "," {
                            marks -= 1;
                            j += 1;
                        } else {
                            break;
                        }
                    }
                    let saved = (state.in_relative, state.relative_depth, state.fixed_octaves);
                    state.in_relative = false;
                    state.relative_depth = 0;
                    state.fixed_octaves = marks;
                    let end = walk_body(state, children, j);
                    (state.in_relative, state.relative_depth, state.fixed_octaves) = saved;
                    end
                }
                _ if state.resolve_variable(text.trim_start_matches('\\')) => i + 1,
                _ => i,
            }
        }
        _ => i,
    }
}

/// Read an assignment's value on its own: from its `\relative` start pitch
/// when it has one, else absolute, whatever the definitions and movements
/// before it left behind (`capture_variable` puts the state back after it).
pub(super) fn enter_assignment(state: &mut WalkState, relative: Option<Pitch>) {
    state.in_relative = relative.is_some();
    state.relative_ref = relative;
    state.prev_pitch = relative;
}

/// Walk a variable's body in isolation, from position 0, and capture what it
/// defines: the parts it built (`as_parts`), or its music as a timeline.
pub(super) fn capture_variable<R>(
    state: &mut WalkState,
    as_parts: bool,
    block: Option<(usize, usize, crate::ir::language::PitchLanguage)>,
    walk: impl FnOnce(&mut WalkState) -> R,
) -> (VarDef, R) {
    state.flush_voice();
    let saved_parts = std::mem::take(&mut state.parts);
    // The variable's own music: the voice using it takes it over.
    let saved_tags = (state.voice_tag, state.last_tag);
    state.voice_tag = super::state::CAPTURE_VOICE;
    let saved_staff = state.voice_staff.remove(&super::state::CAPTURE_VOICE);
    let saved_pos = (state.pos, state.voice_start, state.origin);
    // Parts a variable defines are numbered where it is used.
    let saved_counter = state.part_counter;
    let (old_relative, old_mode, old_ref, old_prev) = (
        state.in_relative,
        state.mode,
        state.relative_ref,
        state.prev_pitch,
    );
    let main_lane = state.current_voice_number;
    state.pos = Frac::from_integer(0);
    state.voice_start = state.pos;
    state.origin = state.pos;

    let result = walk(state);
    state.flush_voice();
    let len = state.pos;

    let parts = std::mem::replace(&mut state.parts, saved_parts);
    (state.voice_tag, state.last_tag) = saved_tags;
    let staff_after = state.voice_staff.remove(&super::state::CAPTURE_VOICE);
    if let Some(change) = saved_staff {
        state
            .voice_staff
            .insert(super::state::CAPTURE_VOICE, change);
    }
    (state.pos, state.voice_start, state.origin) = saved_pos;
    state.part_counter = saved_counter;
    // Restore state so variable definitions don't leak context
    state.in_relative = old_relative;
    state.mode = old_mode;
    state.relative_ref = old_ref;
    state.prev_pitch = old_prev;
    state.current_voice_number = main_lane;

    let def = if as_parts {
        VarDef::Parts(parts)
    } else {
        let mut tl = Timeline::default();
        for pb in parts {
            tl.absorb(pb.tl);
        }
        VarDef::Music {
            tl,
            len,
            main_lane,
            block,
            dealt: None,
            staff_after,
        }
    };
    (def, result)
}
