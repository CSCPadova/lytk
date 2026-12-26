//! Positioned, measure-free content of a part under construction, and the one
//! bar-splitter that turns it into measures.
//!
//! The walk never builds measures. Every note, rest and chord is placed at its
//! absolute onset in a voice *lane*; every attribute, direction, barline,
//! harmony and figure is an event at an absolute position. Simultaneous music
//! (`<< … \\ … >>`, `<< {…} {…} >>`, parallel variables, the staves of a
//! PianoStaff) overlays by position, so there is nothing to merge by index.
//!
//! Bars are made once, at score assembly, from a score-wide [`Grid`] — the
//! LilyPond model, where `Timing` lives in the Score context: bar lines fall on
//! the meter grid (anchored at the start, at `\partial` and at every `\time`),
//! an explicit barline (`\bar`, repeat and volta edges) adds a boundary without
//! moving the grid, and a `\cadenzaOn … \cadenzaOff` span is one free bar. Bar
//! checks (`|`) are only checks, as in LilyPond.

use std::collections::BTreeMap;

use crate::ir::articulation::{StartStop, TieEvent};
use crate::ir::direction::{
    Barline, BarlineLocation, BarlineType, Direction, EndingType, RepeatDirection,
};
use crate::ir::duration::{Duration, Frac};
use crate::ir::harmony::{FiguredBass, Harmony};
use crate::ir::measure::{
    Clef, KeySignature, Measure, MeasureAttributes, TimeSignature, Transpose,
};
use crate::ir::notate::notate;
use crate::ir::note::{Note, Rest, VoiceElement};
use crate::ir::part::Part;
use crate::ir::score::{Score, ScoreChild, ScoreMetadata};
use crate::ir::voice::Voice;

/// Something that happens at a position but is not a voice element.
#[derive(Clone, Debug)]
pub(crate) enum Event {
    Time(TimeSignature),
    /// `\set Score.measureLength`: changes the bar length without a signature.
    MeasureLength(Frac),
    Key(KeySignature),
    /// A transposing instrument from here on.
    Transpose(Transpose),
    /// Clef for a staff (1 until the part is folded into a PianoStaff).
    Clef(u8, Clef),
    Direction(Box<Direction>),
    /// A barline at the start of the bar beginning here.
    LeftBarline(Barline),
    /// A barline at the end of the bar ending here.
    RightBarline(Barline),
    Harmony(Harmony),
    FiguredBass(FiguredBass),
    CadenzaOn,
    CadenzaOff,
    /// `\partial d`: the bar in progress here has only `d` left.
    Partial(Frac),
    /// `\set Timing.measurePosition = m`: the bar in progress here started
    /// `m` ago, or for a negative `m` has only `-m` left (as `\partial -m`).
    MeasurePosition(Frac),
}

/// Positioned content of one part (or of a variable, relative to 0).
#[derive(Clone, Debug, Default)]
pub(crate) struct Timeline {
    /// Voice lanes (lane number = IR voice number), each onset-ordered.
    pub(crate) lanes: BTreeMap<u8, Vec<(Frac, VoiceElement)>>,
    pub(crate) events: Vec<(Frac, Event)>,
}

fn zero() -> Frac {
    Frac::from_integer(0)
}

impl Event {
    pub(crate) fn direction(d: Direction) -> Event {
        Event::Direction(Box::new(d))
    }
}

impl Timeline {
    pub(crate) fn add(&mut self, pos: Frac, ev: Event) {
        self.events.push((pos, ev));
    }

    /// Record a barline at `pos`, splitting combined close+open barlines
    /// (`::`, or `|:` closing an ending) into right and left events.
    pub(crate) fn add_barline(&mut self, pos: Frac, b: &Barline) {
        use BarlineType::{Regular, RepeatBackward, RepeatBoth, RepeatForward};
        let forward = matches!(b.style, RepeatForward | RepeatBoth)
            || b.repeat_direction == Some(RepeatDirection::Forward);
        let backward = matches!(b.style, RepeatBackward | RepeatBoth)
            || b.repeat_direction == Some(RepeatDirection::Backward);
        let stops = matches!(
            b.ending_type,
            Some(EndingType::Stop | EndingType::Discontinue)
        );
        let left = |mut bar: Barline| {
            bar.location = BarlineLocation::Left;
            Event::LeftBarline(bar)
        };
        let right = |mut bar: Barline| {
            bar.location = BarlineLocation::Right;
            Event::RightBarline(bar)
        };
        let evs = if forward && (backward || stops) {
            let mut close = b.clone();
            close.style = if backward { RepeatBackward } else { Regular };
            close.repeat_direction = backward.then_some(RepeatDirection::Backward);
            close.repeat_times = None;
            let open = Barline {
                style: RepeatForward,
                repeat_direction: Some(RepeatDirection::Forward),
                repeat_times: b.repeat_times,
                ..Barline::default()
            };
            vec![right(close), left(open)]
        } else {
            let opens = b.location == BarlineLocation::Left
                || b.ending_type == Some(EndingType::Start)
                || forward;
            vec![if opens {
                left(b.clone())
            } else {
                right(b.clone())
            }]
        };
        for ev in evs {
            let ev = match ev {
                Event::RightBarline(mut bar) if pos == zero() => {
                    bar.location = BarlineLocation::Left;
                    Event::LeftBarline(bar)
                }
                other => other,
            };
            self.events.push((pos, ev));
        }
    }

    /// Position after the last element or event.
    /// Elements and events held (what copying this timeline costs).
    pub(crate) fn element_count(&self) -> usize {
        self.lanes.values().map(Vec::len).sum::<usize>() + self.events.len()
    }

