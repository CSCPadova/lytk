//! `\parallelMusic #'(a b …) { … }`: music written bar by bar for several
//! voices. The bar checks split the music into segments, and segment *k*
//! goes to voice *k* mod *n*; each name is then defined as its segments one
//! after the other, as LilyPond's own `parallelMusic` does.
//!
//! LilyPond splits music it has already parsed: durations and the pitches of
//! a `\relative` inside the block follow the order written, across voices,
//! while what each segment does (its notes, clefs, stems) is its voice's
//! alone. So a voice is read by walking the whole block and keeping only its
//! own segments ([`deal`]): the other voices' segments are walked too, into
//! nothing. A `\relative` around a voice where it is used goes on from that
//! voice's own previous segment instead, since it applies to the voice's
//! music once dealt.

use tree_sitter::Node;

use crate::ir::articulation::Placement;
use crate::ir::duration::Frac;
use crate::ir::note::StemDirection;
use crate::ir::pitch::Pitch;

use super::state::{PartBuild, VarDef, WalkState};
use super::walk::{capture_variable, enter_assignment, walk_body};

/// Most voices one block may name. Each is a walk of the whole block, so
/// the bound keeps a block's reading linear in its size; scores name a few.
pub(super) const MAX_VOICES: usize = 64;

/// A `\parallelMusic` block being read for one of its voices.
pub(super) struct Deal {
    voices: usize,
    /// The voice read: the segments it keeps are `keep`, `keep + voices`, …
    keep: usize,
    /// The segment being walked (bar checks so far).
    segment: usize,
    /// `relative_depth` where the block starts: a `\relative` around it is a
    /// voice's own, one inside it runs through every voice.
    relative_depth: u32,
    /// The kept voice's place while another voice's segment is walked.
    away: Option<Kept>,
    /// Where the kept segment being walked started.
    segment_start: Frac,
    /// The kept segments' lengths, in order.
    lengths: Vec<Frac>,
}

/// What the kept voice leaves behind while another voice's segment is read.
struct Kept {
    parts: Vec<PartBuild>,
    part_counter: u32,
    pos: Frac,
    voice_start: Frac,
    origin: Frac,
    prev_pitch: Option<Pitch>,
    settings: Settings,
}

/// What a segment sets for the rest of its voice: in LilyPond these are
/// music, so another voice's segments don't change them.
#[derive(Clone, Copy)]
struct Settings {
    stem_direction: Option<StemDirection>,
    once_stem: Option<Option<StemDirection>>,
    slur_placement: Placement,
    auto_beam_off: bool,
    current_voice_number: u8,
    /// The staff a `\change Staff` moved the voice to.
    staff: Option<u32>,
}

impl Settings {
    fn of(state: &WalkState) -> Self {
        Self {
            stem_direction: state.stem_direction,
            once_stem: state.once_stem,
            slur_placement: state.slur_placement,
            auto_beam_off: state.auto_beam_off,
            current_voice_number: state.current_voice_number,
            staff: state.voice_staff.get(&state.voice_tag).copied(),
        }
    }

    fn restore(self, state: &mut WalkState) {
        state.stem_direction = self.stem_direction;
        state.once_stem = self.once_stem;
        state.slur_placement = self.slur_placement;
        state.auto_beam_off = self.auto_beam_off;
        state.current_voice_number = self.current_voice_number;
        match self.staff {
            Some(change) => state.voice_staff.insert(state.voice_tag, change),
            None => state.voice_staff.remove(&state.voice_tag),
        };
    }
}

/// What reading a block for one voice found.
pub(super) struct Dealt {
    /// Bar checks that split the block.
    pub(super) bar_checks: usize,
    /// The voice's segments' lengths, in order.
    pub(super) lengths: Vec<Frac>,
}