    pub(crate) fn end(&self) -> Frac {
        let lanes = self
            .lanes
            .values()
            .flat_map(|l| l.iter().map(|(on, e)| *on + e.metric_duration()));
        let events = self.events.iter().map(|(p, _)| *p);
        lanes.chain(events).max().unwrap_or_else(zero)
    }

    pub(crate) fn has_lane_content(&self) -> bool {
        self.lanes.values().any(|l| !l.is_empty())
    }

    /// Place a contiguous run of elements starting at `start` in `lane` — or,
    /// when that lane already holds music overlapping the run (a second
    /// simultaneous voice), in the lowest-numbered lane above it that is free
    /// over the run. Returns the lane used.
    pub(crate) fn place_run(&mut self, lane: u8, start: Frac, elems: Vec<VoiceElement>) -> u8 {
        if elems.is_empty() {
            return lane;
        }
        let end = start
            + elems
                .iter()
                .map(VoiceElement::metric_duration)
                .sum::<Frac>();
        let mut lane = lane.max(1);
        // Past lane 255 there is nowhere to go: the run shares the last one.
        while lane < u8::MAX
            && self
                .lanes
                .get(&lane)
                .is_some_and(|l| overlaps(l, start, end))
        {
            lane += 1;
        }
        let slot = self.lanes.entry(lane).or_default();
        let mut pos = start;
        for mut e in elems {
            set_voice_number(&mut e, lane);
            let d = e.metric_duration();
            // After every element already at or before `pos`, so equal onsets
            // (grace notes before their main note) keep walk order.
            let at = slot.partition_point(|(on, _)| *on <= pos);
            slot.insert(at, (pos, e));
            pos += d;
        }
        lane
    }

    /// Place a voice's elements (onset-ordered) in `lane`, one run of
    /// back-to-back elements at a time: a run that would overlap music already
    /// there moves up to the next free lane.
    pub(crate) fn place_voice(&mut self, lane: u8, elems: &[(Frac, VoiceElement)]) {
        for (start, run) in contiguous_runs(elems) {
            self.place_run(lane, start, run);
        }
    }

    /// Splice a variable's timeline in at `at`. Its `main_lane` (the lane the
    /// variable's music was written in) lands in `lane`; other lanes keep their
    /// numbers, moving up past any lane their music would overlap.
    pub(crate) fn splice(&mut self, frag: &Timeline, at: Frac, main_lane: u8, lane: u8) {
        for (&l, elems) in &frag.lanes {
            let target = if l == main_lane { lane } else { l };
            for (start, run) in contiguous_runs(elems) {
                self.place_run(target, at + start, run);
            }
        }
        for (p, ev) in &frag.events {
            self.events.push((at + *p, ev.clone()));
        }
    }

    /// Shift every position by `by` (a variable spliced in at `by`).
    pub(crate) fn shifted(mut self, by: Frac) -> Timeline {
        if by != zero() {
            for lane in self.lanes.values_mut() {
                for (on, _) in lane.iter_mut() {
                    *on += by;
                }
            }
            for (p, _) in &mut self.events {
                *p += by;
            }
        }
        self
    }

    /// Stamp a staff number on every element, clef and direction (a staff
    /// being folded into a multi-staff part), and move lanes up by `offset`
    /// so they stay disjoint from the staves before it.
    pub(crate) fn into_staff(self, staff: u8, offset: u8) -> Timeline {
        let mut lanes: BTreeMap<u8, Vec<(Frac, VoiceElement)>> = BTreeMap::new();
        for (l, elems) in self.lanes {
            let lane = l.saturating_add(offset);
            let slot = lanes.entry(lane).or_default();
            for (on, mut e) in elems {
                set_staff(&mut e, staff);
                set_voice_number(&mut e, lane);
                slot.push((on, e));
            }
            slot.sort_by_key(|(on, _)| *on);
        }
        let events = self
            .events
            .into_iter()
            .map(|(p, ev)| {
                let ev = match ev {
                    Event::Clef(_, c) => Event::Clef(staff, c),
                    Event::Direction(mut d) => {
                        if d.staff == 0 {
                            d.staff = staff;
                        }
                        Event::Direction(d)
                    }
                    other => other,
                };
                (p, ev)
            })
            .collect();
        Timeline { lanes, events }
    }

    /// Move every staff number down by `staves` (an unnumbered staff counts
    /// as staff 1) and every lane up by `offset`: a timeline of one or more
    /// staves folded in after `staves` others keeps its own layout.
    pub(crate) fn shift_staves(self, staves: u8, offset: u8) -> Timeline {
        let staff = |s: u8| s.max(1).saturating_add(staves);
        let mut lanes: BTreeMap<u8, Vec<(Frac, VoiceElement)>> = BTreeMap::new();
        for (l, elems) in self.lanes {
            let lane = l.saturating_add(offset);
            let slot = lanes.entry(lane).or_default();
            for (on, mut e) in elems {
                let s = staff(e.staff());
                set_staff(&mut e, s);
                set_voice_number(&mut e, lane);
                slot.push((on, e));
            }
            slot.sort_by_key(|(on, _)| *on);
        }
        let events = self
            .events
            .into_iter()
            .map(|(p, ev)| {
                let ev = match ev {
                    Event::Clef(s, c) => Event::Clef(staff(s), c),
                    Event::Direction(mut d) => {
                        d.staff = staff(d.staff);
                        Event::Direction(d)
                    }
                    other => other,
                };
                (p, ev)
            })
            .collect();
        Timeline { lanes, events }
    }

    /// Absorb another timeline's lanes (numbers unchanged) and events.
    pub(crate) fn absorb(&mut self, other: Timeline) {
        for (l, elems) in other.lanes {
            let slot = self.lanes.entry(l).or_default();
            slot.extend(elems);
            slot.sort_by_key(|(on, _)| *on);
        }
        self.events.extend(other.events);
    }

    /// Lanes holding only spacers (`s`, `\skip`, or `R` next to real music) are
    /// not voices: they carry dynamics, hairpins and timing. Turn what they
    /// carry into directions at the spacer's position and drop the lane.
    pub(crate) fn fold_spacer_lanes(&mut self) {
        let has_music = self
            .lanes
            .values()
            .any(|l| l.iter().any(|(_, e)| is_music(e)));
        let spacer_lanes: Vec<u8> = self
            .lanes
            .iter()
            .filter(|(_, l)| {
                !l.is_empty()
                    && l.iter().all(|(_, e)| match e {
                        VoiceElement::Rest(r) => r.is_spacer || (has_music && r.is_measure_rest),
                        _ => false,
                    })
            })
            .map(|(&n, _)| n)
            .collect();
        for n in spacer_lanes {
            for (on, e) in self.lanes.remove(&n).unwrap_or_default() {
                if let VoiceElement::Rest(r) = e {
                    let staff = if r.staff > 1 { r.staff } else { 0 };
                    for dynamic in r.dynamics {
                        self.events.push((
                            on,
                            Event::direction(Direction {
                                placement: dynamic.placement,
                                staff,
                                dynamic: Some(dynamic),
                                ..Default::default()
                            }),
                        ));
                    }
                    for wedge in r.wedges {
                        self.events.push((
                            on,
                            Event::direction(Direction {
                                placement: wedge.placement,
                                staff,
                                wedge: Some(wedge),
                                ..Default::default()
                            }),
                        ));
                    }
                    for text in r.text_directions {
                        self.events.push((
                            on,
                            Event::direction(Direction {
                                placement: text.placement,
                                staff,
                                text: Some(text),
                                ..Default::default()
                            }),
                        ));
                    }
                }
            }
        }
    }
}

/// A note, chord or real (visible) rest — anything but a spacer.
fn is_music(e: &VoiceElement) -> bool {
    !matches!(e, VoiceElement::Rest(r) if r.is_spacer || r.is_measure_rest)
}

/// Does `[start, end)` overlap an element of `lane`? A zero-length run (grace
/// notes only) collides only with an element sounding strictly across it.
///
/// A lane never holds overlapping elements and is onset-ordered, so only the
/// elements starting inside the run, and the last sounding element before it,
/// can collide: a binary search and a short local scan, not a lane-long one.
fn overlaps(lane: &[(Frac, VoiceElement)], start: Frac, end: Frac) -> bool {
    let first_after = lane.partition_point(|(on, _)| *on < end.max(start));
    let mut i = first_after;
    while i > 0 {
        i -= 1;
        let (on, e) = &lane[i];
        let dur = e.metric_duration();
        if *on < start {
            // The last element starting before the run: does it sound into it?
            // (Grace notes take no time, so look past them.)
            if dur == zero() {
                continue;
            }
            return *on + dur > start;
        }
        // Starts inside the run.
        if end > start && dur > zero() && *on < end {
            return true;
        }
    }
    false
}

/// Split a lane into maximal runs of back-to-back elements.
fn contiguous_runs(elems: &[(Frac, VoiceElement)]) -> Vec<(Frac, Vec<VoiceElement>)> {
    let mut runs: Vec<(Frac, Vec<VoiceElement>)> = Vec::new();
    let mut cursor: Option<Frac> = None;
    for (on, e) in elems {
        if cursor != Some(*on) {
            runs.push((*on, Vec::new()));
        }
        cursor = Some(*on + e.metric_duration());
        runs.last_mut().unwrap().1.push(e.clone());
    }
    runs
}

fn set_voice_number(e: &mut VoiceElement, n: u8) {
    match e {
        VoiceElement::Note(note) => note.voice = n,
        VoiceElement::Rest(r) => r.voice = n,
        VoiceElement::Chord(c) => {
            c.voice = n;
            for note in &mut c.notes {
                note.voice = n;
            }
        }
    }
}