/// Walk a `\parallelMusic` block (`walk`) for voice `keep` of `voices`: the
/// music it writes is that voice's segments, one after the other, from the
/// current position.
pub(super) fn deal<R>(
    state: &mut WalkState,
    voices: usize,
    keep: usize,
    walk: impl FnOnce(&mut WalkState) -> R,
) -> (R, Dealt) {
    let outer = state.deal.take();
    state.dealing += 1;
    let mut deal = Deal {
        voices,
        keep,
        segment: 0,
        relative_depth: state.relative_depth,
        away: None,
        segment_start: state.pos,
        lengths: Vec::new(),
    };
    if keep != 0 {
        leave(state, &mut deal);
    }
    state.deal = Some(deal);
    let result = walk(state);
    let mut deal = state.deal.take().expect("the block's deal");
    state.deal = outer;
    state.dealing -= 1;
    if deal.away.is_some() {
        come_back(state, &mut deal);
    } else {
        state.flush_voice();
        // A last segment after the last bar check, if it has music.
        if state.pos != deal.segment_start {
            deal.lengths.push(state.pos - deal.segment_start);
        }
    }
    let dealt = Dealt {
        bar_checks: deal.segment,
        lengths: deal.lengths,
    };
    (result, dealt)
}

/// Walk `walk` with no `\parallelMusic` block splitting it: its bar checks
/// are its own (a `<< >>` in the block, a variable read again).
pub(super) fn undealt<R>(state: &mut WalkState, walk: impl FnOnce(&mut WalkState) -> R) -> R {
    let outer = state.deal.take();
    let result = walk(state);
    state.deal = outer;
    result
}

/// A bar check: in a `\parallelMusic` block, the next segment starts, and
/// the next voice's.
pub(super) fn bar_check(state: &mut WalkState) {
    // Every voice's walk passes every bar check: each counts against the
    // reading's bound, so many voices of many bars stop it.
    if state.deal.is_none() || !state.spend(1) {
        return;
    }
    let Some(mut deal) = state.deal.take() else {
        return;
    };
    let was_kept = deal.away.is_none();
    if was_kept {
        deal.lengths.push(state.pos - deal.segment_start);
    }
    deal.segment += 1;
    let kept = deal.segment % deal.voices == deal.keep;
    match (was_kept, kept) {
        (true, false) => leave(state, &mut deal),
        (false, true) => come_back(state, &mut deal),
        _ => {}
    }
    if kept {
        deal.segment_start = state.pos;
    }
    state.deal = Some(deal);
}

/// Put the kept voice aside: what follows is another voice's, walked into
/// nothing.
fn leave(state: &mut WalkState, deal: &mut Deal) {
    state.flush_voice();
    deal.away = Some(Kept {
        parts: std::mem::take(&mut state.parts),
        part_counter: state.part_counter,
        pos: state.pos,
        voice_start: state.voice_start,
        origin: state.origin,
        prev_pitch: state.prev_pitch,
        settings: Settings::of(state),
    });
}

/// Back to the kept voice, where it stopped; the other voice's music is
/// dropped.
fn come_back(state: &mut WalkState, deal: &mut Deal) {
    state.current_voice.clear();
    let kept = deal.away.take().expect("a voice put aside");
    state.parts = kept.parts;
    state.part_counter = kept.part_counter;
    state.pos = kept.pos;
    state.voice_start = kept.voice_start;
    state.origin = kept.origin;
    kept.settings.restore(state);
    // A `\relative` around the block is the voice's own: it goes on from
    // the voice's last pitch. One opened inside the block goes on from the
    // last pitch written, whichever voice's.
    if state.relative_depth == deal.relative_depth {
        state.prev_pitch = kept.prev_pitch;
    }
}