pub(crate) fn set_staff(e: &mut VoiceElement, staff: u8) {
    match e {
        VoiceElement::Note(n) => n.staff = staff,
        VoiceElement::Rest(r) => r.staff = staff,
        VoiceElement::Chord(c) => {
            c.staff = staff;
            for n in &mut c.notes {
                n.staff = staff;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The grid: where the bars are, for every part of a score
// ---------------------------------------------------------------------------

/// Score-wide bar layout.
/// Most bars a grid holds. A bar line is cut per `bar_len` of music, so a
/// tiny bar (`\set Score.measureLength = #(ly:make-moment 1 4294967295)`) or
/// an enormous piece would otherwise make billions of them. The grid stops
/// cutting there, and readers refuse a score whose grid reaches it.
pub(crate) const MAX_BARS: usize = 100_000;

pub(crate) struct Grid {
    /// `[start, end)` of each bar, contiguous from 0.
    pub(crate) bars: Vec<(Frac, Frac)>,
    /// Bars inside a cadenza.
    senza: Vec<bool>,
    /// Meter in force from each `\time` (for parts that don't declare it).
    meters: Vec<(Frac, TimeSignature)>,
    /// The first bar is a pickup (`\partial` at the start).
    pickup: bool,
}

/// Grid control point, in the order they are applied at one position.
enum Ctl {
    CadenzaOff,
    Time(Frac, Option<TimeSignature>),
    Partial(Frac),
    /// How far into its bar this is (see [`Event::MeasurePosition`]).
    Position(Frac),
    CadenzaOn,
    Barline,
}

impl Ctl {
    fn rank(&self) -> u8 {
        match self {
            Ctl::CadenzaOff => 0,
            Ctl::Time(..) => 1,
            Ctl::Partial(_) | Ctl::Position(_) => 2,
            Ctl::CadenzaOn => 3,
            Ctl::Barline => 4,
        }
    }
}

impl Grid {
    pub(crate) fn build<'a>(timelines: impl IntoIterator<Item = &'a Timeline>) -> Grid {
        Grid::build_with(timelines, false)
    }

    /// The grid for music whose notes are tied across bar lines
    /// ([`split_tied`]): bar lines run on to the end of the music, so an
    /// over-long last note is tied into further bars instead of stretching
    /// the last one.
    pub(crate) fn build_tied<'a>(timelines: impl IntoIterator<Item = &'a Timeline>) -> Grid {
        Grid::build_with(timelines, true)
    }

    fn build_with<'a>(timelines: impl IntoIterator<Item = &'a Timeline>, to_end: bool) -> Grid {
        let mut end = zero();
        // The last point where anything starts: bar lines past it would only
        // cut an over-long last note into an empty bar.
        let mut last_start = zero();
        let mut ctls: Vec<(Frac, Ctl)> = Vec::new();
        for tl in timelines {
            end = end.max(tl.end());
            let onsets = tl.lanes.values().flat_map(|l| l.iter().map(|(on, _)| *on));
            let openers = tl.events.iter().filter_map(|(p, ev)| match ev {
                Event::RightBarline(_)
                | Event::CadenzaOff
                | Event::Partial(_)
                | Event::MeasurePosition(_) => None,
                Event::Direction(d) if d.layout_break.is_some() => None,
                _ => Some(*p),
            });
            last_start = onsets.chain(openers).fold(last_start, Frac::max);
            for (p, ev) in &tl.events {
                let ctl = match ev {
                    Event::Time(ts) => Ctl::Time(ts.beats_fraction(), Some(ts.clone())),
                    Event::MeasureLength(len) => Ctl::Time(*len, None),
                    Event::Partial(d) => Ctl::Partial(*d),
                    Event::MeasurePosition(m) => Ctl::Position(*m),
                    Event::CadenzaOn => Ctl::CadenzaOn,
                    Event::CadenzaOff => Ctl::CadenzaOff,
                    Event::LeftBarline(_) | Event::RightBarline(_) => Ctl::Barline,
                    _ => continue,
                };
                ctls.push((*p, ctl));
            }
        }
        ctls.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.rank().cmp(&b.1.rank())));

        let mut cuts: Vec<Frac> = vec![zero()];
        let mut free_spans: Vec<(Frac, Frac)> = Vec::new();
        let mut meters: Vec<(Frac, TimeSignature)> = Vec::new();
        let mut bar_len = Frac::from_integer(1);
        let mut anchor = zero(); // a bar line falls here and every bar_len after
        let mut free_from: Option<Frac> = None;
        let mut pickup = false;
        // Meter-grid bar lines in (from, to]. A line out of `i64`'s reach
        // (an anchor and a meter with large denominators) ends them rather
        // than overflow.
        let grid_lines =
            |cuts: &mut Vec<Frac>, anchor: Frac, bar_len: Frac, from: Frac, to: Frac| {
                if bar_len <= zero() {
                    return;
                }
                let next = |b: Frac| num::CheckedAdd::checked_add(&b, &bar_len);
                let mut b = anchor;
                if b <= from {
                    let first = num::CheckedSub::checked_sub(&from, &anchor)
                        .and_then(|gap| num::CheckedDiv::checked_div(&gap, &bar_len))
                        .and_then(|bars| {
                            num::CheckedMul::checked_mul(
                                &bar_len,
                                &Frac::from_integer(bars.to_integer()),
                            )
                        })
                        .and_then(|span| num::CheckedAdd::checked_add(&anchor, &span));
                    let Some(first) = first else {
                        return;
                    };
                    b = first;
                    while b <= from {
                        let Some(n) = next(b) else {
                            return;
                        };
                        b = n;
                    }
                }
                while b <= to && cuts.len() <= MAX_BARS {
                    cuts.push(b);
                    let Some(n) = next(b) else {
                        return;
                    };
                    b = n;
                }
            };

        let mut at = zero();
        for (p, ctl) in ctls {
            if free_from.is_none() {
                grid_lines(&mut cuts, anchor, bar_len, at, p);
            }
            at = p;
            match ctl {
                Ctl::Time(len, ts) => {
                    // A bar line where the meter changes (LilyPond warns about a
                    // mid-bar `\time`; the new meter counts from here).
                    cuts.push(p);
                    bar_len = len;
                    anchor = p;
                    if let Some(ts) = ts {
                        if meters.last().is_none_or(|(q, t)| *q != p || *t != ts) {
                            // The controls come in position order, so a meter
                            // already set here can only be the last one.
                            if meters.last().is_some_and(|(q, _)| *q == p) {
                                meters.pop();
                            }
                            meters.push((p, ts));
                        }
                    }
                }
                Ctl::Partial(d) => {
                    let Some(line) = num::CheckedAdd::checked_add(&p, &d) else {
                        continue;
                    };
                    if p == zero() && d > zero() && d < bar_len {
                        pickup = true;
                    }
                    anchor = line;
                    cuts.push(line);
                }
                Ctl::Position(m) => {
                    // A bar line fell at `p - m`, and falls every bar after;
                    // one at or after `p` is drawn there.
                    let Some(line) = num::CheckedSub::checked_sub(&p, &m) else {
                        continue;
                    };
                    let left = if m <= zero() {
                        Some(-m)
                    } else {
                        num::CheckedSub::checked_sub(&bar_len, &m)
                    };
                    if p == zero() && left.is_some_and(|l| l > zero() && l < bar_len) {
                        pickup = true;
                    }
                    anchor = line;
                    if m <= zero() {
                        cuts.push(line);
                    }
                }
                Ctl::CadenzaOn => {
                    if free_from.is_none() {
                        cuts.push(p);
                        free_from = Some(p);
                    }
                }
                Ctl::CadenzaOff => {
                    if let Some(from) = free_from.take() {
                        free_spans.push((from, p));
                        cuts.push(p);
                        anchor = p;
                    }
                }
                Ctl::Barline => cuts.push(p),
            }
        }
        if let Some(from) = free_from {
            free_spans.push((from, end.max(from)));
        } else {
            // Unless notes are tied on (`to_end`), bar lines past the last
            // start are dropped below: stop cutting at the bar holding it.
            let to = if to_end {
                end
            } else {
                num::CheckedAdd::checked_add(&last_start, &bar_len).map_or(end, |t| end.min(t))
            };
            grid_lines(&mut cuts, anchor, bar_len, at, to);
        }

        cuts.retain(|&c| c <= end && (to_end || c == zero() || c <= last_start));
        cuts.sort();
        cuts.dedup();
        let mut bars: Vec<(Frac, Frac)> = cuts.windows(2).map(|w| (w[0], w[1])).collect();
        let last = *cuts.last().unwrap();
        if end > last || bars.is_empty() {
            bars.push((last, end.max(last)));
        }
        // Both in position order: one sweep.
        let mut spans = free_spans.iter().peekable();
        let senza = bars
            .iter()
            .map(|(s, _)| {
                while spans.peek().is_some_and(|(_, b)| b <= s) {
                    spans.next();
                }
                spans.peek().is_some_and(|(a, b)| s >= a && s < b)
            })
            .collect();
        Grid {
            bars,
            senza,
            meters,
            pickup,
        }
    }

    /// Index of the bar containing `pos` (the one starting at `pos` on a boundary).
    pub(crate) fn bar_at(&self, pos: Frac) -> usize {
        self.bars
            .partition_point(|(s, _)| *s <= pos)
            .saturating_sub(1)
    }

    /// Index of the bar ending at `pos` (or containing it, off a boundary).
    fn bar_ending_at(&self, pos: Frac) -> usize {
        self.bars
            .partition_point(|(_, e)| *e < pos)
            .min(self.bars.len() - 1)
    }
}

// ---------------------------------------------------------------------------
// The bar-splitter
// ---------------------------------------------------------------------------

/// Combine two barlines on the same edge of the same bar: the one with a
/// non-regular style wins the style; repeat and ending fields are united.
fn combine(into: &mut Barline, b: Barline) {
    if into.style == BarlineType::Regular {
        into.style = b.style;
    }
    into.repeat_direction = into.repeat_direction.or(b.repeat_direction);
    into.repeat_times = into.repeat_times.or(b.repeat_times);
    if into.ending_type.is_none() {
        into.ending_type = b.ending_type;
        into.ending_number = b.ending_number;
    }
}

fn put_barline(slot: &mut Option<Barline>, b: Barline) {
    match slot {
        Some(existing) => combine(existing, b),
        None => *slot = Some(b),
    }
}

fn attrs(m: &mut Measure) -> &mut MeasureAttributes {
    m.attributes.get_or_insert_with(MeasureAttributes::default)
}

/// Build a part's measures on the score's grid.
pub(crate) fn split(tl: Timeline, grid: &Grid) -> Vec<Measure> {
    split_with(tl, grid, false)
}

/// [`split`], cutting an element that runs past a bar line into tied pieces
/// (rests into rests), each spelled with [`notate`]. LilyPond input keeps its
/// own notation, so its reader uses [`split`]; music read from formats that
/// don't bar their notes (the Layer-1 tree, MIDI) uses this.
pub(crate) fn split_tied(tl: Timeline, grid: &Grid) -> Vec<Measure> {
    split_with(tl, grid, true)
}