/// `\parallelMusic` (at `children[i - 1]`): its voices' names and the block
/// after them. Defines each name as its voice's music, unless the block has
/// no bar check. It is no music itself. Returns the next index.
pub(super) fn consume_parallel_music(state: &mut WalkState, children: &[Node], i: usize) -> usize {
    let word = children[i - 1];
    let mut body = i;
    let names = voice_names(state, children, &mut body);
    if names.is_empty() {
        state.unread_command(word, "parallelMusic");
        return i;
    }
    if state.dealing > 0 {
        // LilyPond reads one inside another; no score does, and each would
        // multiply the walks of the block around it.
        state.warn(
            word,
            "parallel-music",
            "`\\parallelMusic` inside another: not read".to_string(),
        );
        return music_end(state, children, body);
    }
    if names.len() > MAX_VOICES {
        state.warn(
            word,
            "unsupported-value",
            format!(
                "`\\parallelMusic` with {} voices, more than {MAX_VOICES}: not read",
                names.len()
            ),
        );
        return music_end(state, children, body);
    }
    // A block of plain music is read again for a voice used inside
    // `\relative`; one under its own `\relative` keeps its pitches.
    let block = children
        .get(body)
        .filter(|n| n.kind() == "expression_block")
        .map(|b| (b.start_byte(), b.end_byte(), state.language));
    let mut next = body;
    let mut defs = Vec::with_capacity(names.len());
    let mut lengths = Vec::with_capacity(names.len());
    let mut bar_checks = 0;
    // Each voice starts from the settings before the block, and leaves them
    // as they were: the block is no music.
    let before = Settings::of(state);
    // What a bare note and `q` repeat: every walk reads the same text.
    let (duration, chord) = (
        state.last_duration.clone(),
        state.last_chord_pitches.clone(),
    );
    for voice in 0..names.len() {
        if !state.spend(1) {
            return next;
        }
        before.restore(state);
        state.last_duration = duration.clone();
        state.last_chord_pitches.clone_from(&chord);
        let (mut def, (end, dealt)) = capture_variable(state, false, block, |state| {
            enter_assignment(state, None);
            deal(state, names.len(), voice, |state| {
                walk_body(state, children, body)
            })
        });
        if let VarDef::Music { dealt: d, .. } = &mut def {
            *d = Some((names.len(), voice));
        }
        next = end;
        bar_checks = dealt.bar_checks;
        defs.push(def);
        lengths.push(dealt.lengths);
        if state.stopped() {
            return next;
        }
    }
    before.restore(state);
    if bar_checks == 0 {
        state.warn(
            word,
            "parallel-music",
            "`\\parallelMusic` without bar checks: its voices are not defined".to_string(),
        );
        return next;
    }
    if let Some(bar) = (0..)
        .take_while(|&b| lengths.iter().all(|l| b < l.len()))
        .find(|&b| lengths.windows(2).any(|w| w[0][b] != w[1][b]))
    {
        state.warn(
            word,
            "parallel-music",
            format!(
                "bar {} of `\\parallelMusic` has different lengths in its voices",
                bar + 1
            ),
        );
    }
    for (name, def) in names.into_iter().zip(defs) {
        state.assigned.insert(name.clone());
        state.definitions.insert(name, def);
    }
    next
}

/// The voices' names after `\parallelMusic`, at `children[*at]`: a quoted
/// Scheme list (`#'(a b c)`) or a symbol list (`a,b,c`, `a.b.c`). Moves `*at`
/// past them.
fn voice_names(state: &WalkState, children: &[Node], at: &mut usize) -> Vec<String> {
    let Some(&first) = children.get(*at) else {
        return Vec::new();
    };
    if first.kind() == "embedded_scheme" {
        let text = state.text(first);
        let names: Option<Vec<String>> = text
            .strip_prefix('#')
            .and_then(|t| t.trim_start().strip_prefix('\''))
            .and_then(|t| t.trim().strip_prefix('('))
            .and_then(|t| t.strip_suffix(')'))
            .map(|t| t.split_whitespace().map(str::to_string).collect());
        return match names {
            Some(names) => {
                *at += 1;
                names
            }
            None => Vec::new(),
        };
    }
    let mut names = Vec::new();
    while let Some(&n) = children.get(*at).filter(|n| n.kind() == "symbol") {
        names.extend(state.text(n).split('.').map(str::to_string));
        *at += 1;
        match children.get(*at) {
            Some(&p) if p.kind() == "punctuation" && matches!(state.text(p), "," | ".") => {
                *at += 1;
            }
            _ => break,
        }
    }
    names
}

/// The index after the music at `children[at]` (a block, or `\relative`,
/// `\fixed` and the like with theirs), without reading it.
fn music_end(state: &WalkState, children: &[Node], mut at: usize) -> usize {
    while let Some(n) = children.get(at) {
        at += 1;
        if n.kind() == "expression_block" {
            return at;
        }
        let modifier = n.kind() == "escaped_word"
            && matches!(state.text(*n), "\\relative" | "\\fixed" | "\\transpose");
        let argument = matches!(n.kind(), "symbol" | "punctuation" | "comment");
        if !modifier && !argument {
            return at - 1;
        }
    }
    at
}