fn split_with(tl: Timeline, grid: &Grid, tie_over: bool) -> Vec<Measure> {
    if grid.bars.is_empty() || (!tl.has_lane_content() && tl.events.is_empty()) {
        return Vec::new();
    }
    let mut measures: Vec<Measure> = grid
        .bars
        .iter()
        .enumerate()
        .map(|(i, _)| {
            let mut m = Measure::new(i as u32 + 1);
            m.senza_misura = grid.senza[i];
            m.implicit = i == 0 && grid.pickup;
            m
        })
        .collect();

    // Every part carries the score's meter changes.
    for (p, ts) in &grid.meters {
        let i = grid.bar_at(*p);
        attrs(&mut measures[i]).time = Some(ts.clone());
    }

    for (pos, ev) in tl.events {
        let i = grid.bar_at(pos);
        let within = pos - grid.bars[i].0;
        match ev {
            Event::Time(ts) => attrs(&mut measures[i]).time = Some(ts),
            Event::Key(k) => attrs(&mut measures[i]).key = Some(k),
            Event::Transpose(t) => attrs(&mut measures[i]).transpose = Some(t),
            // A clef inside the bar keeps its place, as a direction.
            Event::Clef(staff, c) if within > zero() => {
                measures[i].directions.push(Direction {
                    offset: within,
                    staff,
                    clef: Some(c),
                    ..Direction::default()
                });
            }
            Event::Clef(staff, c) => {
                attrs(&mut measures[i]).clefs.insert(staff, c);
            }
            Event::Direction(mut d) => {
                // A line/page break is a break before the bar it lands in
                // (MusicXML `<print new-system>`), like every other direction.
                d.offset = within;
                measures[i].directions.push(*d);
            }
            Event::LeftBarline(b) => put_barline(&mut measures[i].left_barline, b),
            Event::RightBarline(b) => {
                let i = grid.bar_ending_at(pos);
                put_barline(&mut measures[i].right_barline, b);
            }
            Event::Harmony(mut h) => {
                h.offset = within;
                measures[i].harmonies.push(h);
            }
            Event::FiguredBass(mut fb) => {
                fb.offset = within;
                measures[i].figured_bass.push(fb);
            }
            Event::MeasureLength(_)
            | Event::CadenzaOn
            | Event::CadenzaOff
            | Event::Partial(_)
            | Event::MeasurePosition(_) => {}
        }
    }

    for (lane, elems) in tl.lanes {
        // Onsets are sorted, so the bar only moves forward: walk the bars with
        // a pointer and fill one bar's voice at a time, gaps as spacers.
        let mut bar = 0usize;
        let mut current: Option<(usize, Vec<VoiceElement>)> = None;
        let mut cursor = zero(); // end of the lane's previous element
        let pieces = elems.into_iter().flat_map(|(on, e)| {
            // A spacer isn't seen: one past the bar line would only lengthen its bar.
            if tie_over || matches!(&e, VoiceElement::Rest(r) if r.is_spacer) {
                cut_at_bars(on, e, grid)
            } else {
                vec![(on, e)]
            }
        });
        for (on, e) in pieces {
            while bar + 1 < grid.bars.len() && grid.bars[bar + 1].0 <= on {
                bar += 1;
            }
            let mut i = bar;
            // An after-grace at a bar line trails the note before it.
            if matches!(&e, VoiceElement::Note(n) if n.after_grace)
                && on == grid.bars[i].0
                && current.as_ref().is_some_and(|(j, _)| *j + 1 == i)
            {
                i -= 1;
            }
            if current.as_ref().map(|(j, _)| *j) != Some(i) {
                if let Some((j, elements)) = current.take() {
                    measures[j].voices.push(Voice {
                        number: lane,
                        elements,
                    });
                }
                cursor = cursor.max(grid.bars[i].0);
                current = Some((i, Vec::new()));
            }
            let slot = &mut current.as_mut().unwrap().1;
            if on > cursor {
                slot.push(VoiceElement::spacer(on - cursor, lane, e.staff()));
            }
            cursor = cursor.max(on + e.metric_duration());
            slot.push(e);
        }
        if let Some((j, elements)) = current {
            measures[j].voices.push(Voice {
                number: lane,
                elements,
            });
        }
    }
    for m in &mut measures {
        m.voices.sort_by_key(|v| v.number);
    }
    measures
}

/// Cut an element that runs past its bar's end at the bar lines: notes and
/// chords into tied pieces, rests into rests. Each piece is spelled as written
/// values ([`notate`]), tied too. The first piece keeps the element's marks
/// (dynamics, articulations, lyrics, slur starts); the last gets its slur stops
/// and its onward tie.
fn cut_at_bars(on: Frac, e: VoiceElement, grid: &Grid) -> Vec<(Frac, VoiceElement)> {
    let len = e.metric_duration();
    let i = grid.bar_at(on);
    if len <= zero() || on + len <= grid.bars[i].1 || i + 1 >= grid.bars.len() {
        return vec![(on, e)];
    }
    let d = match &e {
        VoiceElement::Note(n) => &n.duration,
        VoiceElement::Rest(r) => &r.duration,
        VoiceElement::Chord(c) => &c.duration,
    };
    let ratio = (d.tuplet_actual > 0 && d.tuplet_normal > 0 && d.tuplet_actual != d.tuplet_normal)
        .then_some((d.tuplet_actual, d.tuplet_normal));
    // Spans up to each bar line, each spelled as values.
    let mut values: Vec<(Frac, Duration)> = Vec::new();
    let (mut start, stop) = (on, on + len);
    while start < stop {
        let j = grid.bar_at(start);
        let bar_end = if j + 1 < grid.bars.len() {
            grid.bars[j].1
        } else {
            stop
        };
        let take = bar_end.min(stop) - start;
        if take <= zero() {
            break;
        }
        let mut pos = start;
        for d in notate(take, ratio) {
            let l = d.actual_duration();
            values.push((pos, d));
            pos += l;
        }
        start += take;
    }
    let last = values.len() - 1;
    values
        .into_iter()
        .enumerate()
        .map(|(k, (pos, d))| (pos, piece(&e, k, last, d)))
        .collect()
}

/// Piece `k` (of `0..=last`) of a cut element, `d` long.
fn piece(e: &VoiceElement, k: usize, last: usize, d: Duration) -> VoiceElement {
    match e {
        VoiceElement::Rest(r) => {
            let mut r = if k == 0 {
                r.clone()
            } else {
                Rest::new(d.clone())
            };
            r.duration = d;
            r.is_measure_rest = false;
            if k > 0 {
                let VoiceElement::Rest(orig) = e else {
                    unreachable!()
                };
                (r.voice, r.staff, r.is_spacer) = (orig.voice, orig.staff, orig.is_spacer);
            }
            VoiceElement::Rest(r)
        }
        VoiceElement::Note(n) => VoiceElement::Note(Box::new(note_piece(n, k, last, d))),
        VoiceElement::Chord(c) => {
            let mut out = c.clone();
            out.duration = d.clone();
            out.notes = c
                .notes
                .iter()
                .map(|n| note_piece(n, k, last, d.clone()))
                .collect();
            if k > 0 {
                out.arpeggio = None;
            }
            VoiceElement::Chord(out)
        }
    }
}

fn note_piece(n: &Note, k: usize, last: usize, d: Duration) -> Note {
    let start = TieEvent {
        tie_type: StartStop::Start,
    };
    let stop = TieEvent {
        tie_type: StartStop::Stop,
    };
    let tied_on = n.ties.iter().any(|t| t.tie_type == StartStop::Start);
    // A slur that ends on the note ends on its last piece — unless another
    // starts there (`d2)(`): then both stay on the first, stop before start.
    let chained = n.slurs.iter().any(|s| s.slur_type == StartStop::Start);
    let mut m = if k == 0 {
        let mut m = n.clone();
        m.ties.retain(|t| t.tie_type == StartStop::Stop);
        if !chained {
            m.slurs.retain(|s| s.slur_type != StartStop::Stop);
        }
        if k < last
            && m.tuplet
                .as_ref()
                .is_some_and(|t| t.tuplet_type == StartStop::Stop)
        {
            m.tuplet = None;
        }
        m
    } else {
        let mut m = Note::new(n.pitch, d.clone());
        (m.voice, m.staff, m.velocity) = (n.voice, n.staff, n.velocity);
        m.tremolo_marks = n.tremolo_marks;
        m.notehead = n.notehead;
        m.is_cue = n.is_cue;
        m.print_object = n.print_object;
        m.no_auto_beam = n.no_auto_beam;
        m.in_melisma = n.in_melisma;
        m.ties.push(stop);
        if k == last {
            if !chained {
                m.slurs = n
                    .slurs
                    .iter()
                    .filter(|s| s.slur_type == StartStop::Stop)
                    .cloned()
                    .collect();
            }
            if n.tuplet
                .as_ref()
                .is_some_and(|t| t.tuplet_type == StartStop::Stop)
            {
                m.tuplet = n.tuplet.clone();
            }
        }
        m
    };
    m.duration = d;
    if k < last || tied_on {
        m.ties.push(start);
    }
    m
}

/// Assemble per-staff positioned timelines into a [`Score`]: cuts every part
/// on one score-wide bar grid (tying notes across bar lines), synchronises
/// opening/changed meter and key signatures across parts, and hoists marks.
pub(crate) fn assemble_staves(
    mut staves: Vec<(Option<String>, Timeline)>,
    metadata: ScoreMetadata,
) -> Score {
    let mut score = Score::new();
    score.metadata = metadata;
    if staves.is_empty() {
        return score;
    }
    if let Some(p) = score
        .metadata
        .partial_duration
        .as_ref()
        .map(|d| d.actual_duration())
        .filter(|p| *p > zero())
    {
        staves[0].1.add(zero(), Event::Partial(p));
    }
    let grid = Grid::build_tied(staves.iter().map(|(_, tl)| tl));
    for (i, (name, tl)) in staves.into_iter().enumerate() {
        let mut part = Part::new(&format!("P{}", i + 1));
        part.name = match name {
            Some(n) if !n.is_empty() => n,
            _ => format!("Part {}", i + 1),
        };
        part.measures = split_tied(tl, &grid);
        score.children.push(ScoreChild::Part(part));
    }
    synchronize_part_attributes(&mut score);
    crate::ir::marks::hoist(&mut score);
    score
}

fn synchronize_part_attributes(score: &mut Score) {
    let max_measures = score
        .parts()
        .iter()
        .map(|p| p.measures.len())
        .max()
        .unwrap_or(0);
    let mut unified_time: Vec<Option<TimeSignature>> = vec![None; max_measures];
    let mut unified_key: Vec<Option<KeySignature>> = vec![None; max_measures];
    for part in score.parts() {
        for (mi, m) in part.measures.iter().enumerate() {
            if let Some(ref attrs) = m.attributes {
                if attrs.time.is_some() && unified_time[mi].is_none() {
                    unified_time[mi] = attrs.time.clone();
                }
                if attrs.key.is_some() && unified_key[mi].is_none() {
                    unified_key[mi] = attrs.key;
                }
            }
        }
    }
    for part in score.parts_mut() {
        for (mi, m) in part.measures.iter_mut().enumerate() {
            if mi >= max_measures {
                break;
            }
            if let Some(ref ts) = unified_time[mi] {
                let ma = m.attributes.get_or_insert_with(MeasureAttributes::default);
                if ma.time.is_none() {
                    ma.time = Some(ts.clone());
                }
            }
            if let Some(ref ks) = unified_key[mi] {
                let ma = m.attributes.get_or_insert_with(MeasureAttributes::default);
                if ma.key.is_none() {
                    ma.key = Some(*ks);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::note::Note;
    use crate::ir::pitch::{Pitch, PitchStep};

    fn note(q: i64) -> VoiceElement {
        VoiceElement::Note(Box::new(Note::new(
            Pitch::new(PitchStep::C, 4),
            Duration::new(Frac::new(q, 4)),
        )))
    }

    fn ts(b: u8, t: u8) -> TimeSignature {
        TimeSignature {
            beats: b.to_string(),
            beat_type: t,
            symbol: None,
        }
    }

    #[test]
    fn cut_notes_keep_chained_slurs_and_tremolo() {
        use crate::ir::articulation::{Placement, SlurEvent};
        let slur = |slur_type| SlurEvent {
            slur_type,
            number: 1,
            placement: Placement::Unspecified,
        };
        let mut n = Note::new(Pitch::new(PitchStep::D, 4), Duration::new(Frac::new(1, 2)));
        n.slurs = vec![slur(StartStop::Stop), slur(StartStop::Start)];
        n.tremolo_marks = 3;
        let q = || Duration::new(Frac::new(1, 4));
        let (a, b) = (note_piece(&n, 0, 1, q()), note_piece(&n, 1, 1, q()));
        let kinds = |m: &Note| m.slurs.iter().map(|s| s.slur_type).collect::<Vec<_>>();
        assert_eq!(kinds(&a), [StartStop::Stop, StartStop::Start]);
        assert!(b.slurs.is_empty());
        assert_eq!(b.tremolo_marks, 3);
    }

    #[test]
    fn runs_past_lane_255_share_the_last_lane() {
        let mut tl = Timeline::default();
        for _ in 0..300 {
            tl.place_run(1, zero(), vec![note(4)]);
        }
        assert_eq!(tl.lanes.len(), 255);
    }

    #[test]
    fn overlapping_run_moves_to_the_next_free_lane() {
        let mut tl = Timeline::default();
        assert_eq!(tl.place_run(1, zero(), vec![note(2), note(2)]), 1);
        assert_eq!(tl.place_run(1, zero(), vec![note(4)]), 2);
        // After both, lane 1 is free again.
        assert_eq!(tl.place_run(1, Frac::from_integer(1), vec![note(4)]), 1);
    }

    #[test]
    fn grid_follows_meter_partial_and_barlines() {
        let mut tl = Timeline::default();
        tl.add(zero(), Event::Time(ts(3, 4)));
        tl.add(zero(), Event::Partial(Frac::new(1, 4)));
        tl.place_run(1, zero(), (0..13).map(|_| note(1)).collect()); // 13 quarters
        tl.add(Frac::new(5, 4), Event::RightBarline(Barline::default())); // mid-bar
        let g = Grid::build([&tl]);
        let starts: Vec<Frac> = g.bars.iter().map(|b| b.0).collect();
        let q = |n| Frac::new(n, 4);
        // pickup 1/4, bar 1/4..4/4, split at 5/4, then the 3/4 grid from 1/4.
        assert_eq!(starts, vec![q(0), q(1), q(4), q(5), q(7), q(10)]);
        assert!(g.pickup);
    }

    #[test]
    fn a_partial_on_a_bar_line_keeps_the_line() {
        // `\time 3/4 c'2. \partial 4 d'4 e'2.`, or the position set there.
        let q = |n| Frac::new(n, 4);
        for ev in [
            Event::Partial(q(1)),
            Event::MeasurePosition(q(-1)),
            Event::MeasurePosition(q(2)),
        ] {
            let mut tl = Timeline::default();
            tl.add(zero(), Event::Time(ts(3, 4)));
            tl.place_run(1, zero(), vec![note(3), note(1), note(3)]);
            tl.add(q(3), ev);
            let g = Grid::build([&tl]);
            let bars = vec![(q(0), q(3)), (q(3), q(4)), (q(4), q(7))];
            assert_eq!(g.bars, bars, "{:?}", tl.events);
        }
    }

    #[test]
    fn a_spacer_is_cut_at_the_bar_lines() {
        // `\time 3/4 s1 c'2`: LilyPond's bars don't care how a skip is written.
        let mut tl = Timeline::default();
        tl.add(zero(), Event::Time(ts(3, 4)));
        let run = vec![VoiceElement::spacer(Frac::new(1, 1), 1, 1), note(2)];
        tl.place_run(1, zero(), run);
        let g = Grid::build([&tl]);
        let bars = split(tl, &g);
        let len = |m: &Measure| {
            m.voices[0]
                .elements
                .iter()
                .map(|e| e.metric_duration())
                .sum()
        };
        let lens: Vec<Frac> = bars.iter().map(len).collect();
        assert_eq!(lens, vec![Frac::new(3, 4); 2]);
    }

    #[test]
    fn over_long_last_note_makes_no_empty_bar() {
        let mut tl = Timeline::default();
        tl.add(zero(), Event::Time(ts(3, 8)));
        tl.place_run(1, zero(), vec![note(1), note(2)]); // 1/4 + 1/2 in 3/8
        tl.add(Frac::new(3, 4), Event::RightBarline(Barline::default()));
        let g = Grid::build([&tl]);
        assert_eq!(g.bars, vec![(zero(), Frac::new(3, 4))]);
    }

    #[test]
    fn cadenza_is_one_free_bar() {
        let mut tl = Timeline::default();
        tl.place_run(1, zero(), (0..12).map(|_| note(1)).collect());
        tl.add(Frac::from_integer(1), Event::CadenzaOn);
        tl.add(Frac::from_integer(2), Event::CadenzaOff);
        let g = Grid::build([&tl]);
        assert_eq!(g.bars.len(), 3);
        assert_eq!(g.senza, vec![false, true, false]);
    }

    #[test]
    fn split_fills_gaps_and_places_events() {
        let mut tl = Timeline::default();
        tl.place_run(1, zero(), vec![note(4), note(4)]);
        tl.place_run(2, Frac::new(1, 2), vec![note(2)]); // enters mid-bar
        let g = Grid::build([&tl]);
        let ms = split(tl, &g);
        assert_eq!(ms.len(), 2);
        let v2 = &ms[0].voices[1];
        assert!(matches!(&v2.elements[0], VoiceElement::Rest(r) if r.is_spacer));
        assert_eq!(v2.elements.len(), 2);
    }
}
