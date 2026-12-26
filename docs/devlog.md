# Development log

Dated engineering notes, newest first. The release history is in
[changelog.md](changelog.md).

## 2026-12-26 — 0.7.0: collapsing Layer 1 into one Score IR and full audit

A whole-repo audit verified that Layer 1 (`MusicDocument` / `Music` /
`Annotation` / `lift` / `lower` / `ir_to_ly/music_emit.rs`) no longer had an
architectural reason to exist: every reader already parsed into `Score` first
and only `lift`ed on demand, while `lower` and `music_emit` duplicated bar
splitting and LilyPond emission. Deleting Layer 1 removed ~3,800 lines of
duplicate IR/emitter code and eliminated every `Score` ↔ `MusicDocument`
conversion across Rust, Python bindings, CLI, datasets, and metrics.

Alongside the collapse, the audit fixed confirmed bugs, edge-case panics,
quadratic paths, and missing features across every subsystem (LilyPond
`\relative`/tremolos/`\afterGrace`/`\transpose`/flatten caps, MusicXML
in-place text restoration/part-groups/directions/repeats, MIDI EOF note
draining, ABC/Humdrum edge cases, `retrograde` pickup metadata, `PathLike` +
pickling + `pitch="written"|"sounding"` + rich navigation fields in Python,
`lytk._formats` deduplication, and `lytk.metrics` numerical guards).

Scoreboards after 0.7.0:
- `LY→LY` note fidelity: **36/36** pitch (base 35), **34/36** onset+dur
  (base 29); notation: lyrics **2/2** (base 1), dynamics **3/5** (base 2),
  clefs **18/18** (base 16).
- `XML→LY` dynamics: **12/15** (base 8); `LY→XML` dynamics: **4/5** (base 2),
  clefs **18/18** (base 17); `XML→KRN` clefs **112/137** (base 110);
  `XML→ABC` clefs **109/137** (base 108).

## 2026-12-07 — 0.6.6: reviewing #25 to #29

Steve Motola's five pull requests (the entries below, down to 2026-11-27's
*A rest's marks*) are merged: #29 was built on the other four. The review
read 7,892 sources (Mutopia's and LilyPond's regression tests) with 0.6.5
and with the merge, and where the notes differ compared both with the MIDI
LilyPond 2.24.4 writes, by onset and pitch. The merge is better by far; what
was worse, and what reading the code turned up, is fixed on top:

- **`\transpose` of anything but a block.** `consume_transpose` skipped
  nodes up to the next `{ … }` or word, so a `<< … >>`, a context or a note
  after the pitches was lost: 41 scores on Mutopia, hymns mostly, some
  empty. It takes the music as `\relative` does (`walk_body`, else
  `walk_one`).
- **A context named after a comment**, left for its own change on
  2026-12-02 since it emptied *Uxbridge* and *ToGodBeTheGlory*. Those were
  `\transpose … <<`: with that fixed the name is read in
  `walk_context_body`, and false movements go (*Rialto Ripples* had four,
  Chopin's op. 27 no. 2 three).
- **Ties across staves.** A voice's bar was on one staff and the bar it was
  tied into on another, so the MIDI and LilyPond writers, and `lift` (hence
  `transpose`), broke the tie and the note sounded twice. `voice::settled`
  is the one rule now, in all three: a bar's staff, its voice's home when it
  crosses, the bar before's when it is tied into. It replaces `voice_homes`,
  and copies the score only when a voice crosses. The oracle's velocity
  baseline rises from 9,937 to 9,991 (`pedal-0` 716 → 776, `repeats-0` 1,668
  → 1,662).
- **Skips and rests.** `r2.*3` is three rests, as `s` and `R` are (one rest
  that long overfilled its bar, and in MIDI the other parts waited); a skip's
  multiplier carries forward; a skip past its bar line is cut there
  (`split_with`), as nothing is drawn. The last was the most common of all:
  `s1` in a 3/4 voice, or a skip under a mid-bar `\bar`.
- **A bar line on a `\partial`** or a `measurePosition` was left out
  (`grid_lines` stopped short of it), and two bars were joined.
- **An octave check the grammar takes for an assignment** (`% bar 2`, then
  `a='8`) lost its note.
- **`\parallelMusic`**: each voice's walk reads the block's text again, and
  went on from the duration the last one ended with. **`name = \other`**
  copies music, and now counts against the reading's bounds.

On the 601 scores whose notes change since 0.6.5 and that LilyPond compiles,
the mean F1 goes from 0.507 to 0.709; every note is right in 254, from 50;
442 are better. Of the 56 that are worse, 13 are by more than 0.01, none of
which either version reads right (most are below 0.15, where matches are
chance).

Left:

- A note or rest past its bar line stays whole (`c'\breve` in 4/4), so its
  bar is too long, and in MIDI the other parts wait for it.
- `\relative c' \repeat …` and `\relative c' \tuplet …` read absolute
  pitches (4 scores).
- Unquoted names (`\new Staff = upper`): most of the `change-staff` warnings.
- `\parallelMusic vA.vB`, and `measurePosition = #-1/4`.
- `pyo3` 0.22 and `zip` 2.4 have security advisories, in what lytk does not
  use; clearing them takes new major versions.

## 2026-12-02 — The LilyPond writer keeps a cross-staff voice home

With `\change Staff` read, `Voice::staff` (the staff most of a voice's bar
is on) also chose where the LilyPond writer wrote a voice's bar
(`voice_matches_staff`). That writer writes no `\change Staff`, so a bar
spent mostly on the other staff was written there, in another Voice, and
LilyPond played that staff's dynamics on it: the LilyPond oracle lost two
velocities in `repeats.ly` (bar 97). The old rule, the first element's
staff, loses eight in `pedal.ly` instead, whose first bar starts on the
lower staff.

- **The change.** `voice_homes` finds, once per part, the staff each voice
  number is on most of the piece. A voice is written on the staff all its
  elements are on, as before, and only when they cross staves in a bar on
  its home, so a file that numbers its voices per staff (voice 1 on each)
  is read as it was.
- **Test:** `a_voice_crossing_staves_stays_on_its_own` in
  `ir_to_ly/tests.rs`. The oracle's velocity baseline rises from 9,935 to
  9,937 (`repeats-0` 1,666 → 1,668, `pedal-0` unchanged at 716).
- **Next:** writing `\change Staff` for the notes that cross, so each
  note is on its own staff in the LilyPond output too.

## 2026-12-02 — `\change Staff`

Nothing in the reader handled `\change Staff = "name"` (only `builtins.rs`
listed it), so a cross-staff note stayed on its voice's own staff. In
LilyPond the Voice context moves to the named Staff and stays until the next
`\change`.

- **Reading it.** `\change` is an `escaped_word`, an `assignment_lhs`
  (`Staff`), `=` and a `string` or `symbol`. `WalkState::change_staff`
  numbers the name and records, per voice tag (`voice_staff`), the staff the
  voice is on. `push_voice_element` stamps it on each note and rest, in a
  reader-only field (`staff_change`, `#[serde(skip)]`, 0 in every score
  returned), as `lyric_voice` is.
- **Voices.** A `\\` branch or a `\new Voice` starts on the staff of the
  voice that opens it (LilyPond creates it there, `open_voice`); a change
  inside a branch ends with it. In `\parallelMusic` the staff is one of a
  voice's own settings (`parallel::Settings`), so another voice's segments
  don't move it.
- **Variables.** A variable's music before any `\change` in it is marked
  `CAPTURE_STAFF`, as its voice is `CAPTURE_VOICE`, and takes the staff of
  the voice using it; only the spliced copy is rewritten. A `\change` left
  in force at its end (`cu = { \change Staff = "upper" }`) carries on in
  that voice (`VarDef::Music::staff_after`).
- **Staff numbers.** A part keeps its context's name (`PartBuild::id`).
  `merge_piano_staff_parts` maps each name to its staff's number
  (`place_staff_changes`); a name the group lacks is reported once
  (`change-staff`) and its music stays home, and so is a `\change` in a
  staff outside a PianoStaff or GrandStaff. Two cases needed the name kept:
  a staff of spacers that a `\change` names is a staff, no longer folded as
  a Dynamics lane (LilyPond's `beam-cross-staff*.ly`), unless a staff with
  music has its name; and an unnamed `\context Staff` variable used inside
  a named staff is that staff (`upper = \context Staff { … }` in
  `\context Staff = "upper" << \global \upper >>`, Beethoven's op. 57).
- **A voice's staff.** Four places took a voice's staff from its first
  element: the MusicXML writer (where a staff's directions go), the
  LilyPond writer (`voice_matches_staff`), the MIDI writer and the stem
  pass. A voice that began a bar cross-staff was filed under the other
  staff for the whole bar (`pedal.ly`). `Voice::staff` is now the one rule:
  the staff most of its sounding time is on. The stem pass reads each
  note's clef from its own staff.
- **Tests:** `change_staff` in `ly_to_ir/tests.rs` (17, including the
  MusicXML `<staff>` and `<voice>` of a moved note), and `Voice::staff`'s
  in `ir/voice.rs`.
- **Corpus** (Mutopia and LilyPond's regression tests, 7,866 sources, `dev`
  against this change): every exit status and output file is the same, and
  no note's bar or pitch changes in any output. 223 sources change: 257
  outputs move notes between staves, and 27 gain staves, each a staff of
  spacers a `\change` names. In the regression tests that is the second
  staff, and 9 parts take the upper staff's name with it; Rachmaninoff's
  op. 3 no. 2 now has the four staves it declares. BWV 857's first score
  (MIDI only, `\articulate`, all four voices over a staff of spacers)
  already came out with odd extra staves, and now has the spacer staff too.
- **Still reported** (289 `change-staff` warnings in 159 sources):
  - About 210 name a staff declared without quotes (`\context Staff=upper`).
    `extract_named_context` reads only a string after `=`; unquoted names
    are common (Voice names that `\lyricsto` follows among them), so
    reading them is a change of its own.
  - After an `\override` or `\set` with a Scheme value and then a comment
    line, the syntax tree ends the next context before its name (`\new
    Staff`, then `=` and `"upper"` beside it), so the name is lost;
    *Clair de lune* hits this, and its cross-staff notes stay home until it
    is fixed. Reading the name there (in `walk_context_body`) moves its
    notes in exactly its cross-staff bars, and joins pieces that were split
    into false movements (`WinchesterNew`), but empties others (`Uxbridge`,
    `ToGodBeTheGlory`), so it is left for its own change.
- **Not changed:** `\autoChange`; a `\change` to a staff of another group.
  The LilyPond writer still writes a cross-staff voice on its own staff,
  without `\change`.

## 2026-12-01 — Every element on a side of `\\` starts with the side

The previous entry left one case: braced blocks, contexts and variables on
one side of `\\` followed one another, though LilyPond's `voicify-list`
makes each side simultaneous music. Gervasio's mandolin parts on Mutopia
(gimo-141, gimo-149) write `<<{e'4 fis e} {cis d cis} \\ {a a a}>>`, and
everything after it came three beats late.

- **The change.** `walk_voice_branch` starts every element where the side
  starts, in the side's lane and Voice, as `walk_parallel_music_staves`'
  `begin_branch` does for a branch of `<< >>`, and the side ends where its
  longest element does. Pitches under `\relative`, and durations, still go
  on in the order written. A command (`\clef bass`) and a variable each
  start there too; `\set`, `\override` and `\revert` take no time.
- **Tests** (`simultaneous_voice_sides` in `ly_to_ir/tests.rs`), each
  against LilyPond 2.26's MIDI: two blocks, two variables, the same under
  `\relative`, a `\new Voice` after a block (the shape of the regression
  test `lyric-combine-nullvoice.ly`), and a block after a note and a
  command.
- **Against LilyPond's MIDI** (onset and pitch): Gervasio's gimo-141 and
  gimo-149 first mandolin parts go from 183 and 395 notes misplaced to
  none. LilyPond 2.26 compiles gimo-149 once its 2.16 `^|` (staccatissimo)
  is written `^!`. Both play their `\repeat volta`s twice in LilyPond's MIDI
  as in lytk's note array, so no `\unfoldRepeats` is needed to compare.
- **Corpus** (Mutopia and LilyPond's regression tests, 7,866 sources,
  `dev` against this change): every exit status, warning and output file
  is the same; 20 sources change. Besides Gervasio and
  `lyric-combine-nullvoice.ly`, they are one pattern the scan for blocks
  side by side missed: a block of spacers, or a variable of marks, beside
  the music on one side, whose length the music used to wait out.
  Dvořák's 9th (`<< {s2*4 s2*4\ff} { … } \\ { … } >>`, the music eight
  bars late), Mozart's K. 488 horn and clarinet parts (`<< { s1 s16\solo }
  { d1~ d4 } \\ … >>`), Tchaikovsky's op. 35 (`<< { bes2. } \\ { f2. } {
  s4\> s s\! } >>`, a hairpin after the note) and Bach's BWV 36b
  (`<< \trebKeybA \globalMarksBreaks \\ \trebKeybB >>`, the marks after the
  music).
- **`part-combine-3voices.ly`.** lytk still doesn't give `\partCombineUp`
  and `\partCombineDown` their two arguments, but the arguments are now on
  one side together, so both start at the side's start, which is how
  LilyPond plays them: each staff now sounds all three voices from the
  start.
- **Not changed.** `\addlyrics` on a side of `\\` is still walked as music
  (*Good King Wenceslas*); its words now start with the side instead of
  after it, and the notes LilyPond plays are all still read. A scaled value
  longer than the rest of its bar is the other known limit.

## 2026-12-01 — A note or chord alone in `<< >>`

Both `<< >>` walkers (`walk_parallel_music_staves`, and
`walk_voice_branch` for a block with `\\`) read blocks, contexts and
commands, and passed over anything else: a `symbol` or `chord` child was
dropped with its duration. Mutopia's *Clair de lune* loses a bass note in
bar 14 (`<<bf2. {s8 <f' bf>4~<f bf>2.}>>`), and Grieg's *Hjemkomst* a
chord in bars 43–44 (`<< {a2 gis} \\ <d e>1 >>`), after which `\relative`
went on from the wrong note and the next bars came out an octave low.

- **What LilyPond does** (2.26, `\displayMusic` and
  `scm/music-functions.scm`'s `voicify-list`): the block keeps its
  elements in order, `\\` among them, and `voicify-list` makes each side
  simultaneous music in a voice of its own. So in `<< c'4 d' \\ e'2 >>`
  the `c'` and `d'` sound together. Pitches under `\relative`, and
  durations, go on in the order written, across sides.
- **Reading them.** In a block without `\\`, a note or chord is a branch
  of its own (`music::walk_one` from the block's start), as a braced one
  is. On a side of `\\`, it starts where the side starts, and the side
  ends where its longest element does.
- **A command on a side of `\\`.** The voice walker read every other
  escaped word as a variable, so `\clef bass` was an unknown command and
  the clef was lost, and `\repeat unfold 2 { c'8 }` played once. It now goes through `music::handle_escaped_word`, as the
  other walker does, after looking the name up as a variable: Bach's
  BWV 1087 canons define `voiceOne` and `voiceTwo`, and the source's own
  variable wins, as in LilyPond. The walk passes the whole side, so a
  command's word (`\omit DynamicText`) keeps the node before it and isn't
  taken for a note.
- **Durations across `\\`.** The voice walker reset each side to the
  duration before the block. LilyPond goes on in the order written:
  `{ c'4 << { d'8 e' } \\ { g' } >> f' g' }` makes `g'`, `f'` and the last
  `g'` eighths. Nothing showed it while a bare chord was dropped; Bach's
  BWV 928, bar 6 (`<< {c'16 … bes} \\ {<g c,>} >>`), now depends on it.
- **Corpus** (Mutopia and LilyPond's regression tests, 7,866 sources,
  `dev` against this change): every exit status is the same; 281 sources
  change (996 outputs); 5,985 notes are gained and none lost; one
  regression test (`instrument-name-system-start-delimiter.ly`, two scores
  of `<< R1 R >>`) now writes its second score. New `unrecognized-token`
  warnings come from notes now read: a part file converted without the
  file that sets its language (Corelli, op. 6), a template with
  placeholders (Haydn, op. 76), English names lytk doesn't know
  (`bflat`, Tchaikovsky), and `\viola.I`.
- **Against LilyPond's MIDI** (onset and pitch, unisons and ties allowed
  for), each changed source with one score that LilyPond 2.26 compiles:
  without repeats, 116 sources, 73 closer, 40 the same and 3 further,
  with 54 matching exactly (5 before); with repeats, unfolded on both
  sides, 50 sources, 32 closer, 11 the same and 7 further, 19 exact
  (3 before). Bach's BWV 928 goes from 511 notes missing to none,
  *Hjemkomst* from 25 to none. Each of the 10 further already disagreed
  with LilyPond before the notes that changed; where checked (Haydn's
  Hob. XVI:27 trio, Handel's Aylesford menuet, *La traviata*), the
  construct now reads as `\displayLilyMusic` prints it.
- **Not changed.** Braced blocks on one side of `\\` still follow one
  another (`<< {a'4} {c''4} \\ e'2 >>`); LilyPond plays them together.

## 2026-12-01 — A rest's duration multiplier

`handle_symbol`'s `r` arm read a rest's duration but not the `*N/M` after
it, which the `R` and `s` arms, notes, chords and `q` all read. The
multiplier's tokens were then skipped, so `r8*9/6` lasted an eighth and
everything after it in the voice came early. Mutopia's *Clair de lune*
writes it five times in bars 19–23.

- **The fix.** The rest scales its duration and, as a note does, makes it
  the duration a durationless note or rest after it takes: LilyPond 2.26
  reads `{ r8*3/2 r }` as two rests of `(ly:make-duration 3 0 3/2)`. An
  integer multiplier scales too (`r4*3` is one rest of three quarters);
  only `R` and `s` repeat for one.
- **Corpus** (Mutopia and LilyPond's regression tests, 7,866 sources, `dev`
  against this change): every exit status and every list of outputs is
  the same, and 52 sources change, each holding or including a scaled
  rest. *Clair de lune* against LilyPond's MIDI, by onset and pitch: 1,104
  notes missing before, 2 after (a grace note, which MIDI plays before
  the beat, and the bass note of bar 14, the next fix).
- **Not changed.** A scaled value longer than the bar left (`r\breve*2` in
  4/2, as `c'\breve*2`) stays one element in its first bar and leaves the
  next bar empty, as notes already did.

## 2026-11-30 — `\parallelMusic`

Mutopia's *Clair de lune* (Debussy, L. 75, Mutopia-2010/12/21-1778)
writes its four voices bar by bar in seven `\parallelMusic` blocks, and
gathers each voice block by block (`rhUp = {\rhUp \relative c'' \rhUpRed}`).
The reader knew no `\parallelMusic`: each block was a movement of its own,
its bars one after the other in one voice, and every `\rhUpRed` was an
unknown command.

- **What LilyPond does.** Its `parallelMusic` (`ly/music-functions-init.ly`)
  splits music already parsed at its bar checks, deals segment *k* to voice
  *k* mod *n*, and defines each name as its segments (`ly:parser-define!`,
  so a later block defines them again; it doesn't append). Parsed already:
  durations, and the pitches of a `\relative` inside the block, carry on in
  the order written, across voices. Checked with LilyPond 2.26's
  `\displayLilyMusic` for every case the tests hold.
- **Reading a voice.** `parallel::deal` walks the block once per voice and
  keeps that voice's segments: at a bar check (`parallel::bar_check`) it puts
  the voice's parts, position and settings (stems, slurs, beaming, the voice
  number) aside and walks the other voices' segments into nothing, then
  takes them back. Duration and relative state run on in the order written.
  Each voice starts from the settings before the block, and the block leaves
  them as they were.
- **Relative where used.** A voice is a `VarDef::Music` whose re-read source
  is the block and the voice (`dealt`), so `\relative c' \rhUpRed` walks the
  block again for that voice; there, a `\relative` around the block goes on
  from the voice's own last pitch (it applies to the voice once dealt), one
  inside it from the last pitch written.
- **Not split.** A bar check inside a `<< >>` in the block, or in a variable
  read again, splits nothing (`parallel::undealt`); LilyPond splits those
  too. No source in the corpus needs it.
- **Warnings.** `parallel-music`, as LilyPond's two: a block without bar
  checks defines nothing, and a bar whose voices differ in length is named.
- **Bounds.** Each voice is a walk of the whole block, so a block names at
  most 64 voices (`MAX_VOICES`; more is `unsupported-value`, and nothing is
  defined), a block inside another is not read (`parallel-music`), and every
  voice's walk and every bar check it passes count against `MAX_ELEMENTS`:
  64 voices of 10,000 empty bars stop the reading instead of walking 640,000
  bar checks.
- **Assignments of a variable.** *Clair de lune* also writes
  `rhUp = \relative c' \rhUpRed`, which the reader dropped (only a `{ }`
  block was a value) and then read `\relative c' \rhUpRed` as a movement.
  `name = \other` now copies the other variable's music, and
  `name = \relative c' \other` reads it under `\relative`.

**Checked against a corpus.** Mutopia (5,655 `.ly` files) and LilyPond's
`input/regression` (2,211), converted with `dev` (`de2c15e`) and with this
change on it: every file exits as before, and 307 of 7,866 sources write
different MusicXML.

- 17 use `\parallelMusic`: their `unknown-command` warnings are gone, and
  two of LilyPond's tests now warn `parallel-music` (`make-relative.ly`,
  whose bars use a music function the file defines, which lytk doesn't
  evaluate).
- 290 assign a variable. 277 of them write fewer files (15,702 against
  16,866): the movements those assignments made are gone, and their music
  is where the variable is used. Spot-checked: Bach's B minor Mass bassoon
  part was a movement in 4/4 and an empty score, and is one score in 3/4
  with the same 781 notes; `fagottoII = \fagottoI` gives the *Magic
  Flute* aria's `\partcombine` both bassoons. 64 sources now write no notes:
  files that only define music for a score elsewhere (Dvořák's Seventh's
  wind parts end with `quoteScoreSgMaClarinettoI = \SgMaClarinettoI`),
  which LilyPond prints nothing for either.

**Against LilyPond's MIDI.** The notes read, by onset and pitch, against the
MIDI LilyPond 2.26 writes (older sources through `convert-ly`):
*Clair de lune*, Grieg's *Hjemkomst*, Chopin's Prelude op. 45 and Alkan's
op. 31 no. 2 agree, but for unisons and tied notes, which MIDI sounds once,
and grace notes, which it plays before the beat; Bach's Bourrée BWV 996
agrees with its repeats written out. Alkan's op. 31 no. 1 has no reference:
LilyPond 2.26 fails on its own Scheme functions. Two other bugs showed up
there, both in `dev`, and not changed here:

- A rest drops its duration multiplier: `r8*9/6` is an eighth (notes,
  `R` and `s` read theirs). *Clair de lune*'s left hand is short by a
  sixteenth in bars 19 to 23, and from bar 19 on its notes don't line up
  with LilyPond's. 36 corpus sources have one.
- A branch of `<< >>` that is a bare note or chord, not a `{ }` block, is
  dropped: `<<bf2. {s8 <f' bf>4~<f bf>2.}>>` loses its `bf2.` (*Clair de
  lune*, bar 14), and `<< {a2 gis} \\ <d e>1 >>` its chord (*Hjemkomst*,
  bars 43 and 44, where under `\relative` the next bars come out an octave
  low).

## 2026-11-28 — `\set Timing.measurePosition`

Mutopia's Für Elise (Beethoven, WoO 59, Mutopia-2015/08/18-931) converted
with its hands out of line from bar 12 to the end: 43 bars whose staves
end at different beats. Its first second ending is
`a'8 \bar "" r16 b' \set Timing.measurePosition = #(ly:make-moment -1/8) c''16 d''`:
it starts where the first ending stopped, two eighths into a bar, runs
across a hidden bar line, and sets the position so the next section
starts on one. The reader dropped every `\set` it didn't name, this one
too, so the grid kept its anchor; the repeat's bar line cut a bar where
the source has none, and from there the grid cut the right hand's
`e''8.` and not the left hand's sixteenths.

- **The event.** `\set Timing.measurePosition` and
  `\set Score.measurePosition` (any context, as LilyPond's `Timing` is
  the score's) read `#(ly:make-moment …)` with a sign, in both forms
  (`-1/8`, `-1 8`), as `Event::MeasurePosition(m)`. A zero denominator is
  `invalid-ratio`, as for `measureLength`; a term above
  `MAX_MULTIPLIER`, as a duration multiplier's, or another value is
  `unsupported-value`, since the bars after it may be misplaced.
  `parse_ly_make_moment`, which `measureLength` reads, is now
  `parse_ly_make_moment_signed` with a negative refused.
- **The grid.** `Grid::build_with` reads it as a bar line at `p - m`,
  re-anchoring the meter there: a negative `m` is `\partial -m` (a bar
  line at `p - m`, drawn), a positive one says the bar started `m` ago,
  and the next line falls at `p - m + bar_len`. At the start, a bar it
  leaves short is a pickup, as `\partial`'s is.
- **No overflow.** The grid's sums are checked: a bar line out of
  `i64`'s reach is left out, and a `\partial` or position whose bar line
  is out of reach is dropped. Odd denominators just inside the reader's
  limits (`\time 16777213/4`, `\tuplet 16777201/4 { c'4*1/16777199 }`,
  then `\partial 4*1/16777213`) panicked in `p + d` and in the meter's
  lines; `\partial` did so before this change, and the position would
  have too.
- **Only bar lines move.** Nothing else reads the event, so no note,
  rest or mark changes position; the splitter only cuts the same
  timelines elsewhere.

**Checked against a corpus.** Mutopia (5,655 `.ly` files) and LilyPond's
`input/regression` (2,211), converted with `dev` (`7426a4e`) and with
this change on it:
every file converts, warns and fails as before, and 73 of 16,866 outputs
changed, every one from a source (or an `.ily` it includes) that sets
the position; the other sources that set it convert as before. In 71 of the 73 every voice's notes and
lengths, ties merged, are unchanged; in the other two (Dvořák's
Seventh's scherzo, full score) a bar empty in one voice now has its
whole-bar rest. Of the 73, 20 had a measure whose staves end at
different beats before and 5 after, none new. Round-tripped LilyPond → LilyPond and compiled with LilyPond
2.26, the 44 sources compile 44 times (43 before: Bach's
`Ich_ruf_zu_dir2` crashed LilyPond).

**Not changed.** `\bar ""` is an explicit bar line, so Für Elise's second
ending is two short bars (an eighth, then a quarter) where LilyPond
draws one across the hidden line; the staves agree on them.

## 2026-11-27 — A spacer's marks at its start

`s2\p` in a second voice wrote its `p` on beat 3. The MusicXML writer
emits a spacer as a `<forward>`, or as a hidden rest when its staff has
nothing else to hang a direction on (`anchor_spacers_as_rests`), and in
both branches pushed the spacer first and `rest_direction_elements`
after it, at its end. A rest's own branch already emits them first.
Both spacer branches do now.

**Checked against a corpus.** Mutopia (5,655 `.ly` files) and LilyPond's
`input/regression` (2,211) were converted with 0.6.5 and with this
change. 16,866 of 16,866 outputs are identical with their
`<direction>`s taken out, and every file converts, warns and fails as
before. 4,464 directions moved, in 580 outputs (2,794 hairpins, 1,670
dynamics), every one from a spacer's end to that spacer's start (or
across spacers back to back, where identical marks swap places), and
none was added or lost.

## 2026-11-27 — A rest's marks

Mutopia's Maple Leaf Rag (Joplin, Mutopia-2011/11/13-23) converted to
MusicXML with 2 of its 7 dynamics: the two `mf`s, which are on chords.
The other five are on rests (`r8 \f`, `r16-\f`, `r16^\p`, and
`r16_\markup { \dynamic f \italic "stacc." }`), and nothing warned.

- **Where they went.** `apply_rest_attachments` read only `\fermata`.
  `Rest` already had `dynamics` and `wedges` as reader scratch, which
  `hoist` moves into the bar's directions and `attach_dynamic` fills for
  a dynamic standing alone after a rest, but a rest's own post-events
  never reached them. It reads them now as `apply_note_attachments`
  does: `^`/`_` placing the next mark, dynamics (`\f`, `dynamic:` from
  markup), hairpins, and `text:` markup. A pitched rest copies its
  note's text as it already copied its dynamics and hairpins.
- **Spacers keep their own path.** A spacer reads its dynamics,
  hairpins and fermata after it is pushed (`attach_dynamic`), but the
  `s1*7/16` branch also called `apply_rest_attachments` on each spacer
  it pushed. Once that read dynamics, `s1*7/16\fff` made two `fff`s and
  `s4*1/2*3\<` four crescendos, so that call is gone.
- **Text.** A rest had nowhere to keep text, so it gains
  `text_directions`. `hoist` moves it out, `fold_spacer_lanes` makes it
  directions, and `sink` puts it back on its rest (it used to answer "A
  rest carries no text"), so the MusicXML writer emits it beside the
  rest with its staff. Left as a bar-level direction, it was interleaved
  into the staff's first voice only: under a whole-bar rest in voice 1,
  `r8^\markup { Tempo primo }` in voice 2 fell to the end of the bar.
- **The fixture.** `rest-dynamic.ly`, despite its name, puts its `\f` on
  a note. `marks-on-rests.ly` puts every kind of mark on a rest, and
  `test_marks_on_rests_are_directions` checks each one's bar, place and
  placement.

**Checked against a corpus.** Mutopia (5,655 `.ly` files) and LilyPond's
`input/regression` (2,211) were converted to MusicXML with 0.6.5 and
with this change, and each pair compared with its `<direction>`s taken
out: 16,866 of 16,866 outputs are otherwise identical. Every file
converts, warns and fails as before; no direction 0.6.5 wrote is lost
or moved; 4,317 are added in 1,202 outputs (1,999 hairpins, 1,065
dynamics, 1,253 texts), each starting where a rest does, and none
repeating one already in its voice at its beat. The spacer double read
and the misplaced text above were both found this way, in a first run
against 0.6.4, where a seeded sample of 20 changed files also traced
every added mark to a mark on a rest in the source. Round-tripped
LilyPond is byte-identical before and after, since `ir_to_ly` writes no
mark on a rest.

Left as it was: the writer places every dynamic and hairpin below the
staff (`build_note_direction_elements`), whatever the source says; a
markup's `\dynamic f` reads as the text "f stacc.", not as a dynamic;
a markup without braces (`\markup\italic "…"`) and one of glyphs only
read as nothing, on a note as on a rest; `ir_to_ly` drops a rest's
marks; and a spacer's marks are written after its `<forward>`, so
`s2\p` sounds on beat 3, as before (fixed in the entry above).

## 2026-11-27 — 0.6.5: what LilyPond's own MIDI of Mutopia's scores showed

lilycorpus now releases every score also as MusicXML, ABC and MIDI written
by lytk, and measures each file against the MIDI LilyPond writes for the
score (its `render` stage: note F1 on pitch, onset and duration, for a
one-movement score that asks LilyPond for MIDI). On 300 of Mutopia's scores
(LilyPond 2.24.4, the 2.26 `\version` lowered), lytk 0.6.4's MIDI agreed
with LilyPond's on every note in 46% of the 112 scores measured, mean F1
0.712; 0.487 with a `\repeat`, 0.382 with a `\transpose` or
`\transposition`. The causes, each a test in
`ly_to_ir::tests::mutopia_reading`:

- **The music of a repeat that is a variable was lost.**
  `consume_repeat_body` took a block, or `\relative`, and skipped any other
  word: `\repeat volta 2 \violin` lost the violin, and a score whose staves
  are all `\repeat volta 2 \part` was read with no note at all.
  `walk_repeat_body` now reads the first music after the count as the walker
  reads music anywhere: a block, a note, a chord, or a word through
  `handle_escaped_word` (a variable, `\relative`, `\transpose`, …).
- **`\repeat unfold` repeated a block only**: one note (`\repeat unfold 4
  c8`), a chord or `\relative` music was read once or not at all. The loop
  now walks `walk_repeat_body` N times, each pass from the same reference
  pitch as before.
- **`\repeat` as the music of a `\score`** fell into `walk_score_block`'s
  variable branch (`repeat` is no variable), and its block was then walked
  once as plain music.
- **`\transpose c' c \bass` left the variable's pitches alone.** A variable
  is read at its definition, outside any `\transpose`, and spliced where it
  is used; only under `\relative` was it read again, and so transposed.
  `resolve_variable` now transposes a copy of the spliced timeline (and the
  parts a `\new Staff` variable holds) by the active `\transpose`s, the
  semitones `resolve_pitch` adds (`transpose_semitones`).
- **A staff's commands among its simultaneous music were lost.** `\new Staff
  << \time 2/4 \transposition c \music >>` is how Mutopia writes a part, and
  `walk_parallel_music_staves` took every word that was not `\relative`,
  `\transpose`, `\set` or `\override` for a variable: not found, the
  command went, with its meter, key or transposition. Such a word now goes
  through `handle_escaped_word` as a branch of its own, from the block's
  start: its events are the staff's.

The same sample with this branch: mean F1 0.778, every note in 51% of the
scores; 0.605 with a `\repeat`, 0.666 with a transposition, 0.931 on
pitches alone (0.879 before). 1,236 Rust tests pass (the one that fails,
`tokens_cover_every_character_of_the_fixtures`, reads this machine's
git-ignored PDF and MIDI fixtures), clippy is clean, and 328 Python tests
pass.

Most of what is left with a `\repeat` is a convention, not a misreading:
LilyPond's MIDI plays a volta, segno or percent repeat once unless the music
is unfolded (`\unfoldRepeats`), and lytk's plays every repeat out, its
default (`to_midi(…, unfold_repeats=True)`). Compared like for like, lytk's
MIDI in written order (`unfold_repeats=False`) for such scores, the same 112
scores agree with LilyPond at a mean F1 of 0.885, every note in 63%; 0.891
with a repeat, 0.981 on pitches alone.

Next: grace notes (0.821 with one, 0.913 without): LilyPond's MIDI delays a
piece that starts with one by its length, and its grace notes last about a
64th where lytk's last a tick. Then transpositions (0.752), and a few scores
whose onsets drift after a pickup or a repeat. Key signatures are not
transposed by `\transpose`; the notes are.

## 2026-11-25 — 0.6.5: what PDMX's scores that compile were hiding

lilycorpus converted PDMX again, on a Slurm cluster (lytk 0.6.4, LilyPond
2.26): all 222,820 files read, 195,432 distinct texts, 195,391 compile.
The 41 LilyPond rejects are what 0.6.3 left (28 segfaults, 4 aborts, a
Guile error) and 8 it could not finish in 180 s or 4 GB. This time the
scores that *compile* were counted too, and two things showed that a
failure count cannot.

- **A bar of `<forward>` alone is lost.** MuseScore writes an empty or
  invisible bar as `<forward><duration>…</duration></forward>` and
  nothing else. `convert_measure` makes a `<forward>` a voice's hidden
  rest only when it names a voice or follows that voice's note; this one
  does neither, so it only moved the cursor, `placed` stayed empty and
  the bar had no voice, hence no length. `emit_measures` goes voice by
  voice and wrote nothing between two bar checks (`| % 1` `| % 2`): the
  part's later music came a bar early, against the other parts. 2,526 of
  the scores that compile have such a bar (63,032 bars, 1.3% of scores),
  1,705 with music after it, and 25 of the 28 that segfault LilyPond:
  the smallest, a two-part "Tenderly", has a drum part of one bar and 23
  forwards, and its `\alternative` blocks came out empty. Three fixes,
  one rule (a bar lasts what its longest part says):
  - `convert_measure` keeps how far the cursor got (`reach`); a bar left
    without a voice is one spacer that long.
  - `fill_short_bars`, once the parts are read, fills a part shorter
    than the score's bar with a spacer on its longest voice: an empty
    `<measure>`, a voice that stops early. A bar no part gives a length
    keeps none.
  - `emit_measures` gives a staff with no voice in a bar a skip of the
    bar's length, through `emit_voice_elements` so that the bar's marks
    are written, and a staff whose voices stop early a skip for the
    rest. `lift` already held a silent staff's place this way for the
    music tree; the measure writer did not, and a piano's hand lost a
    bar wherever its `<forward>` named no voice. `Voice::length` is the
    one sum of a voice's durations (`Measure::content_length` uses it).
- **Bars that are not as long as their meter.** `\partial` was written
  for the opening bar when MusicXML marks it `implicit`, and never else.
  PDMX is full of tunes imported from ABC: a pickup not marked, and
  every bar that a repeat sign splits written as two short measures (5/8
  and 1/8 in 6/8). Each got its bar check and nothing else, and LilyPond
  reported `bar check failed` in 276 of a 591-score sample (47%); after
  an unmarked pickup every bar line it drew was out of place.
  `emit_measures` now writes `\partial` and the bar's length before any
  bar that is not as long as its meter, after the bar's `\time` (set
  later, `\time` would change the length `\partial` counts from). The
  opening pickup keeps its own path (`partial_duration`). The meter is
  the score's (`bar_meters`): LilyPond's Timing belongs to the score, so
  a `\time` in one part counts for the parts that have none (one sample
  file writes it in the first part only, and the others got a `\partial`
  on each of 1,400 bars until this was score-wide), and it is 4/4 until
  the first `\time`. LilyPond 2.24.4 takes `\partial` in mid-piece for a
  short bar, a long one (`\partial 4*5` in 4/4 is one bar by its bar
  number) and a full-bar rest; a split bar counts as two bars, as in the
  MusicXML.

Measured on 256 PDMX files (one folder of the archive) compiled with
LilyPond 2.24.4, 0.6.4 against this: a failed bar check in 128 scores,
then 6 (1,123 warnings, then 140); 109 scores without any warning, then
218; 66 bars written as nothing in 4 scores, then none; `mid-measure time
signature without \partial` in 6 scores, then 1; no score warns more than
before, and lytk's reader takes all 256 outputs without an error.

What is left, from the 6 and from lilycorpus's counts:

- Written durations that do not add up to the bar's length in the IR,
  so that no `\partial` can be right: single-note tremolos written as
  dotted values (twelve `ees'8.:16` in a 4/4 bar), `\tuplet 7/8`, a note
  whose type and `<duration>` disagree.
- A full-bar rest in an opening `\partial` bar (`\partial 4 R4`): `R`
  must start where a bar starts, and LilyPond's check fails at `-1/4`.
  It should be written `r` there.
- A bar's marks that fall at its end go on its last note, so a pedal
  pressed and lifted over one note or skip is `s1\sustainOn\sustainOff`
  (`cannot find start of piano pedal`).
- Garbage bars are written as they are: a dotted longa rest, a spacer
  of thousands of whole notes (271 scores that compile, and 5 of the 8
  LilyPond could not finish). A diagnostic for a bar many times its
  meter would let a corpus drop them.
- The crashes were not rechecked: the three crashing files at hand
  compile with LilyPond 2.24.4 with or without the fix (their 190 lost
  bars and 30 failed bar checks are gone). lilycorpus's next run on 2.26
  will tell how many of the 28 segfaults the lost bars explain.

Released as 0.6.5.

## 2026-10-25 — 0.6.4: what converting OpenScore found

lilycorpus's OpenScore sources are MusicXML exported by MuseScore from the
OpenScore Lieder (1,462 songs) and String Quartets (196 quartets), read
with `from_musicxml_bytes` and written with `to_lilypond`, like PDMX's.
lytk read every file, and LilyPond 2.26 stopped on two things it wrote.

- **`_\breathe`.** `attachments_to_ly` gave a breath mark its placement
  like any articulation, but `\breathe` is no post-event: `_\breathe` is
  `post-event expected` (6 songs). It is written `\breathe` now. LilyPond
  takes post-events after it (`c4\< \breathe\!` compiles), so only the
  direction had to go.
- **MuseScore's dual time signatures.** MuseScore writes a time signature
  shown with an alternative as `<beats>(3)9</beats><beat-type>(8)8</beat-type>`
  (9/8, with 3/8 in parentheses beside it) and a parenthesized one as
  `(6)` over `(8)`. The reader kept the text, so `(8)` was no number and
  the meter fell back to a quarter: Berg's String Quartet Op. 3 became
  `\time (6)/4`, which LilyPond rejects. `meter_text` takes the digits
  outside the parentheses, or those inside when there are none.

The other OpenScore scores LilyPond rejected crash it (a segfault, an
abort) or time out at lilycorpus's default 30 s: whole quartets take up to
81 s to compile. Released as 0.6.4.

## 2026-10-25 — 0.6.3: what converting PDMX found

lilycorpus's second new source, PDMX (222,856 MuseScore scores whose two
licence statements agree), is MusicXML that lytk converts to LilyPond
(`from_musicxml_bytes`, `to_lilypond`) before convert-ly and LilyPond 2.26
compile it. A 2,000-score sample, then the whole set, turned up four bugs,
three of them in the LilyPond writer.

- **A text starting with a no-break space.** The `musicxml` crate (1.1.2,
  its latest release) collects an element's text skipping only a leading
  ASCII space, then cuts it to `text.trim().len()`. `trim` strips a
  leading no-break space too, so the cut falls short: `"\u{A0}po"` became
  `"\u{A0}"`, and a cut inside a multibyte character panicked (13 scores,
  `the reader panicked`, all lyrics after a no-break space). 52 of PDMX's
  222,821 scores have such a text. `decode_xml_text`, which already
  prepares the text for the crate, drops non-ASCII whitespace at a text's
  edges, character references included, as the crate means to trim it.
- **`\ottava` among the post-events.** `emit_measures` put an octave shift
  in the note's post-events (`marks.after`), joined without spaces, so
  `\ottava #1\pp` gave Guile the token `1\pp` (`Expecting integer, found
  #<unspecified>`); where it compiled, the shift began and ended a note
  late. It is a command before its note now, like a clef change
  (`marks.before`). The Music writer does the same with an `OctaveShift`
  annotation, which no reader makes yet.
- **Fingerings.** `technical_to_ly` wrote `-` and the text, so only a
  number survived: `+3` read as `-+` (stopped) and a 3, `-7` as a tenuto,
  `R` as a rest, `d` as a note, `1/2` as a fraction, `#1` as Scheme, `3 5`
  as a fingering and a duration, an empty one as a lone `-`.
  `fingering_to_ly` keeps `-3` for a number and writes any other text
  `-\finger "…"`; a string number that is no number is not written.
- **Lyric syllables** are quoted where they would be misread: a leading
  `.` (a syntax error in LilyPond 2.26), a backquote (no token of the
  tree-sitter grammar), a parenthesis (right after the verse's
  `\set ignoreMelismata = ##t`, `syntax.rs`'s check for a Scheme
  expression that lost its `(` took `(Tag)` for one).

Measured through lilycorpus with LilyPond 2.26.0: with 0.6.2, the sample
lost 10 scores to the `\ottava` and lyric bugs, and none with the fixes.
On all of PDMX, the fingering and parenthesis fixes recover 125 of the 158
scores LilyPond or the gate rejected besides compile timeouts, and the
no-break space fix reads the 13 unreadable ones. The other 33 crash
LilyPond itself: 28 segfaults, 4 aborts (`Moment is not increasing`) and
an internal Guile error (`ly:item-get-column`). lytk's output there is
unusual (two `\mark`s at one moment, a time signature in mid-bar), so
writing it more ordinarily might spare some of them.

The lyric cases come from the grammar having no lyric mode. Native lyrics
that trip the gate stay rejected: lilycorpus does not want a fork of the
grammar for them, and the writer's quoting covers converted scores.
Released as 0.6.3.

## 2026-10-24 — 0.6.2: `\relative`, octave checks and includes as LilyPond reads them

lilycorpus's first new source, Mutopia (2,354 records of native LilyPond at
Mutopia's commit `2144afd`), turned up four reading bugs. Each case was
checked against LilyPond 2.22's `\displayLilyMusic`, and the tests use the
values it prints.

- **`\relative` leaked.** Every caller of `consume_relative` set
  `in_relative` before calling it, and nothing reset it: after a
  `\relative` block, the rest of the block around it, the next voice and
  the variables defined later were read relative. An assignment set its
  `\relative` state before `capture_variable` took its snapshot, so the
  snapshot put that state back afterwards. On Mutopia an absolute variable
  after a relative one climbed two octaves a note, and 8 records stopped at
  octave 128 (`too-large`). Now `consume_relative` reads the start pitch
  (`relative_start`, shared with assignments), saves the relative state,
  reads whatever music follows with `walk_body`, or `walk_one` for a single
  note or chord, and puts the state back. `\relative c' << … >>`,
  `\relative c' \new Staff …` and `\relative c' \var` depended on the leak
  and are read the same way now (the first was read absolute at the top
  level); `\relative c' e'` lost its note, taken for a second start pitch.
  An assignment reads its value from its own `\relative` or absolute
  (`enter_assignment`). A nested `\relative` leaves the outer one's pitch
  alone: LilyPond's relative callback for music already made relative
  returns the pitch it is given, and `\relative c' { c4 \relative c''' { g4 }
  d4 }` is `c' g'' d'`.
- **`\relative` without a start pitch** started from middle C. LilyPond's
  default is `f`, which makes the first note absolute: `\relative { c''4 }`
  is C5, it was read as C6.
- **Octave checks** were not read. `d='` (`consume_octave_check`, after any
  `!` or `?`) puts a relative note in the octave it states, in a chord too;
  `\octaveCheck c''` is no note but the pitch the music goes on from. Both
  do nothing in absolute mode, as in LilyPond. 730 of Mutopia's 2,354
  records have one.
- **`flatten`'s include resolution** tried, directory by directory, the
  name as written, then with its extension replaced by `.ly`, then `.ily`.
  LilyPond reads the name as written, next to the including file, then along
  its search path, and never changes it. Now the name as written is looked
  for in every directory first; a name without an extension still finds the
  `.ly`, then the `.ily` (`\include "part"`). No Mutopia piece is affected.

Measured through lilycorpus (`validate.parse_check` and `to_note_array`),
0.6.1 against these fixes:

| | Mutopia, 2,354 records | lilycorpus-core, 4,349 records |
|---|---|---|
| read without error | 2,322 → 2,329 | 4,250 → 4,250 |
| read before, not now | 0 | 0 |
| pitches changed | 119 records | 1,046 records (778 one octave down: `\relative` without a pitch) |
| a pitch above C8 / at MIDI 127 | 63 → 25 / 40 → 13 | 18 → 5 / 7 → 1 |
| note counts changed | 12: one note fewer per `\octaveCheck` | 4: `\octaveCheck` (2), `\relative c' c1` (2) |

Next: the 25 Mutopia records still failing (lilycorpus's wishlist item 13:
`#'symbol` inside Scheme, lyric words beginning with ``` `` ``` or made of `!`,
`->` before a chord's closing `>`, `#$var`), and the 25 still reading a pitch
above C8, where `\change Staff` (13 of 32 before these fixes) and
`\transpose` inside `\relative` (Mozart's K. 594 Fantasia) stand out.
Released as 0.6.2.

## 2026-10-24 — 0.6.1: `flatten` prints nothing

`flatten`'s normalization warned on stderr (`eprintln!` in
`dedup_keep_last`) whenever it merged repeated `\version` lines, which a
flattened file with one `\version` per included file always has: lilycorpus's
harvest printed one line per inlined regression test. A library should not
write to stderr, and it was the only place lytk's did (the other `println!`
is a Cargo build directive). The merge itself is unchanged (the last
`\version` stays); `test_flatten_prints_nothing` captures stderr. Released as
0.6.1.

## 2026-10-04 — Epic N (0.6.0): typed IR

Every step was checked by
snapshotting every writer's output on the 198 fixtures (1,619 files)
before and after it, and by `tests/ir_json.rs`.

- **N0, safety net.** `tests/ir_json.rs`: every fixture's score, its lifted
  music and (LilyPond) its music tree read back equal from JSON; bytes per
  note are a baseline that may only fall. It found page sizes coming back a
  rounding step off: serde_json now parses floats exactly
  (`float_roundtrip`).
- **N1, one meter parser.** `TimeSignature::parse_terms` is the only parser
  of `beats`; `terms`, `numerator`, `denominator` and `is_compound` are
  built on it. The LilyPond figured-bass writer divided by an unguarded
  `beat_type`.
- **N4, one position.** `Direction.offset` is the `Frac` (it was
  `offset_frac`; the integer `offset`, in the MusicXML file's divisions,
  went stale after a lift → lower), and so are harmonies' and figures'.
  `OFFSET_DIVISIONS` is gone; the MusicXML writer's divisions hold every
  position. Stacked chord symbols (suite 71g) now change at exact thirds.
- **N2, N3, typed names.** `named_enum!` and `open_named_enum!`
  (`src/ir/names.rs`): one table gives `as_str`, `from_name` or
  `From<&str>`, and serde as the name, so the JSON kept its values; 23
  enums. What the typed matches turned up:
  - MusicXML names an octave sign by where the notes are printed: an 8va
    is `type="down"`. It was read as an 8vb, both ways.
  - A wedge's `continue` was a crescendo in MusicXML and a stop in MIDI
    and ABC; a pedal's `discontinue` was written as a `start` (25 marks in
    `3840_multi_part_piano_score.mxl`).
  - The MusicXML writer dropped 12 of the 28 noteheads, a group symbol
    `none` and beat units past a 16th.
  - The Score and Music LilyPond writers each had their own technicals,
    figures, wedges and pedals tables; there is one of each now.
- **N6, compact, versioned JSON.** Every field with a default is left out
  (`serde_defaults.rs`): 810 bytes a note fall to 174, a plain note is 60.
  `ir::json` writes `"schema": 1` and refuses JSON without it. Fractions
  are read in lowest terms.
- **N5, one home.** `ir::marks::hoist` and `sink`. Readers hang marks on
  elements as they read them and hoist them out at their exits:
  LilyPond's `assemble_score`, `lower`, MIDI, and MusicXML right after
  conversion, before `restore_score_text` round-trips the score through
  JSON (which leaves the scratch fields out: hoisting after it lost two
  fixtures' note dynamics). The writers, `lift` and `retrograde` sink the
  voiced marks back. `sink(hoist(x)) == x`, except that a mark on a grace
  note goes back to the main note at its onset. Every output stayed byte
  for byte.

- **N7.** Version 0.6.0 (`Cargo.toml`, `Cargo.lock`), changelog
  `[0.6.0]`; the stubs document the JSON and its schema, and
  `docs/python-api.md` is regenerated. Released 2026-10-24 (tag
  `v0.6.0`).

Not done: the MusicXML reader still drops `unstress`, `soft-accent`,
`scoop`, `plop`, `doit` and `falloff`. Next: the Python API (0.7.0).

## 2026-10-04 — 0.5.0: CI

CI failed on the 0.5.0 commit in three jobs; all three are fixed.

- **Clippy 1.99** (released 2026-10-01) flags function items passed by
  reference (`.map(&cm_to_tenths)`), a duplicated `#[allow]` and a dead
  `indent -= 1` in `music_emit.rs`. Local Clippy was 1.90: check with
  `cargo +1.99.0 clippy` (or whatever stable CI has).
- **LilyPond 2.24** (CI's, from apt) sings a lyric tie `a~b` as `a‿b` in
  its MIDI, where 2.22 sings `a~b`. The oracle reads both sides through
  `elided` (`‿` as `~`): 31/31 cases and 710/710 syllables with either.
- **The fuzz job ran the runner out of memory.** `Beaming::of` (M4) listed
  every beat of the bar, so a meter of 2³¹ beats (`\time 2147483647/8`, or
  a `\compoundMeter` as long) made 2³¹ beat ends, and every writer
  engraves: `downstream_survives_lilypond_shaped_input` passed 8 GB within
  seconds. Equal beats are now kept as one beat, and `end_after` repeats a
  pattern over its span (the bar's, or the beat's). Test:
  `a_meter_of_equal_beats_keeps_one`. Three runs of 1,024 cases: 0.5 GB
  at most.

Then the release: PR to `master`, tag `v0.5.0`.

## 2026-10-02 — Epic M: M10 (CLI)

- **Movements.** `convert` ly→ly went through `from_lilypond_music` (first
  movement) and every transform through `read_score` (first). One path now:
  `_transform` reads every movement (`_read_music_movements` for ly→ly,
  `_read_movements` otherwise, stdin included), applies the transform (the
  identity for `convert`) and `_write_movements` writes `OUTPUT`,
  `NAME_02.EXT`, …; `abs2rel`/`rel2abs` use it too.
- **Findings.** `_report` prints a LilyPond source's diagnostics on stderr
  as `lytk check` does (`FILE:LINE:COL: SEVERITY: MESSAGE [CODE]`); the
  movement readers print the file's once. Folder conversions don't (one
  error line per failing file stays the rule there).
- **`-I`/`--include-path`** (as `flatten` had it) on every reading command,
  through to the folder workers' tasks (no module state, so it works under
  any process start method).
- **Folders** are refused before anything is written when two inputs map to
  one output.
- **`diff`** compares sorted (onset, duration, sounding pitch) rows of the
  note arrays; **`positions`** treats a chord of grace notes as a grace
  (`Chord` has no `is_grace`; `_is_grace` looks at its notes).

Tests: `tests/test_cli.py` `TestEveryMovement`, `TestReading`,
`TestInspection` (8). Next: M11, the release.

## 2026-10-02 — Epic M: M9 (transforms)

- **Retrograde.** Content travelled backwards but attributes stayed on the
  bar shells, so a reversed score opened with the first key over the old
  last bar. `in_force` records per bar the key, meter, transposition and
  each staff's clef at its start and end (mid-bar clef directions
  included); `reattribute` gives reversed bar `i` what bar `n-1-i` had,
  written only where it changes from the bar before. A bar opens in the
  clef its music ended in; a clef change at `x` becomes one at `len - x`
  back to the clef before it (a staff without a clef is treble). Syllabic
  Begin/End swap on reversed notes, in the Score and the Music tree.
  Directions and harmonies keep their offsets within the bar (a hairpin's
  direction under reversal is not obvious; left as it was).
- **Transpose.** The chromatic key table's semitone 1 was C♯ (7 sharps);
  now D♭ (5 flats). F♯/G♭ (6 each) stays F♯, B stays B. The diatonic mode
  keeps the interval's spelling, as asked.

The review repros are all plain tests now; their xfail helper is gone.
Next: M10.

## 2026-10-02 — Epic M: M3 (lyrics)

LilyPond itself was the reference throughout: each rule below was checked by
compiling a case with LilyPond 2.22 and reading the lyric events of its MIDI
(`tests/lilypond_oracle.rs`, now 31 cases, all aligned; 11 before).

- **Reader lexer** (`ly_to_ir/lyrics.rs`, rewritten). A word is the run of
  tokens written together (tree-sitter splits `don't` into three, and
  `go. on` is a property expression, flattened first). `--`, `__`, `_`
  alone, `~` and `_` in a word, trailing durations as in LilyPond's lexer.
  Commands are tokens: `\skip`, `\repeat unfold`, `\set stanza`,
  `\set`/`\unset ignoreMelismata`. A lone `-` is a word (LilyPond sings it).
- **Targets.** `voice_part_map` (name → part) gave a voice's lyrics to every
  voice of its staff. Notes now carry a transient `Note::lyric_voice` tag
  (never serialized, cleared before the score is returned) stamped by the
  walk: a staff's own voice, each `\new Voice` (named voices keep theirs
  when re-entered), each `\\` branch (new voices, as LilyPond makes them),
  a variable's own music (`CAPTURE_VOICE`, retagged to the voice that uses
  it). A Voice's tag persists after its body in sequential music (LilyPond
  keeps the Voice) and is restored per `<< >>` branch. `\addlyrics` follows
  the tag of the last note written. The tags made `part_alias`,
  `current_uid` and `resolve_uid` unused; they are gone.
- **Attach** after `resolve_ties`, per job in source order (verses numbered
  per voice): `assign` applies LilyPond's melisma rules (slur open before
  the note, tie continued from the note before, manual beam under
  `\autoBeamOff`, `\melisma`), unless `ignoreMelismata`. Three placements:
  the tagged voice's notes in time order (`sing`); a NullVoice's own notes
  (kept aside, not music) mapped to the score's notes starting with them,
  same pitch preferred (`sing_shadow`); a line without `\lyricsto` by its
  durations (`sing_timed`).
- **LilyPond writer.** One token per note the lyrics' voice sings, `_`
  where a verse has none, under `\set ignoreMelismata = ##t`. The lyrics'
  voice is the one with most syllables; `bar_voices` puts it first in each
  bar and the music writes multi-voice bars as `<< { \voiceOne … } \new
  Voice { \voiceTwo … } >> \oneVoice` for parts with lyrics (a `\\`
  passage is invisible to `\lyricsto`, and a re-entered named voice is
  followed in its first bar only, both checked with LilyPond). Other singing
  voices get a NullVoice (their rhythm, absolute pitches, spacers where
  absent). The Music-path writer got the same (`sung`, `has_lyrics`, the
  continuing-voice form in `emit_simultaneous`). New oracle measure:
  LilyPond sings 710 of 710 syllables of lytk's LilyPond where the IR has
  them (two fixes on the way: digits quoted in lyric words; undefined
  dynamics via `make-dynamic-script`, which also raised the note oracle to
  11,669 / 11,650 / 9,935).
- **MusicXML**: elided texts joined with `‿`, syllabic from the first's
  start and the last's end, written back as `<text>`/`<elision>` pairs;
  `number_verses` gives each (number, name, repetition on its note) line
  its own verse (suite 61g: "there is no correct way"); extend type stop;
  chord-note lyrics moved to the first note.
- **ABC**: every verse a `w:` line under every music line (readable as
  ABC 2.1 says, line above, and as abc2midi does, one stream); the reader
  now aligns a `w:` line from the start of the music line above (unless a
  `\` joined it), carries an open word between lines, and unescapes `\X`
  (and `\%` in fields). `‿` is kept as written, a space as `~`.
- **MIDI**: continuation marked in the staff's lyric list (`CONTINUES`)
  and read as Middle/End; one verse per track (the part's first).
- **Humdrum**: `**text`/`**silbe` read onto the kern spine on their left
  (verse per text spine); written per verse right of their kern spine
  (`row_with` builds every row kind).

Boards: lyrics XML→LY 8 → 33 of 38, XML→KRN 0 → 38, XML→MIDI 17 → 33,
XML→ABC 26 → 31, LY→LY 0 → 1. The MIDI and kern boards compare without
extenders, which those formats can't write. What is left: sources whose
syllabic marks contradict (33i, 61g: `end` or `begin` alone), the second
verse's hyphens in two real files, and LY→LY on `example.ly`, whose
syllables are all kept but whose music the Music-path writer re-bars from
bar 7 (one of the six LY→LY onset failures: a writer problem, not a lyric
one). Python: `Note.lyric_syllables`;
the review repros are all plain tests now (M9's two remain). Next: M9.

## 2026-10-02 — Epic M: M8 (writers)

- **Keys.** `KeySignature::tonic()` (step and alteration from the circle of
  fifths and the mode's offset) replaces two tables: `key_to_ly` had a
  major-tonic table for every mode but minor, `key_to_abc` its own walk.
- **LilyPond marks.** The bar's directions are now `Marks { before, after }`
  by position: commands (`\tempo`, `\mark`, D.C., breaks, mid-bar
  `\clef`) go before the note at their place, post-events after it.
  Score-wide commands are written in a part's first staff only (the piano
  tempo was in both). `rehearsal_to_ly` writes `\mark \default` only
  when LilyPond's next default mark (`RehearsalMark::lilypond_default`,
  moved from the reader) prints the mark's text.
- **Music-path directions** were lines after the previous note, so
  LilyPond gave them to that note; `emit_direction` writes commands as
  lines and the rest as `<>` post-events. The reader turned `<>` into an
  empty one-beat chord; it now makes its dynamics, hairpins and texts
  directions at the current position, taking no time.
- **Mid-bar clefs.** The timeline split put every clef event in its bar's
  attributes. A clef inside the bar is now a `Direction { clef }` at its
  offset: split, MusicXML reader (`<attributes>` after the cursor moved),
  lift (`Music::Clef` woven at the place), MusicXML writer
  (`direction_element` writes it as an `<attributes>`; a lone clef on staff
  2 now says `number="2"`), LilyPond writer, kern writer (an
  interpretation row before the data at that onset) and the stem engine
  (each element's middle line from the clef in force where it starts).
  The notation signature scores clefs at their place.
- **D.C.** The MusicXML reader kept `<words>D.C. al Fine</words>` as text
  and `<sound dacapo>` as `da_capo = "D.C."`; the words are now the jump's
  text, once.
- **ABC**: `wedge_sign` tracks the open hairpin; the opening clef goes on
  `K:`/`V:` (`opening_clef`), later ones inline. An octave clef is written
  without `-8`: ABC's player transposes under one, and the notes are
  written as they sound (writing `treble-8` made the oracle misread 1,450
  notes). Fingerings and bowings both ways.
- **Kern**: absent voices rest (`ryy`) to the bar's longest voice;
  `*part`/`*staff` rows; articulations and fermatas both ways.
- **MIDI**: `assign_channels` honours a source channel only for the first
  program to claim it; title (sequence name), composer (a `composer:` text,
  as MIDI has no event for it) and copyright written and read.
- **MusicXML placement**: articulations, ornaments and slurs.

Boards: notation clefs XML→XML 133 → 136, XML→ABC 0 → 108, LY→XML 16 → 17;
dynamics XML→LY 7 → 8, LY→LY 1 → 2. Fidelity XML→KRN 146/144/143 →
149/147/149, bars 141 → 145. LilyPond oracle: 148 compile; LilyPond's
playback agrees with lytk's velocities on 9,913 of 11,705 notes (was
7,642): dynamics now sit where they are. Ten Python repros
(`TestWriters`). Next: M3.

## 2026-10-02 — Epic M: M4 (stems and beams)

- **Lifecycle.** The LilyPond and MIDI readers ran
  `post_process_beams_and_stems`, so the IR couldn't tell a source's
  stems and beams from inferred ones, and the LilyPond writer froze the
  inferred ones into its output. The readers now keep only the source's.
  `beams::engrave` fills what's left when a writer needs it: MusicXML (in
  `build`), ABC (the new `FromIrAdapter` impl, used by `to_abc`) and kern
  (`convert`) engrave a copy. The LilyPond writer compares each note's
  source stem with `beams::default_stems(part)` (stems cleared, then
  engraved) and writes `\stemUp`/`\stemDown` only where they differ,
  returning with `\stemNeutral` (or the `\\` voice's own direction).
  The main voice's stem state lives in `EmitState` now: it was reset every
  bar, so a `\stemDown` lasted past a bar whose notes had no stem.
- **Engine** (`ir/beams.rs`, rewritten; LilyPond's rules, read from
  `scm/time-signature-settings.scm`, `lily/auto-beam-engraver.cc`,
  `lily/beam.cc`, `scm/music-functions.scm`, not copied):
  - Beam ends come from `beamExceptions` (the nearest one at or above the
    beam's shortest note) or the beat structure (`Beaming::of`: the table
    plus the defaults, 3-groups for numerators divisible by 3, additive
    terms).
  - Runs are broken by rests, gaps, quarters, notes with source beams and
    notes whose beaming the source decided; interspersed grace notes are
    passed over, and grace groups beamed apart.
  - A run is cut where the beam's ending point falls, recomputed as a
    shorter note arrives (LilyPond's recheck: `c8 d e f16 g` is `[c d]
    [e f g]`).
  - Secondary beams run unbroken (no subdivision by default) and lone
    notes get hooks.
  - Stems: diatonic staff positions; chord direction from the outermost
    heads; beam group from the farthest head, then the majority; voices on
    a staff alternate up/down; graces up.
- **Decided beaming.** `Note::no_auto_beam` meant `\autoBeamOff`; it now
  means "the source decided" and is set by:
  - the MusicXML reader (every note, when the file beams anything —
    MuseScore's `hasBeamingInfo`);
  - the ABC reader (spacing);
  - the kern reader (when the file has `L`/`J`);
  - LilyPond `\noBeam` and `\set autoBeaming`.

  The Music tree carries it as `Annotation::NoAutoBeam`, with the source's
  beams as `BeamStart`/`BeamStop` (the lift dropped them). The Music-path
  LilyPond writer writes `\autoBeamOff`/`\autoBeamOn` from it.
- **ABC.** The reader beams notes written together (`beam_by_spacing`);
  the writer glues tokens inside a beam (`GLUE` marker, dropped with the
  space at the join). **Kern.** `L J K k` written per level; read with a
  per-spine depth (the outer `L` begins, the `J` that closes the last level
  ends). **Retrograde** swaps begin/end and hooks.

New board: stems and beams of MusicXML fixtures stripped, engraved by the
writer and read back, against the source's engraver: stems 980‰, beams
941‰ over 11,874 notes (engravers differ: MuseScore pairs 3/4 eighths,
LilyPond joins all six). ABC-standard writer board 151 → 154 notes, misread
notes 159 → 57 (beamed tokens read as the standard reads them). All 148
fixtures compile in LilyPond. Release-build writing of the 18-part Rossini:
MusicXML 46 ms (0.4.0: 55), LilyPond 15, ABC 25, kern 19. Deferred: typed
stem/beam enums (P5+), kern `/` `\\` stems, user `beamExceptions`/
`beatStructure` settings. Next: M8.

## 2026-10-02 — Epic M: M7 (chord symbols)

- **One chord model.** `kind_from_suffix` mapped anything it didn't know
  to major. `ir/harmony.rs` now reads a chord as its steps
  (`ChordSteps`, step → alteration): `ly_chord_steps` follows LilyPond's
  chord-mode rules (the first number is the extent of stacked thirds with
  a minor seventh; `.N±` adds or alters; `^N` removes; `maj` raises the
  seventh, `m7+` is minor-major) and `lead_sheet_chord_steps` reads
  lead-sheet suffixes. `kind_and_degrees` picks the MusicXML kind needing
  the fewest degree changes, preferring additions to removals.
  `ly_chord_modifiers` and `lead_sheet_suffix` write them back; additions
  to a triad need its extent (`c:3.5.9`, as `c:9` is a ninth chord and
  `c:.9` is a syntax error, checked with LilyPond 2.22).
- **LilyPond chord-mode writer.** `emit_harmony_variable` wrote
  `{root}{kind}{bass}{dur}` (the duration after the modifiers) and spread
  a bar's chords evenly over the meter's length. `chord_line` places each
  chord at its offset, lasting until the next or the bar's end
  (`Measure::content_length`, else the meter), with a spacer before the
  first; `harmony_to_ly` writes `root dur :modifiers /bass` in the output
  language, a rest for N.C. Durations use `length_to_ly` (renamed from
  `partial_to_ly`): `2.`, else `4*5`. The reader learned what the writer
  can now write: rests (N.C.), scale factors, and a `/` before a note name
  only is a bass (`c1*3/4` is a length).
- **The Music path dropped chords.** `music_emit` ignored
  `Music::Harmony`, so `lytk convert a.ly -o b.ly` lost every chord
  symbol. `chord_symbols` collects them with their printed position
  (repeats once, as `written_length`), and the document is written as
  `<< \new ChordNames \chordmode { … } music >>` using the same
  `chord_line`. A chord-mode block used as notes (`\context Voice
  \chords`) read its bass as a second note; the walk skips the rest of a
  chord name after `:` or `/` while `quiet` (only ever raised for that).
- **Stacked harmonies.** MusicXML suite 71g: "multiple subsequent harmony
  elements, indicating a harmony change during a note". Harmonies at the
  cursor with no `<offset>` before a note are spread evenly over it; the
  writer gives them `<offset>`s, so they round-trip. MuseScore 4.6 writes
  stacked chords at a bar's start too (2340), where neither reading finds
  the intended beat. The Music tree can't put a chord mid-note, so `weave`
  puts it on the note it sounds over rather than on the next one (which
  could be in the next bar).
- **Smaller fixes on the way.** The MusicXML kind tables were two
  hand-written lists that disagreed (functional kinds became `other`):
  both use the crate's own (de)serializer. ABC chord roots keep double
  accidentals. The ABC writer's `has_audible` now looks inside voices
  sounding together (an M8 item: a staff whose bars all had two voices was
  dropped).

Boards: the notation signature compares chords by their steps (`m7 add 9`
equals `m9`). XML→XML chords 7 → 8, XML→LY 0 → 7, LY→LY 0 → 1, XML→ABC
dynamics 8 → 9; XML→ABC chords 5 → 4 — three files matched only because
every chord sat on beat 1 on both sides, and ABC can't write a change
during a note (a tied split would add notes to every Music-tree writer's
output; not done). Fidelity XML→ABC 149/149/148 → 152/152/151, bars 147 →
148. LilyPond compiles all 148 fixtures. Tests: `ly_to_ir::tests::m7`,
`m7_notes`, `test_emit_harmony_at_its_beat`,
`chord_symbols_stacked_before_a_note_change_during_it`, three Python
repros (two flipped from xfail). Next: M4.

## 2026-10-02 — Epic M: M6 (Music tree and representations)

- **Velocity per part.** The note-array walk shared one running velocity
  across simultaneous branches, so a part without dynamics took the last
  dynamic of the part before it. The walk now carries a `Perf` (velocity,
  transposition) copied into each branch of a `Simultaneous`; the first
  branch, the voice that goes on, carries its state on after the block.
- **Direction dynamics.** The walk's catch-all ignored `Music::Direction`:
  MusicXML dynamics (directions, not note marks) left every velocity at 64.
  The lift already weaves directions into the first voice at their
  offsets, so applying them was enough.
- **One velocity table.** Note arrays used the common ladder (p 49, mf 80,
  64 by default) and MIDI export LilyPond's (p 69, mf 86, 90): the same
  score gave different velocities in a note array and in its MIDI. Note
  arrays now use LilyPond's (`lilypond_velocity`, the export's own
  truncation; instruments' equalizers excepted), default 90.
  `dynamic_to_velocity` had no other user and is gone. The 32-bin event
  encoding is banded around 90 (88): its round-trip tests compare velocity
  within a bin.
- **Grace chords** take no time in the lift (`Music::Grace` around them,
  as for single grace notes); they pushed every later note back.
- **Transposition.** The Music tree had no notion of it, so every Music-tree
  consumer lost transposing instruments. `Music::Transposition(Transpose)`
  is lifted from a measure's attributes, lowered to the timeline's
  `Event::Transpose`, written as `\transposition` by the Music-path
  LilyPond writer, applied by the note-array walk (sounding pitch by
  default; `pitch="written"` in Python opts out). Since the boards compare
  note arrays, ABC and kern had to carry it: ABC 2.1's `transpose=` (read
  from `K:`/`V:`, written inline as `[K:transpose=N]`; the test oracle
  plays it too) and kern's `*ITrd…c…` (read and written).
  `Transpose::from_semitones` spells a semitone count as the usual interval.
- **Kern interpretations.** The writer wrote clef, key, meter (and now
  transposition) for the first bar only; `interpretation_rows` writes what
  any bar sets, so meter and key changes survive.

Boards: XML→KRN 139/137/143 → 146/144/143, bars 134 → 141 (the later
meters); XML→ABC bars 146 → 147; the ABC-standard writer board 149 → 151
pitches and notes, misread notes 210 → 159; notation board kern clefs
108 → 110. Diagnostics now survive `to_music_document()`/`to_score()`.
Tests: `transposing_instruments_sound_the_same_through_abc_and_kern`,
`transposition_comes_from_semitones_as_the_usual_interval`, and the four
M6 Python repros. Next: M7.

## 2026-10-02 — Epic M: M5 (LilyPond constructs read wrong)

Each construct got a failing test first (`ly_to_ir::tests::m5`).

- `\afterGrace [FRACTION] MAIN { GRACES }`: the handler took the next item
  (MAIN) for the grace and left the block to be read as timed music. MAIN
  now goes through the normal path (`walk_one`: a note, a chord or a
  block) and the block after it becomes after-graces.
- Grace groups: `parse_grace_block` returns voice elements, each with its
  attachments (beams and slurs inside a grace group were dropped), chords
  as chords (they were flattened into one grace after another), nested
  blocks included; `grace_one` reads an unbraced note or chord
  (`\grace <d f>8` was a timed chord). Chord handling moved out of the
  block loop into `handle_chord`, which both share.
- `\repeat tremolo`: read as a volta repeat until now, for both forms.
  One note or chord is a tremolo `N` times its value (`\repeat tremolo 8
  c32` is `c4` with 3 strokes, the `c4:32` representation), two alternate,
  each `N` times its value, with `two_note_tremolo`/`tremolo_start`, the
  representation the writers already use. A longer body is played out with
  an `unsupported-value` warning. The body is walked normally and the
  elements it pushed are rewritten in the voice buffer.
- `\partial 8*3` takes its multiplier; `\time 3,2 5/8` skips its beat
  structure (the signature is the fraction; beaming is M4's).
- Placement: `consume_attachments` emits a `^`/`_` marker before the mark
  it places, and `apply_note_attachments` applies it to the next mark only
  (articulations, ornaments, dynamics, wedges, slur starts, fermatas, which
  are inverted below). A string after a direction is a text script
  (`c^"dolce"` fell out of the attachments and was skipped). `\slurUp`/
  `\slurDown` set where an unplaced slur goes. `-_` maps to portato.
- `\once \stemUp` and its kind apply to the next note only (`once_stem`).
- Marks: `\mark "Intro"` and `\mark \markup {…}` are rehearsal marks
  (they were "ignored for now"), `\mark \default`/`\mark 3` follow
  LilyPond's lettering (no I), and LilyPond 2.24's `\textMark`,
  `\textEndMark`, `\jump`, `\fine` (text above), `\sectionLabel` (a
  rehearsal mark), `\segnoMark`, `\codaMark` are read.

Graces and slurs, both ways: the writers wrote every grace note as
`\acciaccatura` (slashed) or `\appoggiatura`, each of which adds a slur, so
MusicXML graces gained slurs. The reader now reads `\acciaccatura` and
`\appoggiatura` as graces plus an explicit slur to the main note
(`grace_slur_to_main`), and the writers write `\slashedGrace`/`\grace` with
the slurs the IR has. The LilyPond writer also writes placement now
(`placed` in `ir_to_ly/emit.rs`).

The LilyPond oracle is unchanged (148 fixtures compile, the same onsets
and pitches); the boards don't move (their fixtures hardly use these
constructs). Next: M6.

## 2026-10-02 — Epic M: M1 (MusicXML positions) and M2 (MusicXML validity)

**M1.** `mxml_to_ir/part.rs` kept `<backup>`/`<forward>` for direction
offsets only and appended every note to its voice's list; a voice-less
`<forward>` became a spacer in voice 1. Now a `Frac` cursor (whole notes,
so a mid-bar divisions change is harmless) places each note, rest and
chord at its onset; `<backup>`/`<forward>` move it. A `<forward>` with a
voice is that voice's hidden rest, and so is one without a voice that
starts where the last note's voice ended; any other is only a cursor move
(MuseScore's `<backup/><forward/>` before a voice entering mid-bar). The
voices are then laid out by onset with `Timeline::place_voice`, the
LilyPond reader's lanes: gaps become spacers, music overlapping its own
voice moves to a free voice. Chord symbols and figures take the cursor
(plus `<offset>`) in the IR's 4-per-quarter offsets; a second
`<attributes>` in a bar is merged into the first instead of replacing it
(the bar's key and time were lost at a mid-bar clef change).

Positions now come from `<duration>`, as the MusicXML spec and other
readers have it, where they came from `<type>` before. That surfaced two
writer bugs: `compute_score_divisions` ignored dots, so dotted 128ths were
truncated (now: the lcm of every element's length in quarters, and a
multiple of the offset unit), and `voice_duration` counted grace notes, so
the `<backup>` after a voice with grace notes went past the bar's start.
A `<duration>` of 0 falls back to the written value. The suite's 33e,
whose first note is a quarter with a whole note's `<duration>`, now reads
with the gap the file states (it stays in the overfull count).

Results: the suite's 46e reads as described; the overfull-voice count fell
from 7 to 4 (11d–11f are composite meters lytk can't hold; 33e above);
XML→ABC 144/144/145 → 149/149/148 (bars 142 → 146), XML→KRN 138/136/142 →
139/137/143, the notation board's clefs up in four directions.

Kern had to follow: its writer wrote a spacer as null tokens, which in
kern means "the note before goes on", so a voice starting on beat 2 was
read back on beat 1. Spacers are invisible rests (`4ryy`) now, read back as
spacers, and a pickup is found on the longest spine rather than the
leftmost (a voice ending early made the whole piece look like it had a
1/4 pickup). The writer also takes each spine's clef from its own staff
(it took a `HashMap`'s first entry, which made a guard test flaky).

**M2.** The MusicXML writer emitted `<attributes>` only for bars with
attribute changes, so a score without explicit time, key or clef (14 of
35 LilyPond fixtures, every Humdrum score) had no `<divisions>`; a part's
first bar now always has them. The `musicxml` crate writes text and
attribute values raw and reads them raw: lytk now renders the crate's
element tree itself (`musicxml_internal`, already a dependency of the
crate, is now a direct one) with every value escaped, and declares the
4.0 DTD. On reading, a pre-pass decodes entities in text and attribute
values and keeps line breaks inside text (the crate deletes them); `<`, `"`,
newline and tab go through Unicode noncharacters (U+FDD0…), which never
occur in real text, unlike the private-use area SMuFL glyphs use, and are
put back in the score's strings afterwards (a JSON walk, only when any was
used). One `decode_text_bytes` reads UTF-8, UTF-16 by its byte-order mark,
or else Latin-1, for MusicXML, ABC, Humdrum and MIDI text. A part that
times notes before declaring divisions (lytk 0.4.0's output) gets the
divisions its first note implies. MuseScore 4 writes its accidental glyph
names into part names (`BaccidentalFlat Trumpet`); they read as `♭`.

A new note board, LY → XML → IR, measures what the missing `<divisions>`
broke: 35/35 on notes, pitches, onsets and bars.

The review's chord-symbol evidence was wrong in one place: the 2340 lead
sheet really writes both chords of its two-chord bars before the first
note, so both are on beat 1 there; the reader's cursor bug was real
(`chord_symbols_and_figures_sit_at_the_cursor`) and the Python repro now
uses a bar of its own.

Tests: `mxml_to_ir::tests` (cursor, forwards, chord symbols, merged
attributes, inferred divisions, divisions always written), `text_tests`
(encodings, entities, escaping round trip). Next: M5, then M6, M7, M4.

## 2026-10-02 — Full review; Epic M (0.5.0) planned, M0 done

A review of the whole library (2026-10-01): the IR, every reader and writer,
the transforms, the bindings, datasets and CLI, with probes against the 0.4.0
build and a feature-survival matrix (11 real MusicXML files through XML, LY,
ABC, KRN and MIDI, about 30 notation features counted). Notes, pitches,
onsets and bar lengths are well guarded; nearly everything the boards don't
measure is broken somewhere, and the boards can't see it because both sides
of every round trip use lytk's own reader.

What was confirmed (file and line numbers in the plan, summarized here):
- **Lyrics.** The LilyPond reader ignores slur and tie melismas (its slur
  rule only applies under `\autoBeamOff`, and lyrics attach before ties are
  resolved), reads `__` as two skips, splits `a~b` and `don't`, numbers every
  verse 1, keeps only the last `\lyricsto` stanza of a voice and targets a
  part instead of a voice. The writers write `_` only into verses already
  started and never control LilyPond's melismas; MusicXML drops elided text
  and non-numeric verse numbers; ABC drops leading skips; Humdrum ignores
  `**text`; the MIDI reader's syllabic ignores the previous hyphen.
  XML→LY keeps the lyrics of 8 of 38 fixtures.
- **Stems and beams.** The clef's middle line is computed in semitones
  (treble: A4), each note decides alone (a beam mixes up and down), voices
  are ignored; beams cross rests and quarter notes, 3/8, 5/8 and additive
  meters are never beamed. The readers store these guesses, and the LilyPond
  writer writes them back as `\stemDown`/`[ ]`, also inside `\\` voices.
  ABC never beams; kern and the lift drop beams and stems.
- **MusicXML reading** places notes in file order: `<backup>`/`<forward>`
  only move direction offsets, a voice-less `<forward>` becomes a spacer in
  voice 1. The suite's 46e ("voice 2 starts on beat 2") fails; 4 of 11 real
  files get overfull voices. Chord symbols ignore the cursor (all on beat 1).
- **MusicXML writing**: text is not escaped (a `&` in a title makes XML
  nothing can read), and `<divisions>` is missing when the source has no
  explicit time, key or clef (14 of 35 LilyPond fixtures).
- **LilyPond** chord names are written `a:71` for `a1:7`; church modes get
  the major tonic (`\key c \dorian` for D dorian); text scripts
  (`^"dolce"`), `\partial 8*3`, `\time 3,2 5/8`, `\afterGrace`, grace chords
  and single-note `\repeat tremolo` are misread without a diagnostic.
- **Representations**: velocity leaks from one part into the next, MusicXML
  direction dynamics are ignored, transposing instruments are at written
  pitch, grace chords take time.
- **Other writers and transforms**: ABC drops a staff whose bars are all
  multi-voice and closes diminuendos as crescendos; the Humdrum writer makes
  a 2-staff piano read back as 5 parts and 1,595 bars; retrograde leaves key
  signatures in place and doesn't flip beams; `transpose(s, 6)` from G picks
  C♯ major; MIDI keeps source channels shared by different programs; the CLI
  writes only the first movement for ly→ly and transforms.
- **API**: no `load`/`save`, no `PathLike`, scores immutable and not
  picklable, navigation re-copies on every access, the GIL is held by most
  bindings, decoders demand exact dtypes. These and the ML/analysis features
  (tokenizers, augmentation, downloadable corpora, Humdrum spine splits,
  MuseScore files) are planned after 0.5.0.
- Not confirmed: the Humdrum writer does write each staff's clef (the
  piano fixture's lower staff starts in treble); a slurred pair round-trips
  through LilyPond today only because the reader and the writer share the
  same wrong melisma rule (now a guard test for M3).

The owner chose to fix the silent corruption first: Epic M is 0.5.0 (table
in the roadmap) and P5 moves to 0.6.0.

**M0, measurement.** `common::notation_signature` lists a score's lyric
syllables, chord symbols, dynamics (a note's or a measure direction's
alike) and clefs, each at its onset, keyed by no part (a conversion may
split a piano). `tests/notation_fidelity.rs` gates seven directions on it,
per family, with today's numbers as baselines, and gates the count of
MusicXML fixtures read with a voice longer than its bar (7: three are the
composite time signatures lytk can't hold yet, 11d–11f). Baselines
(lyrics, chords, dynamics, clefs): XML→XML 38/7/13/129, XML→LY 8/0/7/125,
XML→ABC 26/5/7/0, XML→KRN 0/0/0/105, XML→MIDI 17 (first verse), LY→LY
0/0/1/16, LY→XML 2/1/2/16. `lilypond_oracle.rs` gains a lyric oracle: 26
small LilyPond files, one per rule, compiled by `lilypond`; its MIDI lyric
events (a Lyrics context is a track of its own) must sit where lytk puts
each syllable. 11 of 26 align today; LilyPond writes a lyric tie as `~`,
and a `_` skip as an empty event (ignored). `tests/test_review_regressions.py`
holds one test per confirmed bug (42), each a strict xfail naming its task.

Next: M1 (MusicXML positions) and M2 (MusicXML validity).

## 2026-09-28 — Release 0.4.0

Epics K and L ship as **0.4.0**, with the Scheme tokens and
`from_lilypond_movements_string` added after K. The version is bumped in
`Cargo.toml`, its only source (and in `Cargo.lock`); `[Unreleased]` became
`[0.4.0] - 2026-09-28`. As for 0.3.0: a pull request to `master`, the tag on
the merge commit, the release workflow publishing to PyPI, and a GitHub
release with the changelog section. The next minor release is P5, which
breaks the Python API (0.5.0). Just before tagging, a version given as a
string to `set_lilypond_version` or `version=` became written as given
(checked, not canonicalized), so lilycorpus's synthesized
`\version "2.24"` keeps its text, and its records their ids.

## 2026-09-28 — Epic L (datasets), shipped with K in 0.4.0

The owner chose to release Epic L in 0.4.0 together with K; it was planned
for 0.5.0.

The datasets module was rebuilt around one private base, `_SourceDataset`,
shared by `FolderDataset` (a source is a file) and the new `RecordsDataset`
(a source is a record's text). A source's reading goes through one
`_read`, which passes the LilyPond options (`language`, `include_paths`,
`strict`) to LilyPond only and `quantize` to MIDI only, and returns the first
movement or all of them. `movements="all"` reads every source once to count
its movements, keeps only the counts, and reads a source again for its items
(the last source read is kept, so a sequential pass reads each twice).

`on_error` applies where the dataset iterates: `for doc in ds`,
`iter_representation`, `to_representation`, `metrics` and the TensorFlow
generator (whose probe item is now the first readable one). Indexing
(`ds[i]`, the torch dataset) asks for one item and raises: a torch dataset
cannot drop an index. Skipped items go to `errors`, keyed by id; a
`Subset` records into its parent's.

The cache key used to be the path and the arguments as given: an edited
file was served stale, and `to_note_arrays()` (which passes `resolution=480`)
and `iter_representation("note_array")` (which passes nothing) wrote two
files. It is now a SHA-256 of the source's bytes, the reading options, the
movement, lytk's version and the converter's arguments with the defaults
filled in; files are written to a temporary name and renamed. `Subset`
now delegates its conversion to its parent, so it uses the cache (it
converted without it). Included files' content is not in the key.

`RecordsDataset.split()` returns `{value: Subset}` for the split field (or
any `field=`), in order of first appearance, so a curated split is never
re-shuffled by accident; passing ratios is a deliberate re-split. Ratio
splits take `groups`: the groups are shuffled with the seed and each goes to
the subset furthest below its share, which keeps a dedup cluster (or a
folder) in one subset. Without `groups` the split is the old one, item for
item. Ids: paths relative to the root, records' ids, `#k` for movements;
`return_ids` adds them to torch and TensorFlow items and batches
(`pad_collate` passes them through). The torch and TensorFlow paths are
tested in CI only (neither is installed locally).

`docs/python-api.md` is written by `scripts/python_api.py` from the stubs,
in the sections of `lytk.__all__`, plus the datasets module; private bases
are folded into the public classes. Two tests keep it honest: the file must
equal a fresh rendering, and every public name of the compiled extension
must have a stub.

Tests: 1,158 Rust, 262 Python (14 skipped without torch and TensorFlow).

## 2026-09-28 — Scheme tokens

K3 left embedded Scheme as one token, noting that the compiled Scheme
grammar could split it. It turned out not to be needed: the main grammar
already parses embedded Scheme into `scheme_*` nodes (lists, symbols,
numbers, strings, booleans, characters, keywords, quotes, vectors,
comments) and LilyPond embedded in Scheme (`#{ … #}`) into LilyPond nodes.
`tokenize` now descends into them, tracking with a stack of ancestors
whether a node is Scheme (inside `embedded_scheme`) or LilyPond again
(inside `scheme_embedded_lilypond_text`), and sets `Token.scheme`. The
Scheme kinds reuse the lexical ones where they mean the same (symbol,
number, string, comment, punctuation); `boolean`, `character` and `keyword`
are Scheme's own, and `scheme` is now the `#` or `$` that opens an
expression, so `source_stats` still counts expressions. A Scheme block
comment's text is in no child node, so a comment is one token, as a string
is. `strip_comments` now strips Scheme's comments as well. Nothing but
whitespace is lost, still: 0 of the corpus board's 2,706 files. The grammar
has two known gaps, which the tokens follow: a datum comment (`#;`) runs to
the end of its line, and `#| … |#` outside a Scheme expression is not a
comment.

## 2026-09-28 — Epic K: K2 (includes)

`flatten` found includes line by line: `\include` had to start a line, and a
line starting with `%{` switched it into a comment until a line starting
with `%}`, so a one-line `%{ … %}` hid every include after it. It now finds
them on the tree (`include_statements`), which also keeps them out of
strings. An include alone on its line replaces the line, as before; one
mid-line is spliced in on lines of its own.

Two normalizations were wrong. Keeping only the last `\language` changes
the language of the music written before it; they all stay now. Refusing
several `\header` blocks rejected valid LilyPond: a second top-level header
copies the first and adds to it (`get_header` in `lily/lily-parser.cc`),
which lytk's reader already does; the error is gone. An include of one of
LilyPond's own files failed as "not found" unless LilyPond's `ly/`
directory was a search path; `scripts/ly_builtins.py` now also lists that
directory (62 files, `LILYPOND_FILES`), and such an include stays as it is.

The readers take `include_paths=`. They flatten with missing files kept
(the walk warns about them, now saying they are not found), read the flat
text, and map each diagnostic back through the pieces `flatten_mapped`
records: text of the source keeps its place, and a diagnostic in an
included file moves to the `\include` that brought the file in, its message
naming it. Positions therefore always refer to the text the caller has.
Two diagnostics of one code in one included file then share a span, and
`into_first` keeps one of them. Without `include_paths` nothing changes:
includes are not followed, as SECURITY.md says, which now also warns that
an include may name any path.

Tests: 1,157 Rust, 241 Python (`TestIncludes`).

## 2026-09-28 — Epic K: K4 (statistics) and K5 (music movements)

`lytk.info(score)` is the dict `lytk info --json` printed, now built in the
library and computed in Rust (`ir/stats.rs`). The CLI built it in Python
through the navigation objects, one Python object per note; a corpus that
wants statistics per record (lilycorpus's wishlist item 7) should not pay
that. The keys the CLI printed stay as they were, and `test_info_json`
checks the CLI prints exactly `lytk.info`. The new counts: voices (distinct
voice numbers per part, summed over parts), bars (the longest part's),
length in quarter notes (each bar as long as its longest voice, grace notes
taking no time), lyric syllables, chord symbols and grace notes.
`source_stats(text)` counts tokens by kind, with lines and error tokens
added to what the roadmap asked for.

K5's first half, single-score readers reporting the movements they drop,
came with J3 and J7; `from_lilypond_music_movements` is the Music-tree twin
of `from_lilypond_movements`.

Tests: 1,153 Rust, 239 Python (`TestStatistics`, `test_music_movements`).

## 2026-09-28 — Epic K: K3 (tokens)

`ly_to_ir/tokens.rs` walks the tree and makes a token of each leaf, and of
three composites kept whole: strings, embedded Scheme and quoted
identifiers. Anonymous leaves starting with a backslash (`\<`, `\!`,
`\(`) are commands, the other anonymous leaves punctuation. An ERROR leaf
is an `error` token, so the tokens of broken input still cover it; MISSING
nodes are empty and make none. The property that matters to callers such
as lilycorpus's dedup is that nothing but whitespace is lost:
`tests/common::token_gap` checks it on the fixtures and on broken input,
and the syntax board on the whole corpus (0 of 2,706 files lose text).

`strip_comments` keeps what LilyPond reads: a block comment between two
tokens becomes a space (`c4%{x%}d4` is two notes in LilyPond), and a line
comment leaves its line break. Scheme's own comments stay, being part of a
Scheme token. Scheme is not sub-tokenized: the roadmap left it optional,
and nothing asks for it.

Tests: 1,152 Rust, 236 Python (`TestTokens`).

## 2026-09-28 — Epic K: K1 (`\version`)

`ly_to_ir/version.rs` holds `LilyPondVersion` and one scan of the tree for
`\version` statements, which the reader (the version goes into every
movement's metadata), the syntax check and the three text functions
(`lilypond_version`, `set_lilypond_version`, `strip_lilypond_version`) all
use. A statement is the command and the string right after it; LilyPond's
lexer allows only whitespace between them, so a comment there makes the
statement invalid, as in LilyPond.

What a version is follows LilyPond 2.24 (`parse-lily-version` in
`scm/lily-library.scm`, since 2.23.8): `x.y.z`, with a free fourth part that
is not compared, or `x.y` for an even `y` only, because within a
development series syntax changes with point releases. LilyPond's lexer
rejects a bad string and a missing one alike, so both are the new
`invalid-version` error. The "program too old" check is LilyPond's own and
is left out. `Score.lilypond_version` is informational: the writers keep
writing `2.24.0`, the syntax they write, unless `version=` says otherwise.
The IR field is skipped in JSON when unset, so existing JSON is unchanged.

The corpus boards now leave out LilyPond's tests of its own errors
(`expect-error = ##t`, 13 files): LilyPond fails them on purpose. lytk
reports an error in 2 of them, the two version tests; before K1 it found
none. The boards ran on the 2.27.3 checkout this time (the 2.26 one was
gone): still the one false positive (`##[ #]`).

Tests: 1,148 Rust (`tests/ly_source.rs`), 234 Python (`TestLilyPondVersion`).

## 2026-09-27 — Release 0.3.0

Epic J (J0–J7) ships as **0.3.0**. The version was already 0.3.0 in
`Cargo.toml` since J6, its only source; `[Unreleased]` became
`[0.3.0] - 2026-09-27` in the changelog. As for 0.2.0, the release commit
reaches `master` through a pull request and the tag goes on the merge
commit; the release workflow's test gate checks that the tag is the
version. Next: Epic K (0.4.0), and lilycorpus can move to `lytk>=0.3,<0.4`
and drop its workarounds (docs/lytk-wishlist.md there).

## 2026-09-27 — Epic J: reading problems the hunt left open (J7)

The hunt's "modes" area read phantom notes: `\drums { bd4 sn }` as two
unrecognized words, and the contents of `\chords`, `\figures` and `\lyrics`
as notes. Top-level music followed rules of its own, not LilyPond's. Checked
against LilyPond 2.22 before changing anything:

- each top-level music expression is a score of its own (`{ } { }` makes two;
  so does `\new Staff { } \new Staff { }`), and music beside `\score` blocks
  is one more, in its place;
- a music variable at the top level (`\m`) is read as music;
- notes outside braces at the top level are a syntax error
  ("unexpected NOTENAME_PITCH");
- `\book { \score { } \score { } }` makes two scores;
- `\chords { }` and `\drums { }` each make one.

The reader now follows these. `walk_top` walks the top level and the inside
of `\book`/`\bookpart` alike; each top-level expression opens a movement
(`begin_movement`) and closes the one before, `\score` closes the open one,
and `\addlyrics` stays with its expression. The movement state (parts,
positions, lyrics, chord names) is reset once, in `finish_movement`, instead
of being saved and restored around each `\score`. `dropped-music` is left
with one job: the movements a single-movement reader drops.

Drum mode reads LilyPond's drum names as General MIDI keys. The table
(`ly_to_ir/drums.rs`, 128 names) is generated by `scripts/ly_builtins.py`
from `ly/drumpitch-init.ly` (`drumPitchNames` → `midiDrumPitches`); `tamtam`
has no MIDI key and is left out. `\drums` opens a `DrumStaff` with a
percussion clef, whose part MIDI export puts on channel 10. `\fixed c' { }`
reads absolute pitches offset by the reference's marks, also inside
`\relative` and in a variable.

A context's music after a nested `\new` or a mode (`\new Staff \new Voice
{ }`, `\new Staff \drummode { }`) used to be left to the next top-level
step, which worked only because that step read it into the same score; with
a movement per expression it would have split the staff from its music.
Context bodies now go through `walk_body`, which reads nested contexts and
mode prefixes. Part ids no longer skip `P1` after a variable definition (the
capture of a variable counted its parts).

CI's fuzz job then found a panic the new figure placement exposed, not
caused: the MusicXML writer, at a grace note (no time) right after writing
the figures due at its beat, asked for the figures of an empty range, which
`BTreeMap::range` refuses. `\new FiguredBass` with a grace note at a
figure's beat hit it before.

Board (d) on LilyPond 2.26.0 (count/files): `dropped-music` 0 (was 77/65),
`unrecognized-token` 247/42 (was 437/78); the others unchanged, board (a)
still 1 file, no file refused.

Tests: 1,143 Rust (`tests/ly_modes.rs`), 229 Python.

## 2026-09-27 — Epic J: J1's hunt, finished

The five areas the first hunt left (commands, values, modes, resources,
other readers) went through a scratch harness, one process at a time under
`ulimit -v 4000000`: 308 hand-made cases, each read by every reader it fits,
checked (syntax and semantic), and sent through every writer, transform,
representation and the JSON round trip, with panics caught and time and peak
memory measured per stage.

Found and fixed:
- *Panics*: `\ottava #2147483647` (`n * 8` overflowed) and
  `#-2147483648` (`abs`); a `**kern` note with 300 dots (the dot counter).
  The ottava sizes were also inconsistent: the LilyPond reader wrote `n * 8`
  (16 for a 15ma), the Score-path writer divided by 8 (a MusicXML 15 came out
  as `\ottava #1`), and the Music-path writer wrote the size itself
  (`\ottava #8` for an 8va) without its sign. `OctaveShift::from_octaves` and
  `octaves` now keep MusicXML's 8, 15, 22 throughout.
- *An abort*: a MusicXML note of 25 million whole notes read fine, and the
  ABC writer (which bars the Music tree by the meter) tied it over every bar
  line until a 1.6 GB allocation failed; an abort, which no firewall catches.
  The MusicXML, ABC and `**kern` readers now refuse music past 100,000 whole
  notes (`adapters::check_*_length`, an f64 estimate that cannot overflow), as
  the LilyPond and MIDI readers did, and the ABC writer, fallible now, refuses
  more than 100,000 bars (hand-made IR has no reader bound).
- *Quadratic time*, measured by doubling inputs of 18 repeated constructs
  (a 4× input must take about 4× the time):
  - meter changes: `Grid::build` retained over every meter at each change
    (reading and lowering; 20,000 repetitions of two meters: 5.8 s → 0.6 s);
    the cadenza lookup per bar is a sweep now too;
  - the ABC writer counted a tuplet run to its end at every group;
  - the Music-path LilyPond writer copied the grace group at every grace;
  - a diagnostic counted its column from its line's start
    (`diagnostics::Columns` counts on along the line).
  `repeated_constructs_scale_linearly` pins the four with a time ratio, which
  does not depend on the machine's speed.

Not bugs, recorded here: at the reader's bound (450,000 notes) every stage
takes about 20 s in all, and the MusicXML writer about 4 KB of memory per
note (the `musicxml` crate serializes through a DOM of its own), 2 GB at the
bound. The two panics and the abort were the whole harvest of the hunt's
308 cases; the other readers held (zero divisions, SMPTE time, lying chunk
lengths, huge counts), within linear time.

Tests: 1,138 Rust, 229 Python.

## 2026-09-27 — Epic J: J6 (release hygiene)

The version is `Cargo.toml`'s alone: `pyproject.toml` declares it dynamic
(maturin reads it), `_core` exports it as `__version__`, and
`test_version_is_the_crates` checks both against the file. It is 0.3.0 now,
the release Epic J is for. The release workflow's test gate fails when the
tag is not `v` + that version. The Python CI job runs on 3.10, 3.11, 3.12 and
3.13; torch and TensorFlow, large, are installed on 3.12 only, so the others
test the bindings and the CLI.

Docs: SECURITY.md said the reader follows `\include` (it reports it; only
`flatten` follows includes), and so did the 0.1.0 changelog entry; README's
"not there yet" described the MIDI importer before 0.2.0; `design.md` gave
test counts from the first weeks and a Rust CLI test suite that no longer
exists; `development.md` spoke of a Rust CLI. `src/tree-sitter/README.md`
records the vendored grammar's upstream commit, found by matching blob hashes
against upstream's history: `b3b38a6` (Tree-sitter 0.26.2); the grammar is
unchanged upstream since (only regenerated, with 0.27.0).

## 2026-09-27 — Epic J: J4 (strings and headers) and J5 (pitch language)

**J4.** `ly_to_ir/text.rs` decodes text as LilyPond's lexer does
(`Lily_lexer::escaped_char`): a string joins its fragments and decodes `\n`,
`\t`, `\\`, `\"`, `\'`, keeping any other backslash; `#"…"` decodes Guile's
common escapes; markup becomes its words and strings, one space where the
source has anything between them (`\markup { \bold "J. S." Bach }` is
`J. S. Bach`). Every reader site goes through `extract_string_value`, so the
fifteen callers the plan listed were fixed at once; it used to return the
first fragment (`texidoc = "Some \"doc\" here"` read as `Some `).

Headers:
- `header_block_fields` reads a `\header` block (string, `\markup` and `#"…"`
  values; `##f` and other Scheme left out), for both the walk and
  `header_fields`.
- Scoping: a `\score`'s `\header` writes the movement's metadata, which is
  taken before the block and restored after it; top-level `\header` fields go
  to `book_header` and fill every movement's unset fields at the end, last
  assignment first, so a book header after the scores still applies, as in
  LilyPond.
- `header_fields(text)` walks the tree once, remembering the `\score` blocks it
  passes to give each field its score index. In Python its spans are
  character offsets, like `Diagnostic`'s (the plan said bytes; Python slices
  strings by character).

Writers: one `helpers::header_block` for both paths writes every field (the
Score path wrote none without a title, composer, arranger or poet; the Music
path left out the poet and the others), the others sorted by key and quoted
when they are no LilyPond identifier. The round-trip test found note text
directions lost by the Score-path writer: `attachments_to_ly` writes them now.
The Music path's lyric quoting is the Score path's.

Acceptance: `snippet_headers` (in the `lilypond-corpus` CI job) compares the
`texidoc` and `categories` of the 389 snippets with a decoder that finds them
by text search: 778 values equal, 108 of the texidocs with escapes. The string
round trip (`tests/ly_text.rs`) puts a quote, a backslash, a newline and
non-ASCII in headers, `\tempo`, `\mark`, instrument names, lyrics and markup
text, and reads the written LilyPond back unchanged.

**J5.** `WalkState::include` maps LilyPond's language files to their language
(`arabic.ly`, Italian names with accidentals of its own, to Italian); the
five files of pitch names lytk cannot read (`bagpipe`, `hel-arabic`, `makam`,
`persian`, `turkish-makam`) raise `unknown-language`, any other file
`ignored-include`. `set_language` serves `\language` at the top level, in
`\score` and in music; an unknown name keeps the language in force. A music
variable keeps the language of its definition for the re-reading inside
`\relative`.

Board (d) after both (LilyPond 2.26.0, count/files): `ignored-include`
221/171 (was 245/192), `unknown-language` 6/6 (new: the files above),
`unrecognized-token` 437/78 (was 595/89); the others unchanged. Board (a)
still 1 file.

Tests: 1,133 Rust, 228 Python (`TestStringsAndHeaders`).

**Next**: J6 (release hygiene), then 0.3.0. J1's unfinished hunt, later. The
reading gaps the warnings show: a music variable at the top level, `\fixed`,
drum mode, and the headers of `\book` blocks (not read).

## 2026-09-27 — Epic J: J2 (exception hierarchy) and J3 (diagnostics, strict mode)

**J2.** `ParseError(LytkError, ValueError)` and `LilyPondSyntaxError(ParseError)`
need two bases, which `create_exception!` cannot give: they are made with
`type()` at module init and kept in `GILOnceCell`s. Readers map through
`read_err` (I/O stays `OSError`, the rest is `ParseError`); writers keep
`ValueError`. `ly_to_ir::read_source` makes a non-UTF-8 `.ly` a parse error.
`Diagnostic` has `__reduce__`, so a `LilyPondSyntaxError` survives pickling
(lilycorpus validates in worker processes).

**J3.** `src/diagnostics.rs` holds `Diagnostic` (byte range, 1-based line,
column in characters; Python gets character offsets, converted in one pass).
Two sources:
- *Syntax* (`ly_to_ir/syntax.rs`, tree only): ERROR nodes (`missing `}`` at
  the opener when the ERROR holds an unclosed bracket or quote, else
  `unexpected …`), MISSING nodes, and three checks the grammar cannot make: a
  `>` outside a chord that is no accent (a `>>` without `<<`); the leftovers
  of a Scheme expression that lost an opening `(` (a `.` after a Scheme value,
  a parenthesis after one unless it is a command's argument, a number, string
  or quote on the line of a top-level Scheme expression that starts it); a
  markup `\override` given a quoted atom instead of a pair. Markup is skipped
  (any word or mark is text there).
- *Semantic* (`WalkState::report`, at the walk's drop sites): the codes in
  `docs/import-export.md`. `unknown-command` checks `builtins.rs`, LilyPond
  2.26's 1,347 commands generated by `scripts/ly_builtins.py` (keywords, the
  `ly/` identifiers, markup commands, context names, units), and the names the
  file assigns (`name = …`, `"\\|" = …`, `#(define …)`). A chord-mode block
  that the walk reads a second time as notes is walked `quiet`. Diagnostics are
  sorted and deduplicated (music inside `\relative` is walked twice).

Precision first: an error must mean LilyPond rejects the input, so valid files
stay readable in strict mode. Calibration on the corpus removed the false
alarms of a first draft: bare words and numbers at the top level are only
judged at the start of the file (elsewhere they may be a function's
arguments, `\testStyle PianoStaff { … } teaching`); `\time 1/0` is a warning
(LilyPond 2.26 only warns, `time-denominator-zero.ly`); `\vshape #'(…) (` and
Mutopia's tagline (`\hspace #-1.0 .`) led to the command-argument and markup
exceptions.

Boards (LilyPond v2.26.0, 2,626 files):
- (a) syntax errors: 1 file, `other/display-lily-tests.ly` (`##[ … #]`, which
  the grammar does not know); the BOM of `bom-mark.ly` is whitespace now. The
  reading adds no error: 1 file. `check_lilypond` median 0.077 ms (release).
- (b) mutations: 499 of 502 caught, all by the syntax check. The board's
  "Scheme parenthesis" used to include slurs, whose deletion leaves valid
  LilyPond; it now takes `scheme_list` parentheses only (42 each way). The 3
  missed leave valid LilyPond: `#'(4 4)` without its `(` is `#'4` and the note
  `4)`.
- (d) warnings (count, files): `dropped-music` 77/65, `ignored-include`
  245/192, `skipped-score` 52/51, `unknown-command` 188/45 (mostly commands of
  included files), `unrecognized-token` 595/89 (drum mode, other pitch
  languages set by an include, chord and lyric text read as notes),
  `unsupported-value` 2/2.

Reading changes. Markup is skipped as text: `c4 -\markup \bold a8 d4` read the
note a8, where LilyPond reads the word `a8` (checked with LilyPond 2.22: its
bar check fails); top-level `\markup`, `\tempo \markup`, `\set`/`\override`
markup values and top-level `\layout`/`\midi` blocks no longer feed the music
walker. Two PDMX fixtures have that `\markup \bold a8`: their first bar is
now short and does not survive the LY round trip, so the fidelity board's LY
bars went 27 → 26 (`tests/fidelity.rs`).

Tests: 1,125 Rust (`tests/ly_diagnostics.rs`: each code on its input, and
valid constructs that must raise nothing), 224 Python (`TestExceptionHierarchy`,
`TestDiagnostics`, `TestCheck`). The LilyPond-shaped fuzzer found one more
panic on the way: `c1:2147483648` read as 31 tremolo marks, which the LilyPond
writer shifted past 32 bits. `:N` past 1024 is no tremolo now, and the writers
cap hand-made IR at 10 marks (`oversized_tremolos_are_written_capped`).

A lesson in the process: building the old HEAD in a worktree with a shared
`CARGO_TARGET_DIR` made later builds in the main tree link the worktree's
code (two fidelity runs "passed" on the old reader); `cargo clean -p lytk`
fixed it. Build other trees with their own target directory.

**Next** (reading gaps the warnings now show; not J3):
- A music variable used at the top level (`\music`) is dropped, as is music
  given to commands the walk does not know (`\fixed c' { … }`, `\drummode`):
  `dropped-music` / `unrecognized-token` say so.
- J1's unfinished hunt (commands, values, modes, resources, other readers).
- J4 (strings and headers), J5 (language files: the `\include "english.ly"`
  behind many `unrecognized-token`), J6.

## 2026-09-27 — Epic J: J0 (corpus boards) and J1 (no panic reaches Python)

**J0.** `tests/ly_corpus.rs` holds three boards:
- `syntax_board` (ignored; CI job `lilypond-corpus` sparse-clones LilyPond
  v2.26.0): 2 of 2,626 valid files come out with ERROR nodes (`bom-mark.ly`,
  `other/display-lily-tests.ly`), 0.3–0.5 ms a file in a debug build.
- `reader_board` (same job): every valid file read, none refused by J1's
  bounds. Its first run caught a real bug (below): 16 regression tests were
  refused for climbing past octave 20, then 4 past 127.
- `mutation_board` (every `cargo test`): one token deleted from each
  committed fixture. Braces, string quotes, chord `>` and `>>` are flagged
  100 %. Deleting `<<` (4/46) or a Scheme `(` (4/47) almost never is: the
  lone `>>` or `)` left behind parses as `punctuation`, and a lone `)` or
  `>` is legal LilyPond (a slur end, the `->` accent). Only the reader's
  context can tell (J3).

Board (d), dropped input per diagnostic code, waits for J3's diagnostics.

**J1, the hunt.** A read-only multi-agent workflow probed the built
extension, one subprocess per input under `ulimit -v`. It ran two hunters to
the end (IR assembly and downstream, structure) before it was stopped. The
five unfinished ones (commands, values, modes, resources, other readers)
are follow-ups. With six hunters probing in parallel at up to 6 GB each,
plus an unbounded fuzz run, the machine ran out of memory. Probes and heavy
tests now run one at a time under `ulimit -v 4000000`.

**J1, the fixes.**
- *Firewall* (`src/python.rs`): every binding that reads, writes or
  transforms runs in `guard()`, which catches the unwind and raises
  `lytk.InternalError` (base `lytk.LytkError`, both in module `lytk`, so they
  pickle). A panic hook installed at module init records the message and
  location instead of printing them while any guard is active. The counter
  is global, not per thread, because the LilyPond reader walks on a thread
  of its own. `_panic_for_tests` checks the firewall from Python.
- *Root causes*:
  - `parse_fraction` and `parse_ly_make_moment` refuse 0 denominators.
  - `\time` drops denominators past `u8`.
  - `\tuplet`/`\times` read their music unscaled when a term is 0 or past `u8`.
  - Figured-bass dots saturate.
  - `beats_fraction` and `actual_duration` are total.
  - `lilypond_log` handles zero-length notes.
  - Staff groups of 256+ staves are refused; the lowering's staff and voice
    numbers saturate.
- *Bounds* (`ly_to_ir/state.rs`); past one the reading stops with a
  `ValueError`:
  - 500,000 generated elements, spent on every push, unfold pass and
    variable splice;
  - 100,000 whole notes, checked with `checked_add`, so coprime
    denominators refuse instead of overflowing;
  - multiplier terms of at most 2^24;
  - durations that are powers of two up to 1024;
  - octaves -128..127;
  - walk depth 2,000, re-walks of variables included.
- *Grid* (`src/ir/timeline.rs`):
  - `MAX_BARS` = 100,000, and the reader refuses a grid that reaches it.
  - Unless notes are tied on, bar lines stop at the bar holding the last
    start; `c'1*1000000000` used to cut a billion bars and then drop them.
- *Stack*: the reader runs on a 64 MB thread. Nested `\tuplet` overflowed
  8 MB at about 400 levels, because `handle_escaped_word`'s frame is about
  20 KB in debug builds.
- *Variables*:
  - Inside `\relative`, a variable being read again is not read again
    inside itself, and a block that names its own variable uses its
    captured music. `a = { c4 } a = { \a \a \a }` then
    `\relative { \a }` was 3^16 notes and is now 3.
  - Splices count against the budget, so twenty-two doubling definitions
    are refused in under a second.
- *Semantics fix*: `\repeat unfold` inside `\relative` restores the
  reference pitch at every pass. LilyPond relativizes the written body once
  and copies it; lytk read each pass relative to the last, and LilyPond's
  page-layout tests climbed to octave 128.
- *Hand-supplied IR*: `from_dict` and `from_json` check divisors,
  durations, octaves, alterations and beats before deserializing.
- *Arguments*: `transpose` ±127, `invert` axis bounds, interval numbers
  1..99.
- *Writers*: MusicXML `divisions` use a checked lcm and fall back to 10080
  when the value exceeds `u16`. `frac_to_steps` computes in `i128`.

**Memory.** The fuzz properties were the out-of-memory trigger:
- `to_piano_roll` caps at 16M steps, which is 2 GiB.
- The downstream property now builds rolls at resolution 4 and skips scores
  over 5,000 bars.
- Refused inputs peak at about 310 MB in a debug build, at the
  500,000-element bound.
- `cargo test` peaks at 560 MB.
- `LYTK_FUZZ_CASES` sets the case count: 32/16 locally, 1,024 in the CI job
  (release build). The reader property takes about 180 s in debug for 256
  cases.

**Next**:
- Finish the hunt for the five unfinished areas, one probe at a time under
  a memory limit.
- ~~`lytk.flatten` on a diamond of includes (`f(i)` including `f(i+1)`
  twice) expands 2^depth.~~ Done: it stops after 10,000 includes or 64 MiB
  of output (`FlattenError::TooLarge`).
- Then J2 (the exception hierarchy on top of `LytkError`) and J3
  (diagnostics: the dropped constructs above become warnings or errors).

## 2026-09-27 — Release plan 0.3.0 → 0.5.0 (planning, no code)

The roadmap gains Epics J (0.3.0), K (0.4.0) and L (0.5.0), from
lilycorpus's request list (`docs/lytk-wishlist.md` there) checked against
0.2.0: nothing on it changed in 0.2.0, which touched MIDI and ABC only.

**Grammar measurement** (the J0 baseline; no in-repo harness yet). The
grammar was compiled on its own, `gcc -shared -fPIC -O1 -I
src/tree-sitter/src src/tree-sitter/src/parser.c -o liblilypond.so` (ABI
14, no external scanner), loaded through `ctypes` into py-tree-sitter 0.25
(`Language(lib.tree_sitter_lilypond())`), and every file was checked for
ERROR and MISSING nodes:
- `lilypond/input/regression/*.ly` (v2.27.3): 1 of 2,155, `bom-mark.ly`: a
  UTF-8 BOM that LilyPond treats as whitespace.
- Its subdirectories: 1 of 162, `other/display-lily-tests.ly` (`##[ #]`).
- `Documentation/snippets`: 0 of 389; `tests/fixtures/ly`: 0 of 35.
- 0.34 s for the 2,155 files.

Hand-made broken inputs:
- ERROR/MISSING for an unclosed `{`, an extra `}`, an unclosed string,
  chord (`MISSING >`) and `<< >>` (`MISSING >>`), Scheme (`MISSING )`),
  block comment, `\score` brace.
- Nothing for `\foobarbaz`, `c3`, `\time 0/0`, a stray `@` and plain words:
  the grammar is token-level (`{ c4 @ d4 }` is `expression_block (symbol)
  (unsigned_integer) (punctuation) (symbol) (unsigned_integer)`), so those
  are for the walk to report (J3).

**Found while planning** (details in the J tasks):
- Six LilyPond inputs panic through the bindings.
- `extract_string_value` keeps only a string's first fragment, in fifteen
  places.
- `\include "english.ly"` is ignored, so `cs4` is dropped.
- The reader never follows `\include`, although CLAUDE.md,
  `import-export.md` and SECURITY.md say it does.
- Header metadata leaks from one `\score` into the next.
- `FolderDataset`'s cache is keyed by path, never invalidated, and bypassed
  by `Subset`.

## 2026-09-27 — Release 0.2.0

Epic I (with P9, performed MIDI) ships as **0.2.0**: version bumped in
`Cargo.toml`, `pyproject.toml` and both lock files; `[Unreleased]` became
`[0.2.0] - 2026-09-27` in the changelog. CI's clippy runs the latest stable
(1.98 on this date), whose `unnecessary_sort_by` now flags
`sort_by(|a, b| a.0.cmp(&b.0))`: check with `cargo +1.98.0 clippy
--all-targets -- -D warnings` (or the current stable) before a release, the
local toolchain being older.

## 2026-09-27 — Epic I, phase D: performed MIDI

A read-only research workflow studied MuseScore's MIDI import (clean-room:
approaches and constants only; lytk is MIT) for swing, the hand split and
quantization, plus lytk's own played-file behaviour. Its predictions were
checked against the Rust code; several of its example expectations were
wrong (noted in the tests). Every step below was written test-first; the
synthetic board grew from 19 to 40 cases, all read exactly.

- **Beats** (`midi_to_ir/beats.rs`, from Dixon's BeatRoot description): one
  tracker from the file's beat, window a fifth of a beat, period corrected
  by a quarter of the error. When it drifts more than an eighth of a beat
  from the file's grid *and* puts the onsets at least twice as near 16ths,
  `read()` re-reads the file with every event moved onto the tracked beats
  (`follow = false`; the re-read stays played, or a piano would lose its
  hand split). The fit condition keeps notation (03ab's 256ths made it look
  played) untouched. Rubato, a late start and a 3 % slower take read right.
- **Onsets of played files** (`quantize/played.rs`): a Viterbi search over
  clusters (notes within a 64th) and candidate points (32nds and triplet
  points of the beats within a beat). Cost = distance + (expected value /
  4) per metric level weaker than the value the note's length expects (5/4
  of it, dotted when the length and the gap are both dotted — a late next
  note alone made gaps look dotted). A beat is plain or triplet throughout;
  a triplet beat needs two onsets off the 16th grid; a change costs 1/256
  whole (1/128 lost a real triplet beat by 2 ticks); a merge 1/64. `Bars`
  now carries each meter (6/8 ≠ 3/4). The played branch of `grid_for` and
  `played_triplets` are gone. Per-point slots instead of a map: 3000 played
  notes read in 38 ms (release).
- **Hand split** (`left_hand`): MuseScore's model — cut each chord, costs for
  span (+20 over an octave, +100 over a ninth), hands ending together (−10),
  a thin left hand (+5), a lone left chord (+10), textures continuing (−12
  octaves / one note, −5 chords) and a busy hand (+10, carried per state so
  it stays O(n·K)). Tracing showed it can't keep left-hand octaves climbing
  past a held right-hand note, so lytk adds a point a semitone of hand
  movement.
- **Swing**: beats with one onset inside at 58–80 % vote swung, at the half
  beat straight; a played file swings with 4+ votes, 3× the straight ones,
  and a median under 72 % (a 3:1 shuffle is a dotted rhythm unless asked).
  Swung beats are warped before snapping, each on its own off-beat; one
  "Swing" text at the start. `with_swing` / `swing=` force it.
- **Staccato**: the "4 louder" rule is for notation files only (velocity
  noise doubled last notes); played files get MuseScore's rule — lengthened
  30 % or more to one written value, the silence a 32nd or more, within the
  note's bar — using the sounding length carried on `QNote`/`Event`.

**LilyPond writer, marks by position.** `emit.rs` keyed marks by the
MusicXML `Direction.offset` (divisions); only the MusicXML reader sets it,
while the LilyPond reader's bar-splitter and the MIDI reader set
`offset_frac`. So every such mark went on its bar's first note (pedal.ly's
`\new Dynamics` hairpins as `\<\!`). The writer now tracks its position as
a `Frac` (`metric_duration`) and keys marks by `offset_frac` (the divisions
`offset` only as a fallback). Oracle velocities 7629 → 7642. Most of the
rest is by design: LilyPond's `Dynamics` performer context has only the pedal
performer (`ly/performer-init.ly`), so its MIDI ignores the dynamics and
hairpins of a `\new Dynamics` staff — where chopin_n, pedal and repeats
write theirs — while lytk plays them on the part's notes.

**Review of phase D** (read-only workflow: a finder per area, a skeptic per
finding; 24 findings stood). Fixed, test-first (the board grew to 51 cases):
- Beats: signatures and tempos keep their ticks on a re-read (only notes,
  pedal and lyrics move: a 3/4 change and a pickup survive); after a miss the
  tracker tries the file's own beat (a tempo after a ritardando no longer
  locks 4:3); acceptance measures 16ths *or* triplet eighths (triplet and
  swung rubato were refused); the exact tolerance scales with PPQ (at 96 a
  quarter every tick is near some tuplet point: performances read as
  notation).
- Hands: start at C3 and C5 (hands that never strike together were swapped);
  a hand's span counts the keys it still holds (C4 under a held E5); the gate
  also takes MuseScore's trigger (notes struck together more than an octave
  apart), so a sparse hand no longer keeps a piano on one staff; prefix sums
  per chord, and a chord over 24 notes is cut at its widest gap (20,000
  stacked notes took 12 s).
- Swing: a beat counts from its played downbeat (within a 32nd, early or
  late) to the next, so a displaced downbeat or a constant lag keep the swing;
  notes within a 64th after the pivot move with it (strummed chords).
- Search: a note's expected value is its length in its bar (a note crossing
  the bar line by a 16th, from a 32nd before it, counts what is left), grown
  to the next onset but no more than doubled, and no longer than the time
  since the note before (from a 16th) — MuseScore's rule; the rest after a
  note no longer pulls it to the downbeat, and long syncopations stay. Ends
  snap to steps up to half the note (a dotted quarter and a rest); no
  candidate before tick 0; `quantize=` rounds down to a power of two.
- Staccato: a release within a 64th past a beat is on it; the legato rule
  keeps its hands off a played staccato (and a gap of exactly a third is a
  rest: a dotted quarter and an eighth rest); a note let go under the pedal
  is no staccato (the part's pedal); runs of LilyPond staccatos compare with
  the note before or after the run; a merged fifth voice keeps its longest
  sounding. The fixture MIDIs gained: durations 7392 → 7464, corpus 119 → 121,
  rests 2470 → 2478 with 11 more cases.
- Ceilings noted in the code: quarter-note triplets in played files (the
  evidence would need two beats); DAW swing-quantized notation files read as
  5-/10-tuplets unless `swing=True`; the hand search keeps one path's hand
  state per cut (approximate, as MuseScore's).

**Verification of the review fixes** (read-only, a skeptic per claim; 17
claims stood, most of them in the fixes themselves). Fixed, test-first
(board 59 cases):
- The a-tempo fallback now needs the file's next beat played too (it took
  off-beats as beats while the performer was still slow, and the last beat
  of slow files).
- Exactness: 2 ticks from 384 a quarter, half a tick below (at 120 a
  quarter one tick still passed performances for notation; at 96, rounded
  quintuplet points must still count).
- Hands hold keys, not a range: each state keeps the keys still sounding
  (a legato line's union of keys threw notes to the other hand).
- Search: the gap to the next note no longer counts (a rest after a note
  pulled it to the downbeat); MuseScore's dotted band (1.45–1.55), and only
  down to 16ths; a level weaker than expected costs a quarter of the value,
  a 32nd at least (a whole note 50 ticks late after 16ths went to a 32nd).
  Ends snap to steps up to 5/8 of a note (halves at 80 % are halves).
- Played staccato: two thirds or less of its new length (a dotted quarter
  at a 90 % gate is no staccato half); the target is the next point of the
  note's own grid (the beat, or its half, quarter or eighth its start lies
  on; the 6/8 beat is a dotted quarter); a tap on a beat still reaches the
  next point; a played legato gap is a 16th at most (a whole note and an
  eighth rest stay).
- LilyPond staccato runs pass only over detached notes (an unmarked note
  before an \mf was marked), found in two linear passes (it was quadratic).
  Documented drop: MIDI → IR → MIDI → IR durations 5 → 4 — one note of
  chopin_n's re-read (see fidelity.rs); the first reading is unchanged
  against the source (TRUTH_FULL 7464).
- More ceilings: after a slow ritardando, eighths a tempo can lock as
  triplets (both explain the onsets; nothing else tells them apart); a long
  note starting off the beat after a long rest reads on the beat (the metric
  prior, as MuseScore's); the waltz split still errs once the right hand has
  let its note go (MuseScore's terms: hands ending together, one-note
  melodies).

**Next:**
- Tempo induction for a performance far from the file's tempo from the
  start (beats.rs ponytail note), when a real file needs it.
- Uneven chord releases split a chord into voices; the first 256 onsets in
  staff order decide the whole file (a drum track can make a played piano
  "exported").

## 2026-09-26 — Second review fixes; LilyPond writer against the oracle

**Second review (read-only verification of the 30 fixes).** 11 findings
stood and all are fixed, with tests:
- MIDI reader: grand staff with the program only on the top staff (c0);
  last-staccato check now uses LilyPond's `min(len/2, 0.5 s)` cap (c3, both
  directions); per-voice dynamic levels, a mark shown once per onset (c5);
  `MAX_HELD_BARS` (500,000) caps the total held length (c9's chord case);
  exact 64ths/128ths on their grid are no graces at low PPQ (c6); graces
  scaled inside a triplet are found (`Quantizer::grace_value`).
- `lift`: an ending start that also opens a repeat starts that repeat (c21).
- MIDI writer `played_order`: a lone ending closed by a backward repeat plays
  only on its pass.
- LilyPond reader: an empty trailing alternative gives the previous ending
  its repeat sign; a lone alternative closes the repeat like none.
- ABC reader: no default voice for the blank text before a first `[V:]`.
- Retrograde keeps trailing bar lines last.

**LilyPond writer vs the oracle** (`cargo test --test lilypond_oracle --
--ignored --nocapture`, LilyPond 2.22.1): 148/148 compile (was 142), onsets
11664/11705 (was 8102), +off 11645, +velocity 7629. Fixes: `\compoundMeter`
for additive meters (reader too); `duration_to_ly` writes `1*n/d` for
lengths no value writes (was `R4` for `R1*3/4`, which shifted whole staves);
bar-start lines (attributes, marks, breaks) go inside an opening repeat or
alternative, bar checks inside the closing alternative; one-element tuplets
close at a ratio change; bar-ending graces carry over the bar check
(`EmitState.grace_carry`); quoted lyric syllables both ways;
`\transposition` both ways (`Event::Transpose`, `Transpose::sounding_c` /
`from_sounding_c`); ChordNames silenced in `\midi`. The oracle now aligns by
the best global offset (LilyPond shifts a piece that opens with a grace) and
lists fixtures by velocity mismatch.

**Next:**
- Velocity: chopin_n, repeats and pedal differ on ~1800 notes. The written
  hairpins collapse to `\>\!` on one note (reader or writer loses the
  wedge span); then compare LilyPond's hairpin interpolation with ours.
- Remaining onset differences: grace chords and after-graces (24b, 24c, 24d,
  33f), 23e tremolo, microtones (01d, 01f), 31a.
- Plan: Phase D remainder (swing, hand-split cost model, beat tracking,
  Viterbi quantizer), `[1,2` multi-pass endings, kern endings.

## 2026-09-26 — Epic I, phase D (first part): performed MIDI

Four synthetic performed cases were added to the MIDI board first:
- legato eighths with ±15-tick onsets and uneven velocities;
- eighth triplets at ±10;
- a piano played on one track;
- (in unit tests) a D major tune with no key signature, and a karaoke file.

The legato eighths and the piano's notes already read right after IC.

- **Played triplets.** A played beat takes a triplet grid (3 or 6 a beat)
  when it fits within a 64th, its total error is below the 16th grid's, and
  two onsets or more are clearly nearer a triplet point than a 16th. That
  is MuseScore's evidence rule, simplified, and unevenly played 16ths stay
  16ths. The synthetic board is at 19/19.
- **Hands.** In a played file, a keyboard track with a fifth of its notes
  or more on each side of middle C, over two octaves or more, becomes two
  staves split at middle C (pedal to the left hand, words to the right).
  Exported files keep their staves: a one-track piano there was one staff.
- **Key.** A file with no key signature gets the key whose
  Krumhansl–Kessler profile best matches the duration-weighted pitch
  classes, when it isn't C or A minor, so spelling follows it.
- **Karaoke.** In a file whose text events include `@` headers, a track's
  text events are its lyrics (`/` and `\` line marks dropped; a syllable
  the next continues gets a hyphen).
- **T9.1.** `MidiToIrAdapter::with_quantize(Some(16))` and Python's
  `from_midi(…, quantize=16)` cap how fine played music is snapped.

Not done (roadmap P9): swing (swung pairs read as triplets), a hand-span
cost model for the split, beat tracking, a Viterbi quantizer, and staccato
from timing alone.

Tests: 1,068 Rust, 187 Python.

## 2026-09-26 — Epic I, second review: 30 fixes

A read-only adversarial review of phase C, A2 and the phase-L review fixes (3
lenses, 2 skeptics per claim, 63 agents) confirmed all 30 claims; all are
fixed, each with a regression test.

- **MIDI reader (13).**
  - Tracks and size: only LilyPond's `staff:voice` tracks join (MuseScore
    names both piano staves after the part), and names lose MuseScore's
    trailing NUL. The size guard now counts every event and total whole
    notes, checked before any position is computed.
  - Graces: a group's graces follow the chain to the note it leads to; the
    grace length must match 9/40 within a tick (a 128th is not a 32nd
    grace), and zero-length notes are never graces. 128-bit arithmetic in
    that test.
  - Dynamics and staccato: dynamics are per staff and per onset, less a
    staccato's 4; a last note is a staccato only when played at half length
    or less.
  - Voices: rests of a secondary voice start from the bar it stops in, a
    fifth voice merged into a chord cuts both to the shorter, and grace
    notes sit inside tuplet brackets.
- **ABC reader (8).**
  - Structure: `Z2`/`X2` have bar lines between their bars; an `x` in a
    tuplet takes its ratio; broken rhythm reaches into a closed tuplet
    (`last_timed`) and scales the written value, keeping the ratio.
  - Robustness: BOM stripped; `[V:` in comments and quotes ignored; checked
    meter sums; `L:0` refused; tunes that don't read are skipped.
- **Review fixes (9).**
  - Repeats: `discontinue` endings stop; an ending stops before a new
    repeat; counts come from the backward repeat too.
  - Lone endings: an ending that plays only the first time is an empty
    alternative after it in lift (`volta_layout` drops trailing empty
    endings and writes a lone LilyPond alternative as part of the body).
  - Other: lifted directions lose their stale staff number in the lowering;
    grace groups on the Music path; mixed grace commands join; nested
    part-group numbers are distinct; a leading `Partial` replaces the
    pickup; a bar line at position 0 opens the first bar.

Found while fixing:
- **Note arrays.** A tie from single-voice music into a multi-voice bar was
  never closed (each branch had a fresh tie scope), so a later note of that
  pitch — bars later — was fused into it; chopin_n lost notes that way.
  Fusing now needs the note to start where the held one ends, and branches
  share and hand back the tie scope.
- **LilyPond Music-path writer.** It dropped per-note chord ties and wrapped
  grace groups in doubled braces, which the LilyPond reader loses (a
  follow-up for the reader).
- **Grouping graces in lift** (a first attempt) changed note-array timing of
  graces across bar lines (24a), so the grouping moved to the writer that
  needs it.

Boards:
- XML→ABC onsets 144 → 145; bars 144 → 142, the planned drop, because
  repeat counts are now honoured and ABC writes the extra passes out.
- ABC writer 149/158, 210 misread.
- MIDI source 7,938/8,097 onsets (the source now counts ties right),
  7,392 with duration; synthetic 18/19 (the performed-triplets case is
  phase D's); rests 2,473.

Tests: 1,063 Rust, 186 Python; `lilypond` oracle unchanged.

## 2026-09-25 — Epic I, phase A3: ABC structure on write

`emit_body` now consumes a queue of events, so an event can put pieces back:
- A `Simultaneous` that fits the rest of the bar it starts, which is what
  lift makes of a multi-voice measure, becomes the first voice inline (padded
  with `x` to the longest voice), and the others become `&` layers written
  just before the bar line. They are written *at* the bar line, so their
  accidentals follow the first voice's, as a reader goes through them. A
  `Simultaneous` running across bar lines is written as its richest voice,
  as before. `walk` keeps the voices instead of choosing one early.
- A note, chord, rest or skip longer than the rest of its bar is cut there:
  the head is tied and keeps the marks, words and slur start; the tail keeps
  the onward tie and the slur end.
- `Music::Skip` is written as `x` and moves the bar clock; it used to be
  dropped, putting the bar lines after it in the wrong places.
- Lift marks a bar that isn't its meter's length with `Music::Partial` (the
  review's disputed d2). Excluded: the opening pickup (`partial_duration`),
  a short last bar and cadenza bars. Without it, the overflow ties cut
  chords.abc's 5/4 bar in two.

Boards: XML→ABC 141/141/139 → 144/144/144, bars 141 → 144. The ABC writer
vs the standard: 148/158 pitches and notes, 212 of 20,841 notes misread,
from 5,735 (6,702 at IA1). Tests 1,050 Rust, 186 Python; the `lilypond`
oracle is unchanged.

Left from IA3: the reader's own Music tree keeps repeats as bar lines (the
score and its lift rebuild them), noted in the roadmap.

## 2026-09-25 — Epic I, phase A4: ABC content

Test first (`tests/abc_content.rs`, each case read and then read again after
the writer):

- **Reader** (`abc_to_ir.rs`):
  - Decorations go on the next note (`VoiceStream.pending`): dynamics,
    hairpins as wedges, `.`, `!>!`, `!tenuto!`, `!wedge!`, `!breath!`,
    trills, mordents, turns and fermatas, and the one-letter forms (ABC 2.1
    §4.14). Bowings, segno and coda have no place in the IR and are skipped.
  - `(` and `)` are slurs, numbered when nested.
  - A quoted string starting with a note letter is a chord symbol
    (`Music::Harmony`: root, accidental, the quality through the shared
    `harmony::kind_from_suffix`, bass after `/`); otherwise it is words
    (`^` above, `_` below).
  - `Q:` (`1/4=120`, `"Allegro" 3/8=80`, the old `Q:120` in `L:` units) is
    a tempo. A header `Q:` opens the first voice only.
  - `w:` syllables go on the voice's notes since the last `w:` line (tuplet
    notes and an overlay's first layer included), following §5.1: `-`, `_`,
    `*`, `~`, `\-`, `|`. A `w:` line right after another is the next verse.
    `W:` goes to metadata.
- **Writer** (`ir_to_abc.rs`): the inverse. A direction's dynamic or
  hairpin (how MusicXML usually stores them) is carried onto the next note.
  A tempo that opens the first voice becomes the header `Q:`. Each music
  line is followed by its `w:` lines, with `*` under a note without a
  syllable and `_` while one is held; the last one gets its own line (a
  blank line would end the tune).
- **Shared:** the chord-quality table moved from the LilyPond reader to
  `ir/harmony.rs`, with the usual lead-sheet spellings (`M7`, `-7`, `°`,
  `ø`, `+`, `m7b5`) and a reverse `suffix_of_kind`.
- **Lift** weaves a measure's directions and chord symbols into its (first)
  voice at their offsets; it used to put directions at the bar's start and
  drop chord symbols.
  - That exposed the LilyPond Music-path writer printing a chord symbol as
    a bare pitch, a note: it now writes nothing for one, since there is no
    `ChordNames` context in that writer yet.

Boards:
- The MIDI round trip reached 5/5/5 (chopin_n is stable, now that grace
  notes are recognised only at LilyPond's exact lengths).
- The ABC writer board's misread notes fell 6,187 → 5,735.

Tests: 1,049 Rust, 186 Python.

## 2026-09-25 — Epic I, phase C: MIDI reader for notation-exported MIDI

`src/adapters/midi_to_ir.rs` became `midi_to_ir/` (`mod.rs`, `quantize.rs`,
`voices.rs`); everything from voice assignment to measure building was
replaced (MuseScore's pipeline, simplified; no code read or copied beyond
the ideas):
- **Signatures and bars.** Time and key signatures and tempos come from
  every track (the old reader replaced the conductor's with a track's own).
  Bars re-anchor at each time signature. A first time signature shorter than
  the one a bar later is a pickup (what MuseScore and lytk write): the real
  meter at 0 plus a `Partial`. Files past 100,000 bars are refused, as are
  format-2 files.
- **Quantize positions, not durations** (`quantize.rs`). Each quarter-note
  span of a bar takes the coarsest grid — plain 1/2/4/8/16 or tuplet
  3/5/6/7/10/12 steps — that puts all its onsets within 2 ticks; a file with
  less than 80 % of its first 256 onsets on a grid is "played" and gets
  plain grids within a 64th. Ends snap to their span's grid (or the note's
  own when nothing starts there), exactly onto a finer one up to 32nds in
  exported files. Graces are notes of exactly 9/40 of a quarter, eighth,
  16th or 32nd (how LilyPond and lytk play them), off every grid up to 32nds,
  ending where another note starts. Arithmetic is on integers (ticks ×
  53,760 puts every grid point and bar line on a whole unit): the rational
  version took 8 ms of chopin_n's 22.
- **Chords and voices** (`voices.rs`). Same start and end → chord; an event
  goes to the free voice nearest in pitch, at most 4 a staff (the busiest cut
  short past that), voices numbered from the top. A note is held to the next
  over a gap of a third of its length or less (legato), or up to its length
  when it was played 4 louder than a neighbour (LilyPond's and lytk's
  staccato; then marked staccato). A "detached run" rule was tried and
  dropped: a note followed by an equal rest is as common as a halved
  staccato (pedal.midi's bass), and timing alone can't tell them apart — the
  synthetic "detached quarters" case now expects eighths and rests, and a
  new "staccato quarters" case covers the 4-louder signal. Drum hits last to
  the next.
- **Notation.** Each voice becomes positioned elements (`Writer`): graces,
  notes and chords spelled with `notate` in the written ratio (plain when the
  length spells plainly), rests only where a voice is silent (a secondary
  voice only in bars where it sings; in a tuplet beat a rest is cut at the
  beat), tuplet brackets a beat at a time, lyrics on the top note starting at
  the lyric's tick, dynamics where the part's velocity band changes. Staves
  fold with `shift_staves`, then one `Grid::build_tied` and `split_tied`, and
  `post_process_beams_and_stems` (moved to `src/ir/` earlier today).
- **Parts.** A staff per track and channel; LilyPond's `staff:voice` tracks
  of one staff join. Two consecutive keyboard tracks (program 0–7 or none),
  the first higher, are one two-staff part when their names say so: lytk's
  `X 1`/`X 2`, LilyPond's `staff:` names, or a keyboard or hand word — a
  violin and a cello written without instruments also play program 0.
  Channel 10 is percussion (percussion clef); other clefs from the range.
- CC64 becomes pedal marks, collapsed to the net change at each 64th;
  tempos are rounded to whole beats a minute where a writer truncated them
  (LilyPond's 99 is 606,060 µs).

Found and fixed on the way: the LilyPond writer wrote each grace note as its
own `\acciaccatura`, and two in a row make LilyPond abort
(`is_grace_fixup_sane`) — now one group; this was the "three grace fixtures
write no MIDI" follow-up. It also wrote fractional tempos, which LilyPond
rejects. The MIDI writer undid a staccato's shortening on a tied note (the
tie joined to the continuation's full end); the share is now kept over the
chain, which made MIDI → IR → MIDI stable again for the pieces with tied
staccatos.

Boards:

| Board | Before | After |
|---|---|---|
| Source truth, onset+pitch | 6,135 | 7,938/8,107 |
| Source truth, +duration | 5,535 | 7,387 |
| Source truth, time signatures | 15/18 | 18/18 |
| Source truth, keys | 5/7 | 7/7 |
| Source truth, bars | 0 | 1/5 |
| Synthetic | 7/15 | 16/16 |
| Corpus notes | 114 | 119/142 |
| Corpus bars | 100 | 120 |
| MIDI round trip | 4/4/3, bars 4 | 4/4/4, bars 5/5 |
| `lilypond` oracle compiling | 139 | 142 |

- **Quality:** the voices metric is now per staff (max 4), equal bar counts
  19 → 21, and no odd durations. Rests rose 2,504 → 2,515, the one rise:
  inside a tuplet beat a rest is now spelled beat by beat, where one odd
  tuplet rest straddled two.
- **Benchmark:** `from_midi` on chopin_n takes 10.9 ms, against 8.5 ms for the
  old reader (the budget was 2×). `to_midi` 2.3 ms.
- **Spot check:** `lytk convert chopin_n.midi -o c.ly && lilypond c.ly` gives
  the source's meters and keys where it changes them, and compiles. Eight
  `r64`s are left, in the cadenza's irregular tuplets.

Tests: 1,045 Rust, 186 Python.

Not done: `Grid::build` with an explicit end, which the plan listed, wasn't
needed: the notes are placed before the grid is built. Follow-ups are in the
roadmap. An accent played 20 louder flips the dynamic band for one note. The
cadenza doesn't read back exactly. A staccato counts only when played 4
louder.

Next: phase D, performed MIDI (roadmap P9).

## 2026-09-25 — Epic I, phase L review: 19 fixes

A read-only adversarial review of phase L (4 lenses, 2 skeptics per claim,
56 agents; the first run hit the session limit and was resumed) confirmed 21
findings; 19 are fixed, each with a regression test:
- **Bar lines that close and open.** `::` and a `|:` that also ends an ending
  were one bar line on one side; the lowering now splits them into a right
  (backward repeat / ending stop) and a left (forward repeat) bar line.
- **Implied repeats in lift.** A repeat with no forward sign — at the start,
  after a finished repeat or a thick bar line, when a backward repeat or an
  ending comes before any forward sign — is rebuilt (`implied_repeat`); this
  is the old 45b follow-up.
- ABC reader: an ending still open at the end of the voice is closed; with
  no meter every bar is its own length (a Partial each), where the grid used
  to invent whole-note bars.
- ABC writer: the last ending closes with `||`; `repeat_direction` wins over
  the style (MusicXML light-heavy + backward was written `|]`); passes past
  two are written out before the repeat; `Music::Partial` sizes its bar;
  meterless scores are barred every whole note (a reader keeps only the bar
  lines written). The oracle's `passes_for` no longer reads a later
  section's endings.
- Lowering: a lifted direction is placed at its offset (split reset it to
  0); refolding an already folded piano (`shift_staves`) keeps its staves;
  a note that ends one slur and starts the next keeps both on its first
  piece; cut pieces keep their tremolo; `place_run` stops at lane 255.
- MusicXML part-list recurses into nested groups.
- LilyPond writer: `with_pickup` enters a container only when it is the
  first music; `partial_to_ly` writes `2.`, `8*5`, `4*2/3`; retrograde
  moves each `Partial` back over exactly its bar (`Music::written_length`,
  now shared with the ABC reader) and sets the reversed pickup to what the
  old last bar lacked.

Not fixed (follow-ups): `[1,2` multi-pass endings need a list of ending
numbers in the IR; kern writes no endings (`*>` expansion lists); lift never
produces `Music::Partial` for a mid-piece irregular bar, and part-group names
are dropped by the lowering (both pre-existing).

Also, as phase C groundwork, `post_process_beams_and_stems` moved to
`src/ir/beams.rs`: it now visits parts inside groups and takes each stem's
clef from its own staff.

Boards: XML→ABC bars 138 → 141; MIDI corpus notes 113 → 114; one planned
drop, XML→KRN onsets 143 → 142 (45b: the source now plays its endings, the
kern copy can't; see `tests/fidelity.rs`). Tests 1,051 Rust + 186 Python;
`lilypond` oracle unchanged.

## 2026-09-25 — Epic I, phase A2: ABC durations

Test first: 15 new reader cases in `tests/abc_standard.rs`
(`reader_reads_durations`), read by lytk and by the oracle; 13 failed.

- Each voice keeps its own `L:` and meter (`VoiceStream.unit`, `.meter`); a
  body `L:`/`M:` changes only its voice, as ABC 2.1 says. The tune keeps the
  header's, from which voices start and the pickup is judged.
- Broken rhythm: `>`/`<` scale the last note, chord or rest before and the
  next one after (`>>`: 7/4 and 1/4).
- `Z`/`ZN` are N whole-bar measure rests of the voice's meter (a bar is a whole
  note under `M:none`; N is capped at 1,000); `X`/`XN` and `x` are skips.
- `[V:…]` anywhere in a line (`split_inline_voices`); a body `V:` line and an
  inline one share `switch_voice`, so both apply `clef=`/`octave=`.
- `(5`, `(7`, `(9` take q = 3 in a compound meter (6/8, 9/8, 12/8, …).
- Additive meters keep their groups (`beats = "2+3+2"`); `(2+3+2)/8` read 3/8.
- `&` overlays: at `&` the bar so far becomes a layer; at the bar line the
  layers become one `Simultaneous`, which the lowering puts in voices of their
  own. The oracle learned it too (time goes back to the bar's start; the next
  bar starts after the longest layer), checked by hand. Accidentals are
  shared between layers; multi-bar `(&`…`&)` is not read.
- Pulled forward from A3, because A2 exposed it: ABC bar lines are real bar
  lines. A bar that doesn't fill (or overfills) its meter starts with a
  `Music::Partial` of its length (`mark_irregular_bars`), so the lowering
  keeps it whole; a short first bar stays the pickup, a bar with a meter
  change inside is cut there by the grid anyway. The old reader judged the
  pickup against the *last* meter it read, which kept 11d's overfull first
  bar whole by accident; with that fixed, 11d dropped until irregular bars
  were kept.

Also from phase L's follow-through: the `**kern` writer writes repeat signs
(`:|!`, `!|:`) from the measures' bar lines — with repeats no longer written
out by the lowering, `MusicDocument` → kern would have played them once —
and the kern reader reads `:|!|:` as both signs.

Boards: XML→ABC 141/141/139 (from 138/138/139), bars 138 (from 135);
XML→KRN onsets 143 (from 140). ABC reader 4/4; writer board unchanged
(141/140, 6,187 misread). Tests 1,040 Rust + 184 Python.

A repeat written with bar lines (`|: … :|`) is not unfolded by note arrays
of the reader's Music tree — the reader keeps bar lines, not
`Music::Repeat`; that is A3.

From A4, done while the review ran: `from_abc_tunes()` (Rust
`convert_str_tunes`/`convert_file_tunes`) splits a file at its `X:` lines and
reads each tune with the file header in front; `lytk convert` writes every
tune, like LilyPond movements.

Next: A3 — endings and repeats as `Music::Repeat` in the reader; the writer
ties overflow across bar lines, writes spacers as `x` and inner voices as
extra `V:` voices.

## 2026-09-25 — Epic I, phase L: one bar-splitter for the crate

The Layer-1 lowering (Music tree → Score; used by the ABC and `**kern`
readers, their writers, and the LilyPond Music path) had its own splitter: it
cut each staff on its own grid, copied a note that crossed a grid line into
both bars (`D|G2A2|B4|` gave 6 notes), placed bar lines left or right by a
`location` field the ABC reader never set (so `|:` became a right bar line
and the repeat was lost), unfolded volta repeats, and dropped staff 2's
clefs, harmonies, figures and bar lines in a piano group (a PianoStaff inside
a StaffGroup came out twice).

Now it uses the LilyPond reader's machinery:
- `timeline.rs` moved to `src/ir/` (`pub(crate)`). Each staff's timed events
  become a `Timeline` (voices placed as runs with `place_voice`; time, key,
  clef, direction, bar line, harmony, figure and partial events at their
  positions). Piano and grand-staff groups fold innermost first through
  `into_staff` + `absorb`; StaffGroup and ChoirStaff brackets are rebuilt in
  staff order, outermost only.
- One `Grid::build_tied` over all parts: unlike `Grid::build` (LilyPond's
  rule, no bar after the last onset) it keeps bar lines up to the end, so a
  long last note is tied into its own bar. `split_tied` cuts every element
  that crosses a bar line into tied pieces, spelled by `src/ir/notate.rs`
  (greedy, longest value first, at most one dot, tuplet ratio kept). The
  first piece keeps what belongs to the attack (lyrics, dynamics,
  articulations, slur start); every piece but the last starts a tie.
- Bar lines by position: a forward repeat, an ending start or an explicit
  `location = left` goes on the left of the bar starting there; anything else
  on the right of the bar ending there.
- A volta `Music::Repeat` is walked once and emits its forward and backward
  repeat bar lines and the ending start/stop bar lines — the reverse of
  `lift_repeat_group` — instead of being unfolded.
- Pickups: `metadata.partial_duration` is an `Event::Partial` at 0. New
  `Music::Partial(Duration)` (the bar starting here lasts d) lowers to
  `Event::Partial`; `ir_to_ly` writes it as `\partial`, and also writes the
  opening `\partial` from `metadata.partial_duration`; retrograde moves each
  one back to the start of its bar.
- ABC reader: endings `[1`, `[2`, `|1`, `:|2` are ending bar lines (they
  were read as one chord of the notes around them), and a short first bar
  sets `partial_duration`. ABC writer: repeats are written as `|:`/`:|` with
  `[1`/`[2` endings (they were dropped), a bar line replaces the meter's `|`
  at the same position instead of doubling it, and a pickup starts the first
  bar short.
- `**kern`: with repeats no longer written out by the lowering, the writer
  had to mark them — it writes `:|!` / `!|:` from the measures' bar lines
  (endings still aren't written; kern needs `*>` expansion lists). The reader
  reads `:|!|:` as both signs; it kept only the backward one.
- The old splitter (`split_events_into_measures`,
  `compute_measure_boundaries`, `collect_voice_events`) is gone.

Not done here, moved to phase C, which needs them: moving
`post_process_beams_and_stems` to `src/ir/` (with stems from each staff's own
clef) and `Grid::build` with an explicit end. The plan's "split at the
strongest beat" became plain greedy spelling; beat-aware spelling comes with
the MIDI reader, which is the first user that needs it.

Boards (all up): XML→ABC 130/129/127 → 138/138/139 (bars 126 → 135),
XML→KRN 132/130/130 → 138/136/140 (bars 119 → 133), ABC round trip bars
3 → 4, LY bars 26 → 27. ABC writer vs the standard 141/158 pitches, 140/158
notes, 6,187 misread (from 6,702); ABC reader 4/4. Tests 1,036 Rust +
184 Python.

Next: A2 (ABC durations: broken rhythm, `Z`/`X`, inline `[V:]`, per-voice
`L:`/`M:`, `&` overlays, compound-meter tuplets, `(2+3+2)/8`).

## 2026-09-25 — Epic I, phases A1 and B: ABC pitches, MIDI export like LilyPond

**A1 — ABC pitches.** The reader keeps a pitch state per voice: the key as an
alteration per letter (tonic, every mode, `exp`, explicit accidentals, `none`,
`HP`/`Hp`), the `octave=` shift (also from `-8`/`+8` clefs, which transpose
per ABC 2.1 §4.6), the bar's accidentals keyed by (letter, octave) — or by
letter under `%%propagate-accidentals pitch` — and the pitches tied into the
next note (a tied note keeps its accidental over the bar line, as abc2svg
does). Lowercase field lines (`w:`, `s:`, `+:`) are not music; an empty line
ends the tune; a second `X:` stops the reader; `M:` numerators past 255 are
refused (the old `u8` wrap made a 0-length bar and hung the lowering, which
now also guards 0-length meters). Chords: a member's own length and tie
(`[C2E2G2]`, `[C-E]`), decorations inside skipped, a chord tie put on every
note (lowering only reads per-note ties). A tie after a tuplet reaches its
last note.

The writer keeps the score's spelling and tracks, per voice, what a reader
would sound for an unmarked note under *both* accidental rules (same octave,
every octave). It prints an accidental whenever either would be wrong; after
a grace note's accidental or a mid-bar key change it can't know, so the next
notes state their own. Every key has a name (the `_ => "C"` fallback made G♯
minor `K:Cm`); keys past 7 accidentals are `K:C` with explicit accidentals;
triple accidentals are respelled. It no longer writes a blank line after a
voice block — ABC readers end the tune there, so every multi-voice tune lost
its later voices (the oracle caught it once it honoured the rule).

A 67-agent review (3 lenses, 2 skeptics per claim) confirmed 31 findings:
20 fixed here (the ones above plus oracle fixes: `::`, repeat unfolding after
an ending with no second ending or after a finished repeat, `octave=` without
a tonic, graces before a rest), 11 already planned for A2–A3. The boards' no-op
panic hook, global to the test binary, hid every other test's failure message:
`common::safe` / `common::quiet` now silence only their own thread.

**B — MIDI export**, rewritten as a player over the score (LilyPond's
performers as the reference, checked against its MIDI of the fixtures):
- a score-wide bar table from each bar's *content* (so a pickup is short) and
  the played order of bars (volta repeats with endings; `unfold_repeats`);
  a bar whose length differs from its meter gets a time signature of its
  length, then the meter (MuseScore's convention);
- positions stay exact fractions; ticks as LilyPond computes them (note-on
  truncated, note-off = on + truncated length);
- velocity: LilyPond's `absolute-volume-alist` × 127 and
  `instrument-equalizer-alist`; the volume curve per voice follows
  `lily/dynamic-performer.cc` — hairpins share the change to the next dynamic
  by length, depart 25 % of the range without one, peak at
  `calc_departure_volume` for cresc→dim; `Note.velocity` wins; articulations
  from `ly/script-init.ly` (staccato min(½, 0.5 s) +4, staccatissimo 1/8 s +6,
  portato ¾, accent +20, marcato +40), taken from the whole chord;
- grace notes before the beat for 9/40 of their length, cutting the note
  before; after-graces lead to ¾ of their note;
- ties joined per voice and key, also when the next note says the tie stops
  there (`tieWaitForNote`, MusicXML stops); unisons merged as LilyPond's MIDI
  walker does (same start → one note; later start → cut and continue);
- channels: `Part.midi_channel` is 1–16 everywhere (MusicXML was stored
  1-based and used 0-based); one channel per part (the pedal holds both
  hands), percussion on 10, sharing by program past 15; CC64 pedal, lyric
  events, instrument name, `creator: lytk <version>`, `<transpose>` applied.

Verified by probing LilyPond 2.22.1 directly (velocities of p/mf/f, equalized
defaults, hairpin ramps and departures, staccato/accent/marcato/staccatissimo,
grace cut at 340 ticks) and by the fixtures: onsets and pitches 7,998/7,998,
note-offs 7,995 (the 3 left: `tieWaitForNote` in the LilyPond reader).
Velocity parity 4,319/7,998: LilyPond ignores dynamics written in another
voice or a `Dynamics` context (and example2's `\midi` removes
`Dynamic_performer`); lytk plays them.

Getting there fixed three LilyPond-reader bugs the parity test exposed: a
chord's `~` tied only its first note; post-events inside a chord (`<dis-4-!>`)
were dropped; a plain-pitch variable used inside `\relative` was read in
absolute mode (chopin_n's cadenza an octave low). The last needed an exact
`relative_depth` counter — `in_relative` is left set after some `\relative`
forms, and re-reading variables on it broke example2.

Baselines: ABC writer 139/158 pitches, 138/158 notes, 6,702 misread; reader
3/4. MIDI parity 7,998 / 7,995 / 4,319; corpus 113/142 (planned drop, see the
roadmap); `lilypond` oracle 6,371 / 6,199 / 5,229. Tests 1,032 Rust + 184
Python.

Next: phase L (one bar-splitter), then A2–A4, C, D.

## 2026-09-25 — Epic I, phase 0: measure MIDI and ABC against the truth

The changelog is now a standard one (Keep a Changelog: `[Unreleased]`,
`[0.1.0] - 2026-09-25`); these notes moved here unchanged.

Every ABC and MIDI check so far compared lytk's reader with lytk's writer, so
a mistake the two share never showed. Phase 0 adds checks against independent
sources; nothing in `src/` changed.

- **`tests/common/abc_oracle.rs`** — a small ABC 2.1 player written from the
  standard: key signatures with modes, `exp` and explicit accidentals;
  bar-scoped accidentals under both `%%propagate-accidentals` rules (`octave`,
  what abcm2ps/abc2svg do, and `pitch`, the ABC 2.1 text's default); lengths,
  broken rhythm, tuplets (compound-meter `(5`), chords with inner lengths,
  ties, grace notes, `Z`, voices, repeats and endings unfolded, first tune
  only. Its own tests check it against hand-worked examples.
- **`tests/abc_standard.rs`** — writer board: every MusicXML fixture and the
  LilyPond pieces → ABC → the oracle under both rules, compared with the
  source notes. Reader board: the ABC fixtures read by lytk vs the oracle.
- **`tests/midi_truth.rs`** — source truth (`from_midi(x.midi)` vs
  `from_lilypond(x.ly)` for the five LilyPond renders: onsets, durations,
  time/key signatures at their positions, bar structure); LilyPond parity (our
  `ly → MIDI` vs LilyPond's, note by note); 15 synthetic SMF cases built with
  `tests/common/smf.rs` (legato, detached, triplets, 5- and 7-tuplets, pickup,
  tie over the bar line, meter change, dotted rhythm, spread chord, two voices
  on a track, two-track piano, drums, humanised ±10/±20 ticks) — MuseScore's
  import cases rebuilt; the MusicXML corpus → MIDI → IR; and notation quality
  (rests, odd durations, voices a bar, equal bar counts).
- **Bar structure on every `fidelity.rs` board** (`common::bar_lengths`:
  score-wide bar count and lengths). Note signatures merge ties, so a note in
  the wrong bar was invisible. LY keeps 26/35, XML→ABC 119/152, XML→KRN
  119/152.
- **`tests/lilypond_oracle.rs`** (ignored; CI job `lilypond-oracle` installs
  LilyPond) — each fixture written as LilyPond by lytk, compiled to MIDI by
  `lilypond`, compared with lytk's own MIDI of the same score. LilyPond 2.22.1
  (local) and 2.24.4 (which rendered the fixture MIDIs) give identical note
  events on chopin_n, example and pedal, so the older binary is a valid
  oracle. It found LilyPond-writer bugs: `\time 3+2/8` (additive meters;
  11c–11f), invalid durations in chopin_n and 75a, and three grace-note
  fixtures (24a, 24e, 61f) that produce no MIDI.
- **Benchmarks** `midi/*` and `abc/*` (chopin_n): `from_midi` 8.5 ms,
  `to_midi` 2.4 ms, `to_abc` 1.5 ms, `from_abc` 0.35 ms.

Baselines (all may only rise, except misread notes and the quality counts):
ABC writer 121/158 right pitches, 119/158 right notes, 7,285/20,809 notes
misread; ABC reader 2/4. MIDI source truth 6,116/8,120 onsets, 5,511 with
duration, time sigs 15/18, keys 5/7, bars 0/5; parity 4,717/7,998 onsets,
4,140 with offsets, 49 with velocity; synthetic 7/15 notes, 9/15 bars;
corpus 121/142 notes, 88/142 bars; quality 2,504 rests, max 5 voices a bar.
LilyPond oracle: 139/148 compile, 5,939/9,401 onsets, 5,482 with offsets.

Next: phase A1 (ABC pitches, reader and writer together).

## 2026-09-24 — One command line, in Python

There were two `lytk` commands: the Rust binary (13 subcommands) and the one
`pip install` put on PATH, a four-command Python subset. The Rust one is gone
and the Python one does everything it did. It's a Typer app now, in
`src/lytk/cli.py`.

- **Commands:** `convert`, `transpose` (`-s`, `--interval`, `--to-key`),
  `invert`, `retrograde`, `change-language`, `abs2rel`, `rel2abs`, `info`
  (`--json`), `positions`, `bundle`, `diff`, `batch` and `flatten`. They keep
  the Rust behaviour:
  - `-` for stdin/stdout, with `--from`/`--format`;
  - the first movement of a multi-`\score` file at the requested path;
  - LilyPond→LilyPond through the Music tree;
  - parallel folder conversion and batch jobs, where a failing file fails
    alone and the exit status is non-zero;
  - `diff` exits 1 when the scores differ.
- **Checked against the Rust binary** on 105 fixtures: `info` (text and JSON)
  is identical everywhere. `positions` differs only where there are grace
  notes. The Rust version added a grace note's written duration to its bar's
  length; grace notes take no time, so the Python version leaves them out.
- **Bindings added for it:** `from_lilypond_movements(path)`,
  `to_lilypond(..., relative=True/False)`, `to_mxl_bytes(score)`,
  `Score.lyricist` and `Part.midi_instrument`, with type stubs.
- **Messages:** a missing input now says `error: no such file: PATH`. Before,
  the text was `I/O error: No such file or directory (os error 2)`, with no
  path.
- **Removed:** `src/main.rs`, the `[[bin]]` target, `clap` and `anyhow`
  (`rayon` remains only as a dependency of `midly`). The 48 Rust CLI tests are
  now Python tests (`tests/test_cli.py`, 66 cases, in-process through Typer's
  `CliRunner` plus two through the installed command); `assert_cmd` and
  `predicates` are gone.
- **Docs:** `docs/cli.md` was rewritten as the reference for all 13 commands;
  it had covered 4 and described multi-movement output wrongly. Typer is a
  new runtime dependency.

998 Rust + 184 Python tests pass.

## 2026-09-24 — Positioned LilyPond reader, multi-staff repeats, `français`, MIT

The pre-release items: the bar-splitter refactor (Epic H), multi-staff repeat
output, the `français` pitch language, and relicensing. **1046 Rust + 141
Python tests, 0 failures**; clippy clean on 1.90 and 1.98.

### The LilyPond reader no longer builds measures while it walks

The old reader split bars as it went, using whatever time signature happened to
be active (a variable was pre-parsed at the default 4/4, before `\global` set
the real meter), then reconciled voices, staves and variables **by measure
index**, patching the results with resplit/sync passes. The new reader:

- places every note at its absolute onset in a voice *lane*, and every
  `\time`, `\key`, `\clef`, direction, barline, chord name, figure, `\partial`
  and `\cadenzaOn/Off` as an event at a position (`ly_to_ir/timeline.rs`);
- overlays simultaneous music by position: each branch of `<< … \\ … >>` or
  `<< {…} {…} >>`, each staff of a PianoStaff, and each parallel variable starts
  where its block starts. A run that would overlap music already in its lane
  moves to the next free lane;
- splices a variable (a timeline positioned from 0) in where it is used;
- cuts bars **once**, at score assembly, on a score-wide grid. This is
  LilyPond's model, where `Timing` lives in the Score: bar lines fall on the
  meter grid (anchored at the start, `\partial` and every `\time`), an explicit
  barline adds a boundary without moving the grid, a cadenza span is one free
  bar, and `|` is only a check.

`merge.rs` went from 1,796 to ~250 lines; `merge_voice_measure_streams`,
`merge_simultaneous_block`, the spacer merges, `resplit_*`,
`synchronize_time_signatures`, `unify_staff_time_signatures`,
`collapse_cadenza_runs` and `merge_leading_attribute_measures` are gone.

**Checked against 319 inputs** (the 35 `.ly` fixtures plus the 142-file MusicXML
corpus written out through both LilyPond writers), comparing structure and
(onset, duration, pitch) before and after, file by file. Every change was
reviewed; the ones that alter what a score *means* were all fixes:

- keys, clefs, tempo marks and line/page breaks written at a bar line landed on
  the bar **before** it (the old reader closed a full bar only when the next
  note arrived);
- a repeat starting after a full bar began one bar early, so that bar was
  repeated as well;
- in a piano score, music after a `<< … \\ … >>` bar lost its staff and slid
  into an extra bar; volta endings were doubled a bar apart (`repeats.ly`);
- `<< {…} {…} >>` branches of very different lengths were played one after the
  other (a length-ratio heuristic); `\partCombine`-style input doubled its bars;
- `\context Staff` inside a staff created a second, empty staff;
- a `\new Voice \var` body was dropped (`cue-clef-begin-of-score.ly` read 0
  notes);
- `\addlyrics` at top level (how the Music-path writer emits lyrics) was parsed
  as music: words like "a", "es", "f" became notes;
- chord names from `\context ChordNames` and figures in `\figures` variables
  were lost in some layouts;
- pedal marks from a `\new Dynamics` lane landed a bar off (`pedal.ly`);
- chopin's coda bar was over-full (23/16 against 15/8) followed by an empty bar.

Bars that don't fill their meter fell from 260 to 233 (30 → 17 files); the rest
are genuine: incomplete source bars, and `\set Score.measureLength`.

Speed is at parity: repeats.ly 19 ms (was 20), chopin 17 ms (18), pedal 13 ms
(12), the 556-bar six-part fixture 35 ms (30), release build. A first version
was up to 9× slower on the large file because every run scanned its whole lane
for overlaps; lanes never overlap, so only the run's own span needs checking.

Tests: 10 reader regressions (each fails on the old reader), the EHT5 bar
`piano_fixtures_staves_stay_in_step` (every staff the same length, every bar
filled alike, on chopin/pedal/repeats), timeline unit tests.

### Multi-staff repeats (and voices) through the Music path

`lift_to_music` had a separate routine for multi-staff parts that skipped the
repeat reconstruction and appended a staff's voices one after the other. So
LY→LY on any piano score lost `\repeat volta`/`\alternative` and doubled the
length of every two-voice bar. `lytk diff` and the fidelity board didn't notice,
because they compare note counts and pitches. The lift now runs the single-staff
routine per staff, and the LilyPond writer separates voices in a staff with
`\\` (without it both streams share one voice and re-read wrongly).

Fidelity board: LY onset 27 → 28, `**kern` 131/129 → 132/130. **XML→ABC pitch
and onset went down by one (124/122 → 123/121)**, the first lowered baseline:
`71d-ChordsFrets-Multistaff` only passed because the old lift turned a one-bar,
two-voice score into two bars, which the ABC writer (one stream per staff) then
kept whole. Documented in `tests/fidelity.rs`.

### Pitch languages

- **`français`** added (`do ré mi …`, `re` accepted for `ré`, `x` for
  double-sharp). The reader used to treat `\language "français"` as Dutch.
- Every language checked against LilyPond's `scm/define-note-names.scm`, both
  ways. **The writer produced names LilyPond rejects**: German/Finnish E-flat
  `ees` and A-flat `aes` (`es`, `as`), Swedish `eess`/`aess` (`ess`, `ass`),
  Norwegian B double-flat `heses` (`bess`). Catalan was using the Italian
  quarter-tone suffixes (`sb` for `qb`). Written names are now LilyPond's own;
  Spanish and Flemish gained quarter tones; all 910 LilyPond spellings,
  including English `c-sharp` and the Norwegian `is`/`es` forms, now read back.
  Dutch output is unchanged.

### Licence and packaging

- **Relicensed from GPL-2.0-only to MIT** (LICENSE, Cargo/pyproject metadata,
  CONTRIBUTING). All contributors and every runtime dependency (all
  MIT/Apache/BSD/Unlicense) allow it; no GPL code was copied (the pitch tables
  are LilyPond's note names, re-attributed in `language.rs`).
- `tests/fixtures/README.md` records the fixtures' own terms (Mutopia CC BY-SA,
  a CC BY-NC-ND score, LilyPond's GPL regression tests, …).
- **The sdist no longer ships `tests/`, `.github/` or `CLAUDE.md`**: it was
  about to publish those third-party scores to PyPI under an MIT label.
  Verified the trimmed sdist builds and imports in a clean venv.
- README rewritten as a project presentation; the reference list became a short
  acknowledgement. It had `lytk batch in_dir/ …`, which the pip-installed CLI
  doesn't have; the batch example now uses `lytk convert dir/ -o out/ -j N`.

### Upstream issues seen, not fixed here

The snapshot review also showed writer-side losses: the Music-path LilyPond
writer drops tuplets that have no `Music::Tuplet` wrapper (`23f`), writes no
`\time` when the MusicXML has none (`42b`), and got a pickup length wrong
(`\partial 4` for three beats, `21e`); `\grace \parenthesize` isn't read as a
grace (`tablature-grace-notes.ly`).

## 2026-09-24 — 0.1.0 preview release prep

The first public release ships as **0.1.0**, a preview before the remaining
pre-1.0 epics (P3–P9). **1025 Rust + 141 Python tests, 0 failures**; clippy clean
on both 1.90 and the 1.98 stable CI runs.

### CI was red on master since 2026-06-18

Five consecutive pushes failed, and nothing had been done about it. There were
three independent causes:

- **Clippy 1.98 `question_mark`** in `mxml_to_ir::parse_defaults`: the lint is new
  on stable, so the code only started failing when the toolchain moved on. It now
  uses `?`. Clippy stopped at this first lib error, so the bin and test targets had
  never been linted on 1.98; a full `--all-targets` run on 1.98 is now clean.
- **Two Windows-only CLI test failures** (`batch_jobs_runs`,
  `batch_partial_failure_exits_nonzero_and_reports`). The tests built the
  batch-job JSON with `format!` + `Path::display()`, and on Windows the
  backslashes became invalid JSON escapes. The code under test was fine; the
  tests now build the spec with `serde_json::json!`.
- **`frechet_music_distance` crashed on SciPy ≥ 1.18**, which removed the `disp`
  keyword from `scipy.linalg.sqrtm`. This one **affected users**, not just the
  tests (`TypeError` with any current SciPy). The call is now plain
  `sqrtm(A)`. Verified to give identical results on SciPy 1.10.1, 1.17.1 and
  1.18.1.

### Release

- Version `1.0.0` → **`0.1.0`** (Cargo + pyproject); classifier
  `5 - Production/Stable` → `4 - Beta`.
- `release.yml` has never run. Its x86_64 macOS wheel job targeted `macos-13`,
  which GitHub retired in December 2025, so the first tag would have failed.
  Moved to `macos-15-intel` (supported until Aug 2027).
- README: a preview note (the API may change before 1.0, e.g. notation names →
  enums), and the not-yet-implemented / known-limitations lists completed
  (tablature, percussion, MIDI reconstruction, custom key signatures, `français`,
  ABC/kern inner polyphony).
- Roadmap: 0.1.0 status, T12.1 marked done (the fidelity scoreboard already
  gates CI), and the stale "Humdrum deferred past v1" entries corrected.

### To tag (manual)

1. Create the `pypi` environment in the GitHub repo settings.
2. Register a pending Trusted Publisher on pypi.org: project `lytk`, repo
   `CSCPadova/lytk`, workflow `release.yml`, environment `pypi`. The name `lytk`
   is still free on PyPI.
3. Dry-run `release.yml` with `workflow_dispatch` (builds only), then install a
   wheel in a clean venv and smoke-test it.
4. Make the repo public, then push `v0.1.0`.

### Next

P5 (enum notation typing) first, because it is the only epic that breaks the
Python API and that is cheapest to do on 0.x. Then P3 → P4 → P6 → P8 → P9.

## 2026-09-20 — Conversion/augmentation audit + DLPack

A full audit of every conversion the library advertises (all 6×6 format pairs,
driven through the CLI with `lytk diff` as the oracle) and every augmentation,
plus the DLPack question. **1025 Rust + 141 Python tests, 0 failures**; clippy
clean.

### Conversion bugs found and fixed

The three defects below were all **silent** — nothing errored, note counts often
stayed plausible, and no test covered the path.

- **ABC dropped tuplets in both directions.** The writer flattened
  `Music::Tuplet` away and printed the *sounding* duration as a raw fraction
  (`c4/3`); the reader's token loop sent `(` to the catch-all `_ => i += 1`, so
  `(3cde` was read as four plain notes with **wrong durations** and no error.
  The writer now emits `(p:q:r` (one group per `p` notes, so a run never crosses
  a bar or a wrapped line) and prints the notated duration; the reader parses
  `(p`, `(p:q` and `(p:q:r` with the ABC default ratios and stamps the ratio onto
  both the `Music::Tuplet` wrapper and the note durations.
- **ABC emitted almost no bar lines.** The IR only stores *explicit* barlines
  (`||`, `|.`, repeats), so a 28-measure MusicXML score came out with **one** `|`
  and a MIDI import with **zero** — one giant ABC measure that any external ABC
  tool renders wrong. lytk's own readback hid it by re-barring from the meter.
  `emit_body` now tracks the running meter and closes each bar, wrapping the body
  every 4 bars (ABC convention).
- **Humdrum silently dropped grace notes.** `ir_to_humdrum` collected a measure
  into `BTreeMap<Frac, String>` keyed by onset; a grace note has zero duration,
  so it shared an onset with the note it decorates and `insert` **overwrote** it.
  `24a-GraceNotes` went 28 → 14 notes. The map is now `BTreeMap<Frac, Vec<String>>`
  and each grace gets its own kern data record (`.` in the other spines), bottom-
  aligned so the metrical event still shares one row across spines. Round-trips
  28 → 28.
- **ABC had no grace notes at all** — the writer ignored `Music::Grace`, the
  reader skipped `{…}`. Both sides implemented (`{ab}`, `{/a}`), graces carry no
  metrical time.

### Fidelity gate extended to the cross-format directions

The scoreboard measured `ABC → IR → ABC` over the four hand-written ABC fixtures
and **nothing at all for Humdrum** — a vacuous gate: those tunes are written in
the formats' own narrow idiom and never exercise what a real score throws at
those writers. Added two boards over the full 152-fixture MusicXML corpus:

| Direction | note-count | pitch | onset+dur |
|---|---|---|---|
| XML → IR → ABC → IR | 124/152 | 124/152 | 122/152 |
| XML → IR → KRN → IR | 131/152 | 129/152 | 130/152 |

(from 119/119/117 and 126/124/124 before the grace fixes), committed as
non-decreasing baselines. The remaining drift is understood, not mysterious:
un-notatable durations (a 31/8-bar note has no single spelling, so the Layer-1
lowering splits it into tied notes) and inner polyphony (both writers emit one
stream per staff). Also added `tests/humdrum_roundtrip.rs` — `.krn` previously
had no round-trip file of its own — and 7 ABC regression tests.

### DLPack

**Already supported, transitively — no dependency needed.** Every representation
is returned by `into_pyarray_bound` as a real NumPy array, and NumPy implements
`__dlpack__`/`__dlpack_device__`, so `torch.from_dlpack(lytk.to_piano_roll(doc))`
shares the buffer today (verified: writing through the DLPack view mutates the
original, device reports `kDLCPU`). Adding a Rust `dlpack` crate and hand-rolling
a `PyCapsule` would buy nothing. What was actually missing:

- the `numpy>=1.21` floor sat below the protocol (`__dlpack__` landed in 1.22,
  `np.from_dlpack` in 1.23) — bumped to `numpy>=1.23`;
- no test pinned the guarantee — added two in `tests/test_representations.py`;
- it was undocumented — now in the README.

### Verified, no change needed

- **All 36 format pairs convert** (ly · xml · mxl · mid · abc · krn, every
  direction) without error.
- **Augmentations are semantically correct**, not just involutive: `transpose`
  shifts every pitch exactly and keeps onsets; `--interval M3` == +4 semitones;
  `--to-key D` applies one uniform shift; `invert` keeps every pitch *sum*
  constant (a true mirror); `retrograde` exactly reverses the pitch order; all
  three preserve the duration multiset; transpose ∘ transpose⁻¹, invert², and
  retrograde² are identities.
- **All three ML representations are exact inverses** (`to_*` → `from_*` → `to_*`
  is bit-identical for note-array, event-sequence and piano-roll).

### Documentation drift corrected

`docs/import-export.md` still listed Humdrum as *"planned — not yet implemented"*
two commits after it shipped; it now has a full import/export table. The CLI's
`convert` help omitted Humdrum. The `Duration` doc comment had `tuplet_normal`
and `tuplet_actual` swapped in its example (the code follows MusicXML: actual=3,
normal=2 for a triplet).

### Known gap, not fixed

`français` is absent from `PitchLanguage` (11 languages, LilyPond ships 12). The
README's "all 11 languages" is self-consistent, so no promise is broken, but a
French LilyPond source is rejected. Not added here: the reference projects the
pitch tables were ported from are not present in this checkout, and guessing the
accidental suffixes would risk silently mis-spelling pitches.

## 2026-09-20 — PyPI release preparation + DL data loaders

lytk ships as a **Python package only**; the Rust crate is the implementation,
not a published artifact. **1014 Rust + 150 Python tests, 0 failures** (torch and
TensorFlow both installed, so the framework adapters actually run); clippy clean.

### Deep-learning integration

- **Padded data loaders — `to_pytorch_dataloader()` / `to_tensorflow_dataloader()`.**
  Previously `to_pytorch_dataset()` was the end of the road: every representation
  is ragged along its first axis (note arrays `(n_notes, 4)`, event sequences
  `(n_events,)`, piano rolls `(n_frames, 128)`) and no two scores agree, so the
  obvious next line — `DataLoader(ds, batch_size=8)` — died with *"stack expects
  each tensor to be equal size, but got [947] at entry 0 and [915] at entry 1"*.
  Both loaders now pad the batch and return `(padded, lengths)`. The lengths are
  explicit rather than inferred from the padding, because the pad value is not
  reserved: `0` is a legitimate event code, pitch and velocity, so trailing zeros
  are ambiguous. Verified on all three representations, that padded content
  matches the unbatched items exactly, and that the torch and TensorFlow loaders
  produce byte-identical batches.
- **`pad_collate` is exported** for use as a `collate_fn` with a hand-rolled
  `DataLoader`. `to_pytorch_dataloader` forwards `**kwargs` to the `DataLoader`
  (`num_workers`, `pin_memory`, `drop_last`, …) with converter arguments in
  `representation_kwargs`.
- **Fixed: a TensorFlow-only dtype bug.** `pad_value` defaults to `0.0`, and every
  representation is an integer dtype, so `padded_batch` raised *"Cannot convert
  0.0 to EagerTensor of dtype int64"* — torch silently casts, TensorFlow does not.
  The pad scalar is now cast through numpy. This class of bug could not have been
  caught before: CI installed torch but never TensorFlow, so **every** tf test
  silently skipped. CI now installs `tensorflow-cpu`.
- **Fixed: `FolderDataset` could not see ABC or `**kern` files.** The CLI has read
  both for some time, but `SUPPORTED_EXTENSIONS` in `datasets/base.py` listed only
  LilyPond/MusicXML/MIDI, so a dataset over an ABC or kern corpus — including the
  1328-file music21 kern corpus this project validates against — silently
  discovered *zero* files and reported `len(ds) == 0` rather than an error.
  `.abc`, `.krn` and `.kern` now load, and `test_extensions_match_the_cli` asserts
  the CLI and dataset format lists agree so they cannot drift apart again.
- **Install API**: `torch>=2.0` / `tensorflow>=2.12` / `eval` extras gained
  version floors, plus a new `all` extra — `pip install "lytk[torch]"`,
  `"lytk[tensorflow]"`, `"lytk[eval]"`, `"lytk[all]"`. Both frameworks stay
  lazily imported, so `import lytk` needs neither.

### Release readiness

- **Licensing gap closed (MIT compliance).** `src/tree-sitter/` vendors the
  generated tree-sitter-lilypond parser (~1.1 MB of `parser.c` and friends) and
  was shipping inside the wheel with no licence text or attribution — MIT requires
  the notice to travel with the code. Added the verbatim upstream notice at
  `src/tree-sitter/LICENSE` (© Nathan Whetsell) plus a provenance `README.md`, and
  listed it in `license-files`, so the wheel and sdist now carry it
  (`dist-info/licenses/src/tree-sitter/LICENSE`).
- **4 real clippy findings fixed.** The crate-level
  `#![allow(clippy::useless_conversion)]` existed only for pyo3's macro expansion
  but silenced the whole crate; scoping it to `mod python` exposed four genuine
  `useless_conversion` hits on `ts.beats_fraction().into()` in
  `ly_to_ir/chord_mode.rs` and `ly_to_ir/figured_bass.rs`. The bindings also moved
  out of `src/lib.rs` (1002 lines → a 52-line root) into `src/python.rs`.
- **Fixed a latent release-blocking bug**: the `test` gate in `release.yml` ran
  `maturin develop` without the `pip install --upgrade pip` that the CI job
  documents as required for PEP 735 dependency-groups, so a tagged release would
  have failed before publishing anything.
- **`rust-version = "1.85"`** declared (clap 4.6 is the floor) with a CI job
  pinned to exactly that toolchain — it matters because the sdist is compiled on
  the user's own machine.
- **README/docs corrected for a public audience**: the reference table pointed at
  a dozen vendored directories absent from the repo (replaced with an
  acknowledgements list); Humdrum was still listed as unimplemented; test counts
  were ~140 commits stale; `ruff` was documented but configured nowhere. Added
  PyPI/Python/CI/licence badges, the extras matrix, a data-loader section,
  `CONTRIBUTING.md` and `SECURITY.md` (parser threat model: untrusted input files,
  `\include` following, MXL decompression caps). All three README Python examples
  were executed verbatim as a check.
- **Verified the artifacts, not just the build**: the wheel contains
  `lytk/_core.abi3.so` and both licences, and the sdist was installed from source
  into a clean venv (`--no-binary lytk`) where parsing, transposing,
  note-array/piano-roll encoding, the `lytk` console script and CLI conversion all
  work.

### Still the maintainer's call
- Version stays **1.0.0** and no tag was pushed.
- PyPI Trusted Publishing must be configured for the repo before a `v*` tag will
  publish.
- `GPL-2.0-only` is restrictive for a library (it prevents use from non-GPL
  projects). `Cargo.toml` and `pyproject.toml` agree, so only the intent needs
  confirming — note Epic G's EGT4 row describes it as `GPL-2.0-or-later`, which
  never matched the manifests.

## 2026-07-10 — Humdrum (`**kern`) format support

New adapter pair `humdrum_to_ir` / `ir_to_humdrum` (Layer-1 Music tree, same
shape as the ABC adapter), wired into every surface. **1014 Rust + 135 Python
tests, 0 failures**; clippy clean.

- **Parser**: kern pitches (letter runs, `#`/`-`/`n`), recip durations (dots,
  non-power-of-two recips decomposed into base + tuplet ratio, rational `N%M`),
  rests, chords, ties (`[` `_` `]`), slurs, grace notes (`q`/`Q`), fermatas,
  barlines incl. repeats, tandem interpretations (`*clef…`, `*k[…]`, `*X:`
  mode, `*M`, `*MM`, `*I"`), `!!!COM`/`!!!OTL` metadata, Latin-1 fallback for
  old corpora. Spines map to parts (reversed: kern is low→high). Anacrusis
  detected from a short pre-barline lead-in → `metadata.partial_duration`.
  Spine rearrangement (`*^`/`*v`/`*x`) is a clear error — no silent loss.
  Non-kern spines (`**dynam`, `**text`) are skipped.
- **Emitter**: one spine per (part, voice), time slices aligned with `.`
  nulls, numbered barlines, headers/trailer, ties/slurs/graces, rational
  recips for irregular durations.
- **Lower-layer fix**: `lower_to_score` now honours
  `metadata.partial_duration` — the first measure ends at the pickup length
  and is marked implicit (previously the anacrusis shifted the whole bar
  grid, tie-splitting notes; this also benefits future Layer-1 producers).
- **Surfaces**: CLI `convert`/`transpose`/… accept and emit `.krn`/`.kern`
  (`--format krn`), batch mode walks kern files; Python `from_humdrum`,
  `from_humdrum_string`, `to_humdrum` (+ stubs, `lytk.cli`).
- **Verification**: the full music21 kern corpus (1328 files: chorales,
  Chopin, Palestrina, …) — **1325 convert + round-trip cleanly** (≤5% note
  drift tolerance), 2 files rejected for spine ops, 1 known divergence
  (Missa_Sine_nomine Kyrie, +5.8% from irregular mensural barring). Proptest
  fuzz net extended (arbitrary text + kern-shaped soup).


## 2026-07-10 — Review fixes R8–R10: MXL output, Layer-1 Python transforms, GIL release

Third fix wave from the review backlog. **1000 Rust + 134 Python tests, 0
failures**; clippy clean.

- **R8 — compressed MXL is a real output everywhere**: new
  `IrToMxmlAdapter::convert_mxl_bytes` zips the *decoded* XML (microtones
  intact — the direct-`.mxl` ceiling from the R7 note is gone) with a proper
  `META-INF/container.xml`. Wired into: CLI (`convert x.ly -o y.mxl`,
  `--format mxl`), batch jobs (`"format": "mxl"` no longer writes plain XML
  into a `.mxl` name), Python (`to_musicxml(score, "out.mxl")` writes
  compressed; `lytk.cli` accepts `.mxl` outputs).
- **R9 — Layer-1 transforms are first-class on every surface**:
  - Python: `transpose`/`transpose_interval`/`invert`/`retrograde`/
    `change_language` now accept a `Score` *or* a `MusicDocument` and return
    the same type — augmentation pipelines stay on the Music tree with no
    lossy Score round-trip. New `transpose_to_key(music, "Bb")` binding
    (Score and MusicDocument; new `transpose_to_key_music` in Rust). Stubs
    updated with a `TypeVar`.
  - CLI: LY→LY `transpose`/`invert`/`retrograde`/`change-language` now go
    through the Music tree like `convert` — output keeps the document's own
    context structure instead of flattened `pB = { … }` variables.
  - `parse_tonic` moved to `ir::pitch` (shared by CLI and bindings).
- **R10 — perf**: PyO3 bindings release the GIL around parse/convert/transform
  calls (`py.allow_threads`) — Python threads can now overlap conversions;
  dropped the borrow-appeasing deep clone in `resplit_measures_to_match`
  call site; event-sequence decoding uses a `VecDeque` FIFO instead of
  `Vec::remove(0)`. Deferred: `resolve_variable`/merge.rs clone reduction and
  `ir_to_mxml` emission cost (architectural; benchmark first).


## 2026-07-10 — Review fixes R4–R7: retrograde, MIDI pairing, output contract, ingestion gaps

Second fix wave from the 2026-07-10 review backlog, all TDD with corpus
verification. Round-trip scores vs the audit baseline: `tests/fixtures/xml`
**131/142 → 142/142**, acid corpus **143/159 → 158/159** (only
45i-Repeats-Nested remains, off by one note), LilyPond fixtures **31/35 →
34/35** (only pedal.ly's known ~0.5% tie drift). MIDI fidelity gate raised
3/3/2 → 4/4/3. Full suite: **998 Rust tests, 0 failures**; clippy clean.

- **R4 — retrograde is structurally sound** (`transforms/retrograde.rs`):
  positional properties (attributes, barlines, numbering) stay on their
  measure shells — the reversed score declares key/meter up front; only
  musical content travels. Tie/slur/tuplet Start↔Stop pairing is swapped so
  every pair still opens before it closes; grace runs are re-anchored before
  their principal (both layers, `Music::Grace` included); Music-layer
  leading attribute events (`\key`/`\time`/clef/tempo) no longer migrate to
  the end. Still self-inverse. 7 new tests. Known ceiling: content swapped
  across unequal-length measures under mid-piece meter changes; in-measure
  direction offsets keep forward time.
- **R5 — MIDI unison collision** (`midi_to_ir.rs`, `ir_to_midi.rs`): the
  reader now keeps a FIFO of open notes per (key, channel) instead of a
  single slot — overlapping same-pitch notes across voices no longer vanish
  (`<< { c'1 } \\ { c'2 c'2 } >>` keeps 3 notes; piano fixtures had lost up
  to 98 sounding notes). The writer orders note-offs before note-ons at equal
  ticks for other consumers. Grace-note timing was already fixed in Wave 1;
  the residual note-count growth on re-import (grace → real note) is inherent
  to MIDI. Fidelity baselines raised to lock the gain.
- **R6 — multi-`\score` output contract** (`main.rs`): the first movement now
  lands at the requested path (pipelines read what they asked for), movements
  2+ at `_02`/`_03` siblings, with a stderr note. Fixed the example2 /
  key-signature-left-edge round-trip failures.
- **R7 — MusicXML ingestion gaps** (all worked around the `musicxml` crate's
  strictness in the raw-XML pre-pass, `adapters/mod.rs`):
  - *Microtones*: the crate types `<alter>` as i16, silently dropping any
    note with a fractional alter (01d/01f lost 100%/75%). Fractional alters
    are now bridged as encoded integers (`0.5 → 1050`) past the crate and
    decoded to exact `Ratio` alters; symmetric on emission, so
    `<alter>0.5</alter>` round-trips and `.ly` gets real quarter-tone names
    (`cih`). Ceiling: direct compressed-`.mxl` writes keep the encoded form.
  - *Orphan/id-less parts*: `<part>` elements missing from `<part-list>` (or
    with no id — the crate requires one; a sentinel id is injected) are kept
    in document order with distinct ids instead of dropped (41g/41h).
  - *Single-quoted attributes*: the crate's tokenizer drops notes carrying
    `dynamics='68'` / `beam number='1'` style attributes (Sibelius exports,
    99a lost 6/6). A tag-aware normalizer rewrites attribute quotes without
    touching text content.
  - *`<words>` quoting*: direction text, `\mark`, and `\tempo` strings now
    go through `escape_ly_string` — a quote in `<words>` no longer emits an
    unterminated LilyPond string (31a lost 57/57).


## 2026-07-10 — Review fixes R1–R3: repeats round-trip, rest-only parts, transpose spelling

The three top items from the 2026-07-10 review backlog, all TDD (failing test
first) with empirical corpus verification. Acid-corpus round-trip: **143/159 →
153/159**; `tests/fixtures/xml`: **131/143 → 137/143**; LilyPond fixtures:
**31/35 → 32/35** (repeats.ly went from 2030 → 0 notes to 2030 → 2030 exact).
Full suite: **985 Rust tests, 0 failures**; clippy clean.

- **R1 — `\repeat`/`\alternative` round-trip** (two coordinated fixes):
  - *Producer* (`ly_to_ir/modifiers.rs`): the backward repeat now lands on the
    right barline of every alternative except the last (MusicXML-correct:
    `<ending type="stop"/>` + `<repeat direction="backward"/>` together),
    instead of on a spurious empty measure after the alternatives.
  - *Emitter* (`ir_to_ly/emit.rs`): tracks `\alternative`/ending state
    explicitly — closes the block by lookahead (not on ending‑1's backward
    repeat, which is implicit in LilyPond), retro-wraps `\repeat volta N {`
    when endings appear with no forward repeat (acid 45b: repeat from score
    start), supports multi-measure endings, `discontinue` stops, and the
    redundant per-measure ending markers that merged multi-voice piano parts
    carry. Tests: `repeat_alternative_roundtrip` (3 cases incl. the 45b
    fixture).
- **R2 — rest-only parts no longer deleted** (`ly_to_ir/merge.rs`):
  `part_is_dynamics_only` now requires the part to be all spacers *or* to
  carry directions; a part of real rests with no directions is a resting
  instrument, not a Dynamics lane. Acid tests 41b/41f/41g‑NestingOrder/43g
  (previously 100% content loss) all round-trip exactly. Tests:
  `rest_only_parts` (2 cases).
- **R3 — transpose is now key-aware** (`transforms/transpose.rs`):
  - Chromatic mode respells results into the *target* key via the previously
    unused `pitch::respell()` — C major +3 now yields `\key ees` with
    `ees g bes`, not `dis/ais` under an E-flat signature. Threads the current
    (transposed) key through measures (Score) and the Music tree (branch-local
    across `Simultaneous`); microtonal pitches are exempt from respelling.
  - Diatonic mode derives the key signature from the interval's
    line-of-fifths delta (`7·semitones − 12·steps`): `--interval d5` from C
    now gives G-flat (6♭), `A4` gives F-sharp (6♯); ±12-fifths results
    normalize enharmonically. `--to-key` inherits the fix.
  - Chord symbols (`Harmony` root + bass) transpose with the notes, in both
    modes and both layers (`Music::Harmony` included).
  - Tests: `spelling_tests` (4 cases). CLI verified end-to-end.
- Remaining known ly-fixture failures are the R6 multi-`\score` output-path
  contract (example2, key-signature-left-edge) and pedal.ly's small +8-note
  drift; remaining corpus failures are R7 ingestion gaps (microtone alters,
  orphan/id-less parts, 31a `<words>` quote escaping, 99a) and a 1-note drift
  on 45i-Repeats-Nested. R4 (retrograde) and R5 (MIDI) untouched.


## 2026-07-10 — Full-codebase review: panic fixes, lint zero, doc corrections

A multi-agent audit (coherence, code quality, performance, transform semantics,
Python surface + empirical round-trip testing of every fixture and the 159-file
LilyPond MusicXML acid corpus). Fixes landed in this pass:

- **Trust-boundary panic fixes** (malformed input files could abort the process,
  reproduced via CLI; all now degrade gracefully, with regression tests):
  - MusicXML `<actual-notes>0</actual-notes>` (or 256, wrapping through `as u8`)
    panicked in `Frac::new` — invalid tuplet ratios are now ignored
    (`src/adapters/mxml_to_ir/note.rs`).
  - MusicXML `<divisions>65536</divisions>` truncated through `as u16` to 0 and
    panicked; ≥65536 silently corrupted durations — now clamped to 1..=65535
    (`src/adapters/mxml_to_ir/part.rs`).
  - LilyPond `c4*1/0` duration scale panicked — zero denominators now ignored
    (`src/adapters/ly_to_ir/consume.rs`).
  - ABC duration digit-runs overflowed i64 (panic in debug, wrap in release) and
    80 slashes overflowed the shift — now saturating + capped
    (`src/adapters/abc_to_ir.rs`).
  - The mxml panic firewall (`catch_read`) now also wraps `convert_mxml_score`,
    so conversion panics surface as `AdapterError::Parse` at the PyO3 boundary.
- **Lint zero:** fixed all 7 compiler warnings (dead test code, unused imports)
  and all 26 clippy warnings (test-only); `cargo clippy --all-targets` is clean.
- **Doc corrections:** CLAUDE.md no longer claims Python is "not yet fully
  wired", lists all 13 CLI subcommands, documents the representations/navigation
  layer, and drops the aspirational bumpalo/`Arc<Node>` guidance (neither was
  ever used); README/roadmap IR hierarchy fixed to Score → Part → Measure →
  Voice.
- Full suite: **976 Rust tests, 0 failures**; clippy clean.

### Review findings — prioritized backlog (not yet fixed)

Empirical status: 939 CLI invocations over 313 MusicXML files — zero crashes;
285/313 round-trip cleanly; 31/35 LilyPond fixtures round-trip with exact note
counts; MIDI 42/52. Every remaining failure is *silent* data loss (exit 0).

1. **Repeats/alternatives re-emission (HIGH):** `ir_to_ly` emits duplicated /
   unbalanced `\alternative` blocks; re-parse silently drops nearly everything
   (repeats.ly round-trip 2030 → 0 notes; 45b/45d acid tests).
2. **Rest-only parts collapse (HIGH):** `part_is_dynamics_only`
   (`ly_to_ir/merge.rs`) treats any all-rest part as a Dynamics lane — 8 acid
   files lose 100% of content (41b, 41f, 41g-NestingOrder, 43g …).
3. **Transpose spelling (HIGH):** chromatic mode spells all black keys as
   sharps while correctly moving the key signature to flats (C→Eb yields d♯/a♯
   under `\key ees`); diatonic mode computes the new key from semitones only
   (F♯-major signature with G♭ notes); chord symbols/harmonies are not
   transposed at all. `respell()` exists in `pitch.rs` but is never called.
4. **Retrograde is structurally naive (HIGH):** measure attributes stay on the
   (now-last) first measure; tuplets/ties/slurs/wedges keep forward-time
   pairing (dangling ties, inside-out slurs); grace notes end up after their
   principal; sounding durations change.
5. **MIDI cross-voice unison collision (HIGH):** same-tick note-on ordered
   before another voice's same-pitch note-off; reader mis-pairs and drops both
   (piano fixtures lose 3-5% of sounding notes). Grace notes exported with real
   duration shift all later onsets (+12.5% on tablature-grace-notes.ly).
6. **Multi-`\score` output path (MEDIUM):** converting a multi-score .ly writes
   `out_01.xml`/`out_02.xml` instead of the requested path, exit 0, no notice.
7. **MusicXML ingestion gaps (MEDIUM):** microtone `<alter>0.5</alter>` notes
   silently dropped (01d/01f); `<part>` without id or without a matching
   `<score-part>` dropped; untyped whole-measure rests lost on ly emit (02e).
8. **MXL output unreachable (MEDIUM):** the adapter can write compressed MXL
   but no surface exposes it; `batch` with `"format": "mxl"` writes plain XML
   into a `.mxl` file. CLI `--format` has no mxl; Python has no compressed
   write.
9. **Layer-1 transforms unbound (MEDIUM):** Python and the transform
   subcommands use only Score-based transforms; `apply_music` exists but is
   unreachable, so ly→ly augmentation flattens structure. `transpose_to_key`
   has no Python binding.
10. **Perf (MEDIUM, measured):** `ir_to_mxml` typed-struct emission dominates
    time+memory; `resolve_variable` deep-clones every reference;
    `ly_to_ir/merge.rs` is the clone hotspot (79 clones). No GIL release
    around long conversions in PyO3. Piano-roll default resolution 480 → 11 MB
    arrays per short piece.
11. **Minor:** invert not self-inverse (doc claim); microtones destroyed by
    chromatic transpose but preserved by diatonic; datasets are folder-only
    (JSB Chorales remote loader still pending); Python CLI is a 4-subcommand
    subset advertised as a mirror; `benches/bench_python.py` fixture paths are
    dead; FolderDataset .npy cache never invalidates.


## 2026-06-19 — Wave 2 / P4.8–P4.9: measure-repeat (the "%" sign)

Closes a cited gap vs MuseScore: measure-repeat now survives MusicXML round-trip.

- **IR:** `Measure.measure_repeat: Option<u8>` (`src/ir/measure.rs`) — repeat the
  previous N measures; `#[serde(default, skip_serializing_if)]` keeps measure JSON
  byte-for-byte unchanged.
- **MusicXML round-trip:** `mxml_to_ir` reads `<measure-style><measure-repeat
  type="start">N</measure-repeat>` (ignoring `type="stop"`); `ir_to_mxml` emits it
  (and the attributes block is now emitted when a measure carries only a
  measure-repeat). Test `measure_repeat_round_trips` (emit → re-parse → `Some(1)`).
- **Deferred:** LilyPond `\repeat percent N` emit/parse (Score→LY path).
- ~23 `Measure` struct literals across the codebase gained `measure_repeat: None`.
  Full suite: **973 Rust tests, 0 failures**; clippy clean; fidelity unchanged.

## 2026-06-19 — Wave 2 / P4.7: MusicXML default vertical positions

MusicXML export now emits conservative `default-y` on directions so output
renders cleanly in editors that honor it (`src/adapters/ir_to_mxml/direction.rs`):

- A `placement_default_y` helper maps placement → tenths (below → −80, above →
  +30, unspecified → none); applied to dynamics, hairpins (wedge), pedal, and
  words/tempo. `placement` (above/below) and `<print>` page/system breaks were
  already emitted — this fills in the vertical offset.
- `default-x` is intentionally left unset (lytk has no layout engine; the
  consuming app spaces horizontally). `<staff-layout>` staff-distance deferred —
  editors default it and it needs multi-staff threading for marginal value.
- Adjusted two assertions that matched bare `<dynamics>` to tolerate the new
  attribute (`<dynamics default-y=…>`); output is unchanged semantically.
- New test `direction_emits_default_y_by_placement`. Full suite: **972 Rust
  tests, 0 failures**; clippy clean; fidelity baselines unchanged (positions are
  not part of the semantic signature).

## 2026-06-19 — Wave 2 / Epic P7 (partial): harmony functional Roman numerals

`Harmony` can now carry a functional-harmony Roman numeral and round-trip it
through MusicXML:

- **`Harmony.function: Option<String>`** (`src/ir/harmony.rs`) — the MusicXML
  `<function>` element (e.g. `"V"`, `"ii"`), supplementing the chord symbol.
  `#[serde(default, skip_serializing_if = "Option::is_none")]` keeps existing
  harmony JSON byte-for-byte unchanged.
- **Round-trip:** `mxml_to_ir` reads `<function>` into the field; `ir_to_mxml`
  emits it. Test `test_emit_harmony_with_function` asserts `<function>V</function>`.
- **Deferred (T7.3 + scope):** figured-bass accidental typing / extension lines
  (low value); the MusicXML 4.0 `<numeral>` element and root-optional functional
  harmony (would ripple `Harmony.root` to `Option`).
- Full suite: **971 Rust tests, 0 failures**; clippy clean; fidelity unchanged.

## 2026-06-18 (cont.) — Wave 1 / Epic P11: JSON batch-job API

A `batch` subcommand driven by a JSON job file (`src/main.rs`):

- **Schema:** an array of `{in/input, out/output, format?, from?, transpose?,
  interval?}` (serde, with `in`/`out` aliases). Each job can convert between any
  supported formats and optionally transpose (chromatic `transpose` or diatonic
  `interval`, the latter winning if both are set).
- **Executor:** reuses the existing rayon pool + per-job `catch_unwind` isolation
  (one bad job fails only itself) and `-j` thread control; exits non-zero if any
  job failed, so it gates automation.
- **`--report <path>`** (`-` for stdout): a JSON array of per-job results
  (`input`/`output`/`ok`/`error`) — the diagnostic sidecar.
- **Deferred (T11.3 remainder):** visible-parts filtering and filename templates
  inside batch jobs overlap excerpt-selection (P1/P8) and are deferred; the
  `bundle` command already covers per-part splitting.
- **Tests:** 2 new CLI tests (multi-job success incl. per-job interval transform;
  partial-failure exit code + report contents). Full suite: **970 Rust tests, 0
  failures**; 136 Python; fidelity baselines unchanged.

## 2026-06-18 (cont.) — Wave 1 / Epic P10: machine-readable automation outputs

Four non-notation CLI outputs for automation/CI (`src/main.rs`):

- **`info --json`** — a curated metadata summary (title/composer/…, language,
  per-part id/name/measures/staves/midi_program, total note count). Stable
  human-meaningful subset, not the full serialized score.
- **`positions`** — per-part measure positions (`start`/`duration` in quarter
  notes) as JSON. *Temporal/structural* positions derived from notated durations
  (measure length = longest voice), explicitly NOT graphical coordinates.
- **`bundle -o <dir>`** — exports each part to its own single-part file
  `<stem>_<part>.<ext>` (metadata/layout carried over); `--format` picks the
  output format (default xml).
- **`diff a b [--json]`** — semantic comparison on sounding content (part count,
  note count, sorted MIDI pitch multiset). Exits non-zero when scores differ, so
  it can gate CI; the comparison ignores source-text formatting.
- **Tests:** 5 new CLI tests (info-json, positions, bundle, diff equal/differ).
  Full suite green: **559 lib + 42 CLI + 208 fixture + … Rust; 136 Python**;
  fidelity baselines unchanged.

## 2026-06-18 (cont.) — Wave 1 / Epic P2: transpose modes & enharmonic spelling

The highest-value backlog item: transposition is no longer semitone-only.

- **`Interval` type** (`src/ir/interval.rs`): a signed `(diatonic, chromatic)` pair
  with a name parser (`M3`, `m3`, `P5`, `A4`, `d5`, `-m2`, `P8`, `M10`, `AA4`,
  `dd5`) and `Interval::between(a, b)`. Invalid qualities for a class (`P3`, `M5`)
  are rejected.
- **Spelling-correct transposition** (`Pitch::transpose_diatonic`): "up a major
  third" (C→E) and "up a diminished fourth" (C→F♭) are now distinct, with correct
  letters and accidentals; microtonal `alter` carries through. Chromatic
  (semitone) transposition keeps its existing nearest-natural behavior.
- **Key-aware enharmonic spelling** (`pitch::respell(pitch, fifths)`): chooses the
  spelling that fits a key signature (F♯ in a sharp key, G♭ in a flat key),
  preserving the sounding pitch. Mode-independent (depends only on `fifths`).
- **`Transpose` now carries a `TransposeMode { Chromatic, Diatonic }`**;
  back-compatible `Transpose::new(semitones)` and `transpose()` kept. New
  `transpose_interval`, `transpose_interval_music`, and `transpose_to_key`
  (nearest-direction, ≤ tritone; key signatures shift with the music).
- **CLI:** `transpose` gains `--interval <name>` and `--to-key <tonic>` (e.g.
  `--to-key Bb`/`F#`/`ef`), mutually exclusive with `--semitones` (exactly one
  required). **Python:** `lytk.transpose_interval(score, "M3")` (+ `.pyi` stub and
  `__init__` re-export).
- **ABC (T2.5):** the emitter now respells pitches against the active `K:` so
  output follows the key's enharmonic spelling (sounding pitch preserved, so
  round-trip stays faithful). Remaining: omit key/within-bar-implied accidentals
  (needs matching parser support) — tracked.
- **Tests:** `interval` (3), `pitch` (5: diatonic transpose, octave carry,
  respell, `major_tonic`), `transpose` (2: by-interval spelling + to-key), ABC
  respelling (1), and 4 CLI tests. Full suite green: **559 lib + 37 CLI + 208
  fixture + … Rust; 136 Python**; fidelity baselines unchanged.

## 2026-06-18 (cont.) — Wave 1 / Epic P1: CLI & I/O ergonomics

Expanded the CLI surface and added stream I/O (6 of 7 P1 tasks; `src/main.rs`):

- **stdin/stdout streaming (T1.1):** `-` is now a valid input/output path. Reading
  stdin requires `--from <ly|xml|midi|abc>` (no extension to infer from); writing
  stdout requires `--format`. Wired through new `parse_source`/`parse_bytes`/
  `render_output`/`write_bytes` helpers; `convert_ly_to_ly` is stdin/stdout-aware.
  Multi-movement to stdout is a clear error. MXML-over-stdin uses the bounded
  `convert_bytes` (handles plain XML and zipped MXL).
- **New transform subcommands (T1.2–T1.4):** `invert` (`--axis c4`/`fs3`/`bf5`,
  default middle C), `retrograde`, and `change-language` (`-l <lang>`) now expose
  the existing `transforms::{invert,retrograde,change_language}` — previously
  library/Python-only. All single-file subcommands gained `--from` for stdin.
- **`abs2rel` / `rel2abs` (T1.5–T1.6):** LilyPond-only re-emission of pitch entry
  in `\relative` vs absolute form, via the Score path (which honors
  `metadata.pitch_mode` and wraps reliable single-staff/voice parts in `\relative`;
  complex parts fall back to absolute, as documented). The IR is always
  absolute internally, so both commands are parse → set mode → re-emit.
- **Tests:** 12 new CLI integration tests in `tests/cli.rs` (streaming round-trip,
  `--from`/`--format` requirement errors, each subcommand, bad-axis and
  unknown-language errors, `abs2rel` emits `\relative`, `rel2abs` drops it,
  non-LilyPond rejection). Full suite green (547 lib + 33 CLI + 208 fixture + …);
  fidelity baselines unchanged.
- **Deferred (T1.7):** LilyPond `indent`/`reformat` — needs a source-preserving
  (whitespace-only, comment-preserving) reindenter over the tree-sitter parse;
  a parse→emit shortcut would be lossy and is redundant with `convert in.ly -o out.ly`.

## 2026-06-18 (cont.) — Pre-1.0.0 expansion roadmap landed

A lytk-vs-MuseScore CLI/converter & import-export comparison (multi-agent review)
produced a 24-item backlog of features where MuseScore leads inside lytk's own
scope. The backlog is now organized into **12 epics (P1–P12)** of atomic tasks and
added to [`docs/roadmap.md`](roadmap.md) as the **Pre-1.0.0 Expansion** section;
full task detail + file anchors live in the plan file
`~/.claude/plans/add-as-a-next-mighty-matsumoto.md`.

- **Scope decisions:** lytk stays **GPL-2.0-only** (MuseScore read for approach,
  not copied); "full geometry/style" scoped down to **sensible default positions /
  placement hints** (no layout engine); the `tests/fidelity.rs` semantic scoreboard
  stays a **hard, non-decreasing CI gate** (visual regression deferred — no rendered
  output). All 12 epics gate the 1.0.0 release (owner decision).
- **Build-order waves:** cheap/high-value first (CLI/IO, automation outputs, batch
  API, transpose modes, XSD validation) → IR extensions (options, keys/time/
  positions/measure-repeat, enum typing, harmony) → heavy modeling (beams/tuplets,
  instruments/tab/perc/fretboard) → MIDI reconstruction (depends on tuplets +
  percussion).
- No code behavior changed in this landing — docs only.

## 2026-06-18 (cont.) — MIDI instrument preservation across formats

Instrument identity now survives every conversion between LilyPond, MusicXML and
MIDI. Each format carries it differently — **LilyPond** a name
(`\set Staff.midiInstrument = "violin"`), **MIDI** a program number (a 0-indexed
Program Change), **MusicXML** both a `<midi-name>` and a (1-indexed)
`<midi-program>` — and the IR previously bridged them inconsistently, so e.g.
**ly → musicxml dropped the program entirely** (it emitted `<midi-name>` but no
`<midi-program>`, and a generic `<instrument-name>Instrument</instrument-name>`)
and **midi → musicxml was off by one** (it wrote the raw 0-indexed program as the
1-indexed MusicXML value, turning a violin into a viola).

- **New shared GM table** (`src/adapters/gm.rs`): the 128 General MIDI
  instruments as the canonical bridge, with `gm_program_from_name` (name →
  0-indexed program, canonical names + aliases) and `gm_name_from_program`
  (program → canonical LilyPond name). `ir_to_midi`'s private table was folded
  into it.
- **Canonical convention:** `Part.midi_program` is now consistently the
  **0-indexed MIDI program** (violin = 40) everywhere. The MusicXML adapters
  convert at the boundary: the reader stores `<midi-program> − 1`, the writer
  emits `program + 1`.
- **Cross-fill at every boundary** so a one-sided source becomes two-sided:
  - `ir_to_mxml` derives the program from the name (and vice-versa), emits a real
    `<midi-program>` and a title-cased `<instrument-name>` (e.g. `Violin`).
  - `mxml_to_ir` recovers the GM name from the program when `<midi-name>` is
    absent.
  - `midi_to_ir` recovers the GM name from the Program Change (threaded as
    `Option<u8>` so a track with *no* program change stays unset rather than
    defaulting to piano).
  - `ir_to_ly` already emitted from the name, which is now always populated.
- **Tests:** `src/adapters/gm.rs` unit tests (128-entry round-trip, aliases);
  `tests/instrument_preservation.rs` (5 cross-format chains: ly→xml, ly→xml→ly,
  ly→midi→ir, ly→midi→xml, xml-program-only→ly); a new `mxml_to_ir` test for
  program-only → name recovery. The existing `test_parse_midi_instrument_info`
  now asserts the 0-indexed value (40, not the raw 41).
- **Known gap:** ABC has no standard instrument field (the `%%MIDI program`
  directive is non-standard/abc2midi-specific), so →ABC still drops the
  instrument — a format limitation, not a bug.

Counts: **936 Rust tests** green; clippy (lib+bin) clean; **136 Python** green.

## 2026-06-18 — ABC multi-voice, structured note navigation, MIDI carried-meter fix

Three feature/fix landings plus a roadmap reconciliation (several items the
roadmap still listed as open were already fixed on the hardening branch — see
below).

### ABC multi-voice (`V:`) — ABC 2.1 §4.1 (parser + emitter)

ABC is no longer single-line-only: multi-voice tunes now round-trip.
- **Parser** (`abc_to_ir.rs`): `V:id [name=…]` voice fields are recognised in
  the header (declaration) and the body (a line-start `V:id` field, or an inline
  `[V:id]` marker, switches the active voice). Voice streams accumulate across
  interleaved `V:` blocks. The shared header `M:`/`K:` are prepended to every
  voice so each lowers to a Part with correct attributes. A tune with **one**
  voice still produces a single Staff (byte-compatible with v1). Multi-voice →
  `Simultaneous` of named Staves → multiple Parts on lowering.
- **Emitter** (`ir_to_abc.rs`): a score with ≥2 top-level voices/staves (a
  `Simultaneous` of Staff/PianoStaff contexts, from the parser OR from lifting a
  multi-part XML/MIDI score) now emits `V:1`/`V:2` blocks with `name="…"`; the
  shared `M:`/`K:` stay in the header. Single-staff scores keep the original
  single-line output. Grouping contexts (PianoStaff, …) are flattened so a piano
  grand staff becomes two voices.
- Tests: 6 parser + 2 emitter unit tests; `tests/fixtures/abc/multivoice.abc` +
  `abc_multivoice_roundtrips` / `abc_multivoice_lowers_to_two_parts` integration
  tests (voices, names and per-voice pitch/duration all survive). The fidelity
  ABC baseline rises **3/3/3 → 4/4/4**.

### Structured note navigation (typed Python objects)

The long-standing gap (only the flat `Score.notes()` tuples existed; the typed
Part/Measure tree was never exposed) is now closed. New read-only PyO3 wrappers
in `src/navigation.rs`: **`Part`, `Measure`, `Voice`, `Note`, `Rest`, `Chord`,
`Pitch`**, reachable via `score.iter_parts()` and walkable as
`part.measures → measure.voices → voice.elements`. Each element exposes pitch
(`step`/`alter`/`octave`/`midi`/`name`), duration (quarter-lengths +
exact fraction), ties, articulations, lyrics; measures expose
time/key signature and `senza_misura`; convenience `.notes` flatteners at every
level (chord members included). Each wrapper owns a clone of its IR node, so the
view is strictly read-only and outlives its parent. `.pyi` stubs +
`__init__` re-exports + `tests/test_navigation.py` (7 cases incl. ABC
multi-voice → two navigable parts). Complements `notes()` and `to_dict()`.

### MIDI round-trip: export-side carried-meter fix

`ir_to_midi::build_part_track` padded every bar that didn't itself re-declare
`<time>` to the 4/4 default (`measure_ticks` returned 1536 ticks regardless of
the running meter). For a piece that declares e.g. `\time 3/8` once and then
relies on it, every later bar was over-sized, shifting every subsequent onset
forward on export and breaking the MIDI round-trip for all non-4/4 fixtures. The
loop now carries `current_ts` (mirroring the conductor track) and sizes each bar
by the running meter via the new `ticks_for_ts`; senza-misura bars are never
padded. Regression test `test_running_time_signature_sizes_later_bars` (three
3/8 bars, meter declared once → onsets at 0/576/1152, not 0/1536/3072).
- **Effect:** MIDI fidelity **2/2/2 → 3/3/2** (note-count + pitch). `example2_1`
  now matches on note-count AND pitch multiset; `example.midi`/`example2_0.midi`
  stay fully stable. New `tests/midi_roundtrip.rs` pins the per-fixture guarantee.
- **Remaining (gated, documented limitations):** `example2_1` still drifts on
  one note's *duration* (a tie re-fuses across a meter boundary on re-import);
  `pedal` loses one note to a per-voice quantized-budget cascade; **`chopin_n`
  is INHERENT** — its source MIDI places time-signature changes on non-bar-
  aligned ticks (6/8→4/4 at tick 100416, not a 6/8-bar multiple), so notated
  meter and actual bar lengths disagree and an exact round-trip would need
  arbitrary mid-bar re-gridding that itself breaks fidelity. These were
  investigated (a dedicated root-cause pass) and left gated rather than chased
  with a fragile requantization that would risk the stable fixtures.

### Roadmap reconciliation (stale "open" items already fixed)

The roadmap's **EBT7 follow-up** list marked five bugs ⬜; four had already been
fixed on the hardening branch and are now marked done in `roadmap.md`:
ly→ly relative multi-staff octave (Phase 3a), midi→ly tuplet loss (Phase 3c),
xml→ly repeat-from-top note loss (Phase 3b), ly→midi grace timing (Phase 3d).
The fifth, **ABC multi-voice `V:`**, is the feature shipped above — so the whole
EBT7 list is now resolved.

Counts: **926 Rust tests** (542 lib + 384 integration) green; `cargo clippy
-D warnings` (lib+bin) clean; **136 Python tests** green (3 skipped: optional
torch/scipy deps).

## 2026-06-16 (cont.) — Generation-evaluation metrics (JS-similarity, FMD)

New `lytk.metrics` (ported from `lilybench/`), behind the optional `lytk[eval]`
extra (deps lazy-imported, so the module loads without them):
- **JS-similarity** (`js_similarity`, `js_descriptor_similarity`,
  `aggregate_descriptor_stats`) — `100·exp(-2·mean(JS div))` over Gaussians fit to
  the three MusPy descriptors (`polyphony_rate`, `groove_consistency`,
  `scale_consistency`), taken from lytk's own `compute_metrics` (no muspy needed;
  scipy only).
- **Fréchet Music Distance** (`frechet_music_distance`, `lilybert_embed`,
  `load_documents`) — `||μx−μy||² + Tr(Σx+Σy−2√(ΣxΣy))` over LilyBERT layer-6
  embeddings of raw `.ly` (torch + transformers + a checkpoint).
Added the `eval` extra (`scipy`, `torch`, `transformers`). Tests in
`tests/test_metrics_eval.py` (5: JS math + end-to-end, FMD identity/separation/arity).

## 2026-06-16 (cont.) — Phase 6: CI & quality gates

- `[tool.pytest.ini_options] testpaths = ["tests"]` — a bare `pytest` no longer
  tries to collect the vendored reference projects and die.
- CI now installs `scipy` + CPU-only `torch`, so the torch dataset-adapter tests
  and the eval-metric tests **run** instead of being skipped.
- `release.yml`: a **Test gate** job (cargo test + maturin develop + pytest) now
  gates the PyPI publish (`publish` `needs: […, test]`) — a regression merged
  after the last CI run can no longer ship to PyPI untested.
- **Skipped:** `clippy --all-targets` in CI (36 warnings, all in test code; the
  shipped lib+bin are already gated by default-target `clippy -D warnings`) and a
  pinned MSRV (`rust-version`) — pinning it correctly needs testing old
  toolchains; deferred rather than guessed.

## 2026-06-16 (cont.) — Phase 5: packaging & release metadata (1.0.0)

- **Version → 1.0.0** in `Cargo.toml` + `pyproject.toml`; classifier
  `Development Status :: 5 - Production/Stable`.
- **abi3-py39 → abi3-py310** so the wheel tag (`cp310-abi3`) matches
  `requires-python = ">=3.10"` and the classifiers (built against Python 3.10.19).
- **License reconciled to `GPL-2.0-only`** in both manifests — matches the actual
  bundled `LICENSE` (bare GPLv2) and the README, which the `GPL-2.0-or-later`
  metadata previously contradicted. (If "or later" was intended, add the per-file
  grant and flip these back.)
- Added `src/lytk/py.typed` (PEP 561) so downstream type checkers see the stubs;
  deleted the empty `src/lytk/transforms.py`; `cli.py` no longer probes for MIDI
  (`_has_midi = True`, always built in).
- `release.yml`: added **musllinux** wheels (x86_64 + aarch64) and disambiguated
  the artifact names by `manylinux` tag (the new rows reused runner+target).
- **Skipped:** making `pyo3/extension-module` an opt-in crate feature. It only
  matters for `cargo add lytk` from crates.io, which is not a publish target
  (release is PyPI-only); the refactor risks the working `cargo test` libpython
  linking for no real consumer. lytk stays PyPI-only; the `.cargo/config.toml`
  macOS hack keeps local `cargo test` green.

## 2026-06-16 (cont.) — 1.0.0 hardening (audit remediation)

Working through the [1.0.0 hardening plan](roadmap.md) from the release-readiness
audit. Release-critical spine first (blocker → robustness → fidelity).

**Phase 4 — Public API stabilization.**
- **Typed errors:** a new `adapter_err` helper maps `AdapterError::Io` →
  `IOError` and every parse/validation failure → `ValueError`. The file/bytes
  readers previously raised *all* errors as `IOError`, so a malformed-but-readable
  file looked like a missing one (a batch loader's `except IOError` swallowed
  corrupt input). `AdapterError` is now `#[non_exhaustive]`.
- **Bytes I/O** (no temp files for archives/HTTP/dataset buffers):
  `from_midi_bytes`, `to_midi_bytes` (returns `bytes`), and `from_musicxml_bytes`
  (auto-detects `.mxl` vs plain XML via the bounded reader). Added
  `MxmlToIrAdapter::convert_bytes`.
- **Read-only note navigation:** `Score.notes()` and `MusicDocument.notes()`
  return `(onset, duration, pitch, velocity)` tuples in time steps — a
  lightweight, numpy-free way to iterate notes without `to_note_array` or
  hand-walking `to_dict`. `MusicDocument` also gained the `subtitle`/`arranger`/
  `language` getters for parity with `Score`.
- **Rust crate identity:** added a crate-level `//!` doc (so docs.rs renders a
  landing page) and re-exported `Score` and `MusicDocument` at the crate root.
- Removed the stale "MIDI only with the midi feature" `try/except` in
  `__init__.py` (MIDI is always built); `.pyi` stubs updated for all of the above.
- Tests: bytes round-trip (MIDI + MXL), `notes()` shape, and that a malformed
  string raises `ValueError` not `IOError`. 124 Python + full Rust suite green.

**Phase 3a — Conversion fidelity: relative multi-staff octave shift.** The
Score-path LilyPond emitter (used by Python `to_lilypond(score)`) octave-shifted
whole staves/voices on a relative multi-staff or multi-voice score, because a
single linear `prev_pitch` can't reproduce LilyPond's `\relative` octave
resolution across `<< \\ >>` voices and separate piano staves — pedal.ly drifted
on ~1450 of 1479 notes on round-trip. Fix (`ir_to_ly/mod.rs`): emit a part with
**absolute** octaves whenever relative threading is unreliable (multi-staff, or
any multi-voice measure), matching the always-absolute Music/CLI emit path;
simple single-staff single-voice parts keep the tidy `\relative` form. New
tracked test `tests/relative_multistaff_roundtrip.rs` asserts pedal.ly and
chopin_n.ly preserve their pitch multiset through a Score-path round-trip, and
that a simple part still emits `\relative`. (Replaces a throwaway scratch test.)

**Phase 3b — Conversion fidelity: repeat brace balancing.** A MusicXML bare
backward repeat (repeat-to-top, no forward `|:`) made the Score-path emitter
write a closing `}` with no matching open, truncating the part variable and
silently dropping every later measure's notes (`xml→ly`); a forward repeat with
no end left an unmatched open `{`. `ir_to_ly/emit.rs` now tracks repeat-brace
depth: a backward repeat at depth 0 wraps the section retroactively in
`\repeat volta N { … }` instead of emitting a stray `}`, and any forward repeat
left open is closed at the end of the variable. New test
`tests/repeat_braces_roundtrip.rs` asserts balanced braces and no content loss
for fixtures 45a (backward-only) and 45g (forward-not-ended).

**Phase 3c — Conversion fidelity: tuplet emission to LilyPond.** Elements that
carry a tuplet ratio in their `Duration` but no explicit `TupletDisplay` —
produced by MIDI import and by MusicXML `<time-modification>` without a
`<tuplet>` bracket — emitted as plain notes, so three triplet eighths printed as
three plain eighths and overfilled the bar (invalid LilyPond) on `midi→ly` and
`xml→ly`. `ir_to_ly/emit.rs` now wraps consecutive same-ratio elements in
`\tuplet a/b { … }` (grouped, closed on ratio change/end), skipped while an
explicit `TupletDisplay` tuplet is open so the two never nest. The inner notes
keep their base durations (already correct inside `\tuplet`). Test: a
duration-ratio triplet emits a single balanced `\tuplet 3/2 { … }` wrapper.

**Phase 3d — Conversion fidelity: grace-note MIDI timing.** `ir_to_midi` treated
a grace note like a metrical note, advancing the voice clock by its notated
duration — so every later onset shifted, the bar overflowed, and a round trip
split/duplicated the displaced notes (`ly→midi`). `build_part_track` now emits a
short grace note at the current tick **without advancing** it (mirroring the
note-array, where grace notes consume no time). Test (emit-level): with a grace
eighth before four quarters, D4 stays at tick 0 and G4 at three quarters. (The
re-import side can't recover grace-ness from MIDI — inherent and out of scope.)
This completes Phase 3 conversion fidelity (H6–H9).

**Phase 1 — BLOCKER fixed: tie chains now collapse in the ML representations.**
`to_note_array` (and therefore the event-sequence, piano-roll and metric paths
that build on it) re-articulated every tied note as separate notes: a half tied
to a quarter became two rows instead of one 3-beat note, and every note the
MusicXML/MIDI importers split at a barline (`README`: "notes crossing a barline
are split and tied") became a spurious re-onset — silently corrupting training
data on the library's core path (`from_musicxml`/`from_midi` →
`to_music_document` → `to_note_array`).
- `src/representations/note_array.rs`: the tree walk now fuses tie chains via a
  per-voice `open: HashMap<pitch, idx>` map. Fusion is *forward-looking* on
  `TieStart` (extends the held note with the next same-pitch note) so it works
  for all three tie conventions — the lift path's `TieStart`+`TieStop`
  (MusicXML/MIDI), ABC's `TieStart`-only, and middle-of-chain `TieStop`+`TieStart`
  — mirroring the chain-collapse rule already in `ir_to_midi`'s `tie_flags`. Ties
  are scoped per simultaneous branch so they never cross voices.
- Tests: half-tied-to-quarter → one 1440-step row; 3-segment chain → one row;
  ABC forward-only tie collapses; un-tied repeated pitches stay separate
  (anti-over-fusion); ties do not cross parallel voices. 519 lib tests green.

**Phase 2a — Untrusted-input clamping / checked arithmetic.** Several reachable
crashes/hangs on crafted-but-parseable input are now bounded (debug panics /
release corruption / infinite loops / multi-GB allocations → safe behavior):
- `ir/duration.rs`: new shared `dot_multiplier(dots)` clamps the `1 << dots`
  shift to `MAX_DOTS` (was UB/panic at dots ≥ 63 from a crafted .ly/.xml/.json).
  Reused by `midi_to_ir`'s tick math; dot counting saturates in `consume_dots`
  and is capped in `mxml_to_ir/note.rs`.
- `representations/event_sequence.rs`: clamp `max_time_shift`/`velocity_bins` to
  ≥ 1 (was an infinite loop + OOM for `max_time_shift=0`, and an underflow for
  `velocity_bins=0`); `velocity_to_bin`/`bin_to_velocity` guard `bins=0`.
- `adapters/midi_to_ir.rs`: clamp header `divisions` to ≥ 1, clamp time-sig
  denominator-power shifts, and break on a zero-length measure (a `0/N` time sig
  or `0`-tpq header was an infinite loop → OOM in `compute_measure_boundaries`).
- `representations/{note_array,piano_roll,metrics}.rs`: saturating `onset+duration`,
  a `MAX_STEPS` cap on the piano-roll allocation, and `MAX_METRIC_SLOTS` caps on
  the beat/groove scratch buffers; `groove_consistency`'s `assert!(measure_resolution≥1)`
  panic is now a `NaN` return.
- Tests: extreme dots stay finite; `max_time_shift=0`/`velocity_bins=0` terminate;
  `0/4` time sig and `0`-tpq MIDI header don't hang; metrics bounded on huge
  durations. 526 lib tests green; default-target `clippy -D warnings` clean.

**Phase 2b — Recursion-depth guard (stack-overflow DoS).** Deeply nested
LilyPond (`{{{ … }}}` thousands deep) overflowed the IR walk's stack and
*aborted the process* (a stack overflow is not a catchable panic; via PyO3 it
killed the host interpreter). `parser.rs` now rejects input whose tree-sitter
tree exceeds `MAX_NESTING_DEPTH` (2000 — astronomically above any real score,
well below the recursion ceiling) with `ParseError::TooDeeplyNested`, checked
iteratively (no recursion) at the single parse chokepoint so both the Score and
Music paths are covered. The other recursive consumers are bounded transitively:
the post-parse lift inherits this guard, and `from_json` is capped by
serde_json's built-in recursion limit. Test: 8000-deep braces → clean error
(no overflow); normal nesting unaffected. 527 lib tests green.

**Phase 2c — Panic firewall + overflow checks + batch isolation.**
- `mxml_to_ir`: the vendored `musicxml` 1.1.2 ZIP reader can panic (an
  out-of-bounds slice) on a crafted `.mxl` central directory; both read paths are
  now wrapped in `catch_unwind` so that panic becomes an `AdapterError::Parse`
  instead of crossing the PyO3 boundary as an opaque `PanicException`.
- `Cargo.toml`: `overflow-checks = true` for `[profile.release]` — a missed
  integer overflow on attacker-controlled durations/ticks now panics (caught at
  the FFI boundary) rather than silently wrapping into corrupt output in wheels.
- `main.rs`: batch conversion wraps each file in `catch_unwind`
  (`process_one_file_caught`) so one pathological file fails only itself instead
  of unwinding out of the rayon worker and aborting the whole run.
- **Phase 2c residual now fixed (bounded unzip).** `.mxl` is a ZIP archive;
  previously lytk handed the raw bytes to the `musicxml` crate, whose ZIP reader
  has no decompressed-size cap (decompression-bomb OOM) and an out-of-bounds read
  on crafted offsets. lytk now decompresses `.mxl` itself via the `zip` crate
  (deflate only) with a **256 MiB decompressed cap** and a 64 MiB input cap,
  selecting the root part from `META-INF/container.xml` (fallback: first
  non-`META-INF` `.xml`), then hands plain XML to the `musicxml` crate — bypassing
  its ZIP path entirely, so both the bomb and the OOB read are gone. Tests build a
  small `.mxl` and assert it's rejected under a tiny cap and decompresses under an
  ample one; plain XML passes through untouched. All 10 `.mxl` fixtures still
  parse.

**Phase 0 — Parser fuzz net.** New `tests/fuzz_inputs.rs`: proptest feeds random
text/bytes to every `ToIr` parser (LilyPond, MusicXML/MXL incl. the zip path,
MIDI, ABC) asserting they never panic/hang/OOM, plus targeted regression cases
for the audit's crafted crashers (deep nesting, `M:4/0`, `0`-tpq MIDI, garbage).
The net immediately caught a residual panic Phase 2a had missed: ABC `M:4/0`
still reached `Frac::new(_, 0)` — `parse_meter` now rejects a zero numerator or
denominator (mirroring `parse_fraction`), so the meter is dropped instead of
crashing.

**Phase 0/3 — Fidelity scoreboard extended.** The gate was duration/onset-blind
(pitch-multiset only) — exactly why the tuplet/grace bugs hid behind an unchanged
pitch set. Added a `(onset, duration, pitch)` **note signature** (via the
note-array) and two new round-trip directions (**ABC** and **MIDI**) alongside
LY and XML, each gated on a committed non-decreasing baseline. Current floors:
LY 35/35 note+pitch, 27/35 onset+dur (8 complex multi-voice fixtures still drift,
now gated so they can't get worse); XML **152/152/152** (full onset+duration
fidelity); ABC 3/3/3; MIDI measured & reported but not yet gated above 0
(midi→midi re-imports with different bar-splitting, so note counts shift — the
sound is preserved, the notation isn't note-for-note stable; a known limitation).

**MIDI → IR → MIDI round-trip: multi-voice reconstruction.** `midi_to_ir`
previously flattened a part's overlapping notes into a single voice (lossy and
non-idempotent for polyphony), and independent per-note quantization over-filled
bars (durations summed past the time signature), so the round-trip drifted. Now:
- `assign_voices` reconstructs independent **monophonic voices** by greedy
  interval colouring (chords — identical onset+offset — stay in one voice), so
  overlapping notes keep their true onsets and each voice fills its own bar. A
  monophonic part still collapses to one voice (no behavior change).
- the extracted `build_voice_elements` caps each note/rest to the bar's remaining
  **quantized budget** (`quantize_capped`) so rounding can't over-fill a bar; the
  trailing rest is decided in quantized ticks and sub-grid remainders are dropped
  consistently — making the import a fixed point of export∘import for the simple
  fixtures. (The IR→MIDI exporter already overlays voices correctly.)

Result: the MIDI scoreboard goes **0/5 → 2/5 on all three metrics**; the 3
hardest multi-voice piano fixtures (example2_1, chopin_n, pedal) still drift on
cross-measure tie/tuplet interactions and remain a documented limitation, gated
at the 2/5 floor. Tests: `assign_voices` splits overlap / keeps chords / keeps
sequential; a multi-part MIDI round-trips with an identical sounding note-array.
No regressions.

## 2026-06-16 (cont.) — Simplicity pass ("keep it simple")

A behavior-preserving readability/simplification sweep across the package
(driven by a parallel multi-agent review, then ablated one change at a time
against the full test suite). No public behavior changed: 514 Rust unit +
integration tests, 117 Python tests, `cargo clippy -D warnings`, and `uv build`
all stay green.

**Removed duplication / dead code**
- `ly_to_ir::apply`: the chord attachment handler's second loop was a ~190-line
  verbatim copy of `apply_note_attachments`. It now delegates to that function
  (filtering out `\arpeggio`/`\glissando`, which the chord-specific first loop
  still handles); the chord and its notes share one duration so beam levels are
  identical. Biggest single cleanup.
- Batch CLI (`main.rs`): dropped a dead `transform: Option<&F>` generic that the
  only caller always passed as `None`; `run_batch`/`process_one_file` are now
  plain functions.
- `transpose_key`: removed a `-7..=7` clamp that could never fire (every table
  entry is already in range) — output is unchanged.
- New small shared helpers replacing copy-paste: `push_wrapped` + `octave_marks`
  (ir_to_ly), `rest_direction_elements` (ir_to_mxml, was triplicated),
  `note_audible` + `placement_or_unspecified` (mxml_to_ir), `parse_language`
  (lib.rs, ×6), `next_channel` (ir_to_midi), `make_time_sig`/`make_key_sig` and
  a `rev().find_map` (midi_to_ir), `dedup_keep_last` (ly_flatten), and a `build`
  helper shared by MusicXML `convert`/`write`.
- Merged identical match arms (group contexts and Volta/Unfold repeats in
  `lower/walk.rs`; a redundant time-sig-boundary split in `lower/build.rs`),
  dropped two dead params from `build_voice_from_events`, and deleted a dead
  `_alt_blocks` traversal in `ly_to_ir::modifiers`.
- Python: `_invert_ext` reduced to its two real cases; `Dataset._convert_item`
  no longer threads a redundant `fn` (derivable from `representation`);
  `Dataset.split` flattened.

**Left as-is (deliberately)**
- Reverted one suggested change: the `let result = …; result` bindings in the
  tree-sitter walkers are load-bearing (they keep a cursor borrow alive); the
  borrow checker rejects the "simpler" direct return.
- Skipped a few low-gain/medium-risk suggestions (inline `\relative` reuse in
  the parser, a `beats_fraction` swap with a `.max(1)` edge case, a closure→fn
  in the LY emitter) to avoid risk that outweighs the readability gain.

## 2026-06-16 — Second REVIEW.md round: batch exit codes, CLI parity, measure labels

Addressed a fresh round of review findings (behavior/CLI/IR), all approved approaches.

**Fixed**
- **High — batch conversion masked partial failures.** Both `run_batch` (`src/main.rs`)
  and the Python `_run_batch` printed per-file errors but still exited `0`. They now count
  failures, print a summary, and exit non-zero when any file fails — while still converting
  the valid files. Tests in `tests/cli.rs` and `tests/test_cli.py` feed a malformed file
  alongside a good one and assert the non-zero exit + that the good file is still produced.
- **Medium — Python `lytk` lacked the documented `flatten` subcommand.** `flatten` had no
  Python binding at all. Added a PyO3 `flatten(input, output=None, *, include_paths=None,
  add_markers=True)` wrapping `ly_flatten::flatten`, exported `lytk.flatten` + a `.pyi`
  stub, and registered the `flatten` subcommand (`-o`, repeatable `-I`, `--no-markers`) in
  `cli.py`. Now at parity with the Rust CLI. + CLI tests.
- **Medium — non-numeric MusicXML measure numbers collapsed to `0`.** Added
  `Measure.number_label: Option<String>` (`#[serde(default, skip_serializing_if)]` so
  existing numeric-measure JSON is unchanged). The importer preserves the raw label whenever
  it isn't the plain decimal of `number` (e.g. `"3A"`, `"X1"`, `"03"`); the MusicXML exporter
  emits it verbatim. Round-trip test in `src/adapters/mxml_to_ir/tests.rs`.
- **Low — `cargo test` was red (`cli_help_flag`) — a regression from the prior round.**
  Adding a `Cargo.toml` `description` made clap source the `--help` banner from it
  (hyphenated "music-notation"). The Rust CLI now sets an explicit `about` matching the
  Python entry point ("lytk — music notation conversion and augmentation toolkit."), keeping
  the manifest description for package metadata. Suite is green again.

Counts: 876 Rust tests (514 unit + 362 integration) + 117 Python; `cargo clippy -D warnings`
and `uv build` both clean.

## 2026-06-15 (cont.) — REVIEW.md follow-up: dataset/CLI/docs fixes

Addressed the four findings raised in `REVIEW.md` (package/ML-layer polish; the
parser/IR/adapter core was already sound).

**Fixed**
- **Cache-key collision in `FolderDataset` (correctness).** The on-disk representation
  cache keyed only on `path.stem` + representation + kwargs, so with the default recursive
  discovery `train/foo.ly` and `valid/foo.xml` clobbered each other. The key now includes a
  stable short hash of the path relative to the dataset root (`_path_hash`), so distinct
  sources never share a cache file. Regression test in `tests/test_datasets.py`.
- **Python CLI `--jobs` was a no-op.** The shipped `lytk` console script declared `--jobs`
  but ran batch conversion serially (help text said "Currently ignored"). Batch mode now
  dispatches per-file work across a `ProcessPoolExecutor` honoring `--jobs` (0 = auto, one
  per CPU; 1 = serial). Output subdirectories are pre-created in the parent to avoid worker
  races. Tests assert the pool is actually used for `--jobs > 1`, skipped for `--jobs 1`,
  and that a real cross-process run is byte-identical to the serial run.
- **Eager dataset materialization.** `to_pytorch_dataset` / `to_tensorflow_dataset` no longer
  materialize the whole corpus up front — they convert (and cache) one item at a time on
  access. Added `Dataset.iter_representation()` (a memory-bounded generator); `to_representation`
  now delegates to it as the explicit eager "materialize all" path.
- **Stale release-facing docs/metadata.** README moved ML representations, the ABC adapter,
  and dataset loaders out of "Not yet implemented" into "Implemented", and refreshed the test
  counts (874 Rust + 112 Python). Added crate metadata to `Cargo.toml`
  (description, authors, license, homepage, repository, documentation, keywords, categories);
  `uv build` no longer warns about missing manifest fields.

## 2026-06-15 (cont.) — E2E cross-format conversion fidelity audit + fixes

Built an end-to-end audit converting every fixture A → format B (ly/xml/mxl/midi/abc),
re-parsing, and comparing the note signature (pitch multiset / count / durations) via the
format-agnostic note-array. Added `tests/test_e2e_conversion.py` to pin the lossless
invariant (pitch multiset preserved across A→{ly,xml,abc}→A) + regressions. The audit
(a 7-way parallel root-cause workflow, each verdict adversarially verified) found:

**Fixed**
- **ly→ly relative-mode octave shift** (single-staff): `\relative a' { a' }` re-parsed an
  octave high — the first note's marks were absolute-from-C3, not relative to the reference.
  Seed the emit body with the reference pitch (`ir_to_ly/{parts,emit}.rs`). Fixed ~13 fixtures.
- **ly→abc emitting zero notes**: `ir_to_abc` walked only the first branch of a `Simultaneous`,
  so Music21 fixtures (`Simultaneous[empty staff, real staff]`) produced nothing. Walk every
  branch, descend into the one with the most events. 0 → full note content.
- **midi→midi note multiplication** (ties): `ir_to_midi` was tie-unaware, emitting a
  NoteOn/Off per tied segment. Collapse tie chains into one sounding note.

**Found, root-caused, not yet fixed** (documented for follow-up)
- **ly→ly relative shift, multi-staff/multi-voice**: the `<<\\>>` relative flow + shared
  per-staff `\relative` reference still shifts; needs per-voice prev-threading.
- **midi→ly duration change**: `ir_to_ly` ignores a note's tuplet ratio for bare notes
  (triplets emit without `\tuplet`), so MIDI-quantized triplets change duration on re-parse.
- **xml→ly note loss** (one fixture): a backward repeat with no preceding forward (repeat-from-
  the-top idiom) desyncs the `\repeat volta` block tracking in `ir_to_ly/emit.rs`.
- **ly→midi grace notes**: `ir_to_midi` has no grace handling, so graces steal metrical time.

**Format-inherent (not bugs)**
- **→ ABC for polyphony**: ABC v1 emits a single melodic line; multi-voice/piano sources drop
  voices (full fix = ABC v2 `V:` multi-voice support — a feature).
- **→ MIDI**: durations are quantized and free-time (`\cadenzaOn`) can't be represented, so
  duration equality and exact note boundaries are not preserved (pitch set is).

## 2026-06-15 (cont.) — Epic G: Python distribution & docs (release readiness)

Release-prep, minus the version tag (intentionally deferred).

- **ABC bound to Python.** `from_abc`, `from_abc_string`, `to_abc` (emission lifts
  Score→Music internally) added to `lytk._core`, re-exported from `lytk`, and stubbed
  in `_core.pyi`. The Python CLI gains full `.abc` support (read/write/info, `-f abc`).
  5 new pytests. (The Rust ABC adapter from Epic E was previously unreachable from
  Python.)
- **Wheel/release workflow.** `.github/workflows/release.yml` builds abi3 wheels
  (Linux x86_64+aarch64, macOS x86_64+arm64, Windows x64) + an sdist via
  `PyO3/maturin-action`, with a PyPI publish job (Trusted Publishing/OIDC) gated on a
  `v*` tag. One abi3 wheel per platform covers CPython 3.10+.
- **Package metadata.** `pyproject.toml` now declares `license = "GPL-2.0-or-later"`
  (matching the repo's existing GPL-2.0 LICENSE), classifiers, keywords, project URLs,
  and `torch`/`tensorflow` extras — verified in the built wheel's METADATA.
- **Docs.** README Python quickstart expanded (ABC, representations, MIDI, extras);
  `docs/import-export.md` gains a top-level format-support matrix, a real ABC
  import/export section (was "planned"), and a corrected `\cadenzaOn/Off` entry.
- Verified: 78 pytests, 874 Rust tests, CI clippy clean, wheel builds.

## 2026-06-15 (cont.) — Epic H: end cadenza collapses to one senza-misura bar

The free-time `\cadenzaOn…\cadenzaOff` end cadenza rendered as ~10 over-full/empty
bars (chopin's mangled last page). It now collapses to ONE bar-less measure holding
both hands, followed by the strict-time 4/4 coda — matching the LilyPond reference
(verified by rendering both with `lilypond`/`mscore3`).

- **Cadenza measures stay flagged through the whole pipeline.** A per-measure
  `measure_has_cadenza` flag (state.rs) flags a bar senza even when `\cadenzaOff`
  cleared `cadenza_active` before its lazy flush; `resolve_variable` flags measures
  spliced from a sub-variable inside a cadenza (trebleCadenza splices cadenzaA/cadenzaB,
  which carry no `\cadenzaOn`); and the resplit/unify passes now **preserve**
  `senza_misura` (position spans) instead of dropping it via `Measure::new`.
- **`collapse_cadenza_runs` (merge.rs)** collapses each maximal run of ≥2 consecutive
  senza measures into one, re-joining each voice's element stream by number (the
  inter-bar gaps are meter-split artifacts). A lone senza bar is a run of 1 → untouched.
- **Score-wide collapse before the index-merge (walk.rs).** When every staff is in a
  cadenza (chopin's two hands), each staff's run is collapsed to one bar *before* the
  PianoStaff index-merge, so a longer treble cadenza can't fold the bass coda into its
  senza span. Single-hand cadenzas (pedal.ly) skip this and stay aligned via the
  auto-split.
- **Result:** chopin cadenza 10 bars → 1 senza bar (both hands); the 4/4 coda keeps both
  hands. pedal.ly's single-hand cadenza stays staff-aligned — its two free bars now merge
  into one genuine one-bar cadenza (accepted). 874 tests green, clippy clean. Test:
  `chopin_cadenza_is_single_senza_bar_with_both_hands`.

## 2026-06-15 (cont.) — Epic H: `\tuplet 3/2 4 {…}` fix resolves the RH/LH desync

The "RH ends ~70 beats before the LH" symptom was **not** a cadenza re-barring
problem — it was a tuplet parser bug, found by bisecting the over-long `lowerStaff`
stream (618 q vs 533 q expected; the whole +85 q lives in the LH **Agitato**, which
measured 250 q vs 168 q ≈ **3/2×**).

- **`\tuplet` ratio/group-duration form (`\tuplet 3/2 4 { … }`)** now parses. The
  `4` is LilyPond's optional group-duration argument (per-group beaming span; ratio
  unchanged). The parser expected the music block immediately after the fraction, so
  the block fell through and its notes parsed at **full duration** (3/2× too long)
  with no `<time-modification>`. chopin's LH Agitato wraps ~40 bars in one such
  tuplet, so the LH over-parsed by ~76 q and ran far past the RH (RH ended bar 166,
  LH bar 185). Fix: skip an optional `unsigned_integer` (+dots) between the fraction
  and the block (`music.rs`). No-op for the plain `\tuplet a/b { … }` form.
- **Result:** chopin **RH/LH gap 76.5 q → 6 q**, output **186 → 167 measures**, the
  ~19 phantom LH bars gone. 873 tests green, clippy clean. New test
  `test_parse_tuplet_with_group_duration_arg`.
- **Remaining:** the residual 6 q is the genuine free-time cadenza-length difference
  (`trebleCadenza` ≈31 q vs `bassCadenza` ≈24 q) — the LH cadenza ends ~2 bars before
  the RH. That is the senza-misura/bridging task (EHT4), now much smaller and no
  longer blocked by a large pre-cadenza misalignment. (This supersedes the
  "cadenza blocked / 20 extra LH beats" diagnosis below — that was a downstream
  symptom of the over-long LH Agitato being packed by the index-merge.)

## 2026-06-15 — Epic H (Steps 0–3): multi-voice collapse fixed; cadenza blocked

Atomic, non-regressive subset of the Epic H bar-splitting rework (branch
`epic-h-bar-splitting`; all 872 tests green at each step):

- **Step 1 — multi-voice collapse fixed (chopin post-Agitato desync).** A
  `<< { } \new Voice { \voiceTwo … } >>` left two *simultaneous* `Voice`s sharing
  a number; the `resplit_*` by-`v.number` flatten folded them into one over-full
  voice (bar 72 → 6/4), putting the RH 3 beats ahead of the LH for the rest of the
  piece. `disambiguate_colliding_voice_numbers` renumbers the colliding voice
  before each by-number flatten (no-op when already distinct → byte-identical
  elsewhere). Re-syncs the entire post-Agitato section. +3 tests.
- **Step 2 — `Measure.senza_misura` + `<senza-misura/>` exporter** (inert).
- **Step 3 — `\cadenzaOn/Off` parsed**, flags cadenza measures senza without
  suppressing auto-split (single-hand cadenzas stay aligned; pedal.ly gains a
  correct `<senza-misura/>`).
- **Step 4 — cadenza bridging attempted and reverted (BLOCKED).** Collapsing each
  staff's senza run into one aligned free bar is the right design, but chopin's
  hands reach their cadenzas at different absolute positions (RH ≈126 q vs LH
  ≈146 q — ~20 extra LH beats / 36 extra measures before the cadenza), so the
  union-of-spans can't merge them. Real prerequisite: align the staves through the
  cadenza-adjacent region first (the bars-156–158 spurious 9 q `skip-of-length`
  spacer-voice artifact + bassCadenza placement). Documented as the next task in
  Epic H (`docs/roadmap.md`).

## 2026-06-14 — `#(skip-of-length)`; chopin RH/LH-sync root-cause + Epic H plan

- **`#(skip-of-length VAR)`** now emits a spacer the length of music variable
  `VAR` (was ignored, leaving the bass cadenza ~9 beats short). Adds
  `WalkState::variable_total_duration` + an `embedded_scheme` music handler.
  Correctness fix; does not by itself re-sync the staves. 868 tests, clippy clean.

- **chopin RH/LH desync — diagnosed to root cause, planned as Epic H.** Stage-by-
  stage instrumentation of the full conversion pinned two failure classes that
  the main-body-perfect render still has: (1) multi-voice bars collapsing both
  branches into one over-full voice (bar 72 → 6/4, bar 156 → 9/4), so the RH runs
  3 beats ahead of the LH after the Agitato; (2) the free-time cadenza
  auto-splitting into a different bar count per hand, so the RH ends ~70 beats
  before the LH. Both stem from **bar-splitting happening during per-variable
  pre-parse at the wrong (default 4/4) meter** — `\time 6/8` lives in `\global`,
  resolved later — compounded by index-based voice merges and after-the-fact
  resplits. Verified: `merge_simultaneous_block` decides MERGE correctly, yet the
  collapse appears at different stages for different bars (bar 156 pre-merge, bar
  72 during the multi-staff merge), and disabling `unify` changes *which* bars
  break, not *whether*. The fix is a focused rework (defer bar-splitting to one
  authoritative position-based pass at score assembly; score-wide cadenza spans),
  written up as **Epic H** in `docs/roadmap.md` with exact code locations. Not
  attempted as ad-hoc edits to avoid regressing the bar-perfect main body.

## 2026-06-14 — `\repeat unfold N` + free-time cadenza investigation

- **`\repeat unfold N { … }` now writes the body out N times.** It was walked
  only once, dropping N−1 copies (e.g. chopin's `cadenzaA` lost half its notes).
  Fixed in `consume_repeat`. 868 tests (+`test_repeat_unfold_emits_n_copies`).

- **Free-time cadenza — investigated, deferred as a known limitation.** I built
  and verified the individual primitives (`\cadenzaOn`/`\cadenzaOff` senza-misura
  mode that suppresses auto-bar-splitting; `#(skip-of-length VAR)` Scheme idiom
  computing a variable's length; a `Measure.senza_misura` flag preserved through
  the re-barring passes; inlining nested cadenza variables) — each works in
  isolation and in single-staff/multi-staff cadenzas where the lanes are equal
  length. But the **full chopin cadenza is not yet supportable** and the
  machinery regressed `pedal.ly`, so it was reverted. Two architectural blockers:
  1. **`\cadenzaOn` is score-wide in LilyPond** (it suppresses the barline for
     *all* staves), but each staff/voice is parsed from an independent variable,
     so a cadenza in one hand (e.g. pedal.ly's `voicea`) leaves the other hand
     barred and the staves desync.
  2. The chopin cadenza has **three independent free-time lanes** (treble Staff,
     bass Staff, Dynamics) aligned only by `#(skip-of-length …)`; merging them
     into one measure needs flawless duration computation of very complex content
     (dotted-dotted `1..`, `\tuplet 2/1`, mixed spacers) — any rounding cascades
     into misalignment.
  Proper support needs score-wide cadenza timing + multi-lane free-time
  alignment (a dedicated epic). The `\repeat unfold` fix and the earlier ornament
  fixes do make the cadenza's note *content* more complete.

## 2026-06-14 — chopin_n.ly conversion: timing, ornaments, structure ✅

Branch `fix-chopin-conversion`. `tests/fixtures/ly/chopin_n.ly` (Chopin
Nocturne Op. 9 No. 3) converted to MusicXML with **121/181 bars wrong**. A
verified multi-agent audit isolated the causes; six fixes land them. The
**entire main body (bars 1–69) is now bar-for-bar correct** and the MuseScore
render matches the LilyPond reference (anacrusis, LH accompaniment, 5/7/4/8/9
tuplets, pedal below the bass, dynamics, trills, fermatas).

- **Tuplet chords overflowed the bar.** `apply_tuplet_ratio` scaled only the
  `Chord` wrapper's duration; the exporter reads each chord member's own
  duration, so tuplet chords emitted full un-scaled durations. Now every
  `c.notes[*]` carries the ratio (and `push_voice_element` folds the *product*
  of the whole `tuplet_stack` for nested tuplets).
- **`q` chord-repetition was dropped.** It parsed as an unknown pitch and fell
  through, losing notes and leaking the trailing tie/articulation onto the
  previous note. Added `WalkState.last_chord_pitches` and a `q` arm that
  re-emits those pitches with q's own duration + attachments.
- **Ties were never closed.** `~` recorded only a tie *start* (43 starts, 0
  stops). New `resolve_ties` postprocess pass adds a tie-stop to the next
  element of matching pitch in the voice (runs after q-expansion).
- **Slurs all used `number="1"`.** In a one-part piano score the RH and LH
  slurs cross-paired into giant slurs across both staves. `assign_slur_numbers`
  gives each voice a distinct lane.
- **`\partial` pickup absorbed into bar 1.** The 1/8 anacrusis lived inside the
  `upperStaff`/`lowerStaff` variables; the cadenza's per-staff time changes made
  `unify_staff_time_signatures` re-bar via `resplit_measures_with_time_changes`,
  whose boundary loop ignored the pickup — so the boundaries (0, 6/8, …) no
  longer aligned with the bars, the pickup merged into bar 1, and every later
  bar shifted (13/16, 11/16…). Both resplit paths now detect a short leading
  measure as an anacrusis, span the first boundary by it, and flag it implicit.
- **Fingered chords in grace blocks dropped.** `parse_grace_block` handled only
  bare note symbols, so `<gisis-1>`/`<cis-2>` inside an `\acciaccatura` were
  lost. It now flattens chord notes into the grace stream.

867 tests (+6 regression: q-repeat, tuplet-chord scaling, tie-stop, slur lanes,
pickup-in-variable); clippy clean. **Remaining (follow-ups):** the free-time
cadenza (`\cadenzaOn`/`\cadenzaOff`, Scheme `skip-of-length`, `\repeat unfold`)
— ~11 bars — and 6 scattered multi-voice measures in the 4/4 Agitato section.

## 2026-06-14 — Pedal renders below the left-hand staff (anchor + onset) ✅

Branch `fix-piano-multistaff-directions`. Follow-up to the same-day multi-staff
fix: in MuseScore 3 the sustain pedal in `pedal.ly` still rendered **above** the
left hand (in the inter-staff gap) instead of below it. Verified empirically by
round-tripping the emitted MusicXML back through `mscore3` (which re-anchored the
pedal **start** to `<staff>1</staff>`) and by rendering to PDF. Two root causes,
both fixed:

- **No anchor in empty staff bars.** `pedal.ly` bar 1 has the LH resting
  (`\skip 4*3`), so staff 2 was emitted as bare `<forward>` spacers — no
  ChordRest for the pedal `<direction>` to bind to. MuseScore then re-anchors the
  spanner to the only note at that tick (the RH on staff 1), dragging a
  `placement="below"` pedal into the gap. `ir_to_mxml/part.rs` now emits an
  **invisible rest** (`<note print-object="no">`, matching MuseScore's own export
  of empty staff bars) instead of a `<forward>` when a staff's sole voice is
  all-spacer *and* hosts directions (`anchor_spacers_as_rests`).
- **Pedal events placed after their note, not at it.** `\sustainOn`/`\sustainOff`
  are LilyPond post-events that occur at the **onset** of the note they follow,
  but the offset was read from `elapsed_in_measure` *after* that note's duration
  — so `s2\sustainOn` landed at beat 3 (offset 1/2) instead of the downbeat, and
  a release at a bar's end boundary spilled into the next measure. Added
  `WalkState.last_element_onset` (set in `push_voice_element`); the pedal handler
  now reads it. Pedal-downs now sit on the correct beat, aligned to staff-2 note
  onsets.

Net effect: `mscore3` re-export keeps **82/92** pedal starts on staff 2 (was the
majority re-anchored to staff 1), and a PDF render shows every **Ped./✱** below
the bass staff. 862 Rust tests (+ `pedal_events_attach_at_note_onset`,
`empty_lower_staff_bar_gets_anchor_rest_for_pedal`); fmt + clippy clean. The
remaining starts/stops land at mid-bar ticks with no LH note onset (pedal lane
rhythm ≠ LH rhythm) and would need offset-snapping to the nearest LH note — a
possible follow-up; they already render below the staff.

## 2026-06-14 — Fix multi-staff piano LY→XML: staves, dynamics, direction placement ✅

Branch `fix-piano-multistaff-directions`. Piano scores with `\new Dynamics`
lanes interleaved among the staves (repeats.ly, chopin_n.ly) converted to
MusicXML badly; pedal/dynamics also rendered in the wrong vertical lane. Five
coordinated fixes:

- **Direction staff/placement (IR + emit).** Added `Direction.staff` (`0` =
  unset, `#[serde(default)]`) and emit `<staff>` in `ir_to_mxml`'s
  `build_direction`. Content-based assignment for piano grand staves
  (`merge::assign_piano_direction_staff`): **pedal → bottom staff, below;
  dynamics/hairpins → staff 1, below (between staves)**; text/tempo stay above.
- **Dynamics treated as staves (the big one).** `merge_piano_staff_parts`
  counted every part in a `PianoStaff` as a staff, so the 3 `\new Dynamics`
  lanes in repeats.ly became staves (→ 3 `<staves>`, 342 measures, scrambled
  RH/LH). It now partitions real Staff parts from Dynamics-only parts
  (`part_is_dynamics_only`), uses the first **staff** as the base, scopes the
  bar-58 `unify_staff_time_signatures` to real staves, and folds the Dynamics
  lanes in as directions. repeats.ly → **2 staves, 164 measures**.
- **Dynamics dumped at the end.** `<< \silent \dynamics >>` (two spacer-only
  variable branches) concatenated instead of overlaying, so dynamics landed
  *after* the music and clamped to the last measure. `walk_parallel_music_staves`
  now wraps variable-ref children in the simultaneous-merge so spacer-only
  siblings overlay; `merge_spacer_by_duration` clamps overflow to the nearest
  in-range measure. repeats.ly dynamics now span **134 measures**, not 1.
- **Voice-number collisions.** `merge_piano_staff_parts` renumbered voices
  per-measure (`max+1`), so a voice drifted between numbers and collided across
  staves (chopin: 9 same-measure collisions, 127 cross-measure). Now each extra
  staff gets one global voice-number offset, applied consistently → 0 collisions.

repeats.ly / pedal.ly / chopin_n.ly all now emit 2 correctly-split staves with
directions distributed and pedal below the lower staff. 859 Rust tests
(+ `repeats_has_two_staves`, `repeats_dynamics_are_distributed_not_dumped`,
`repeats_pedal_below_lower_staff`, `direction_emits_staff_and_placement`);
fmt + clippy clean. chopin-specific grace/tuplet issues remain a follow-up.

- **Directions emitted inline per staff.** Measure-level directions were
  emitted in an upfront/trailing block (after a generic `<backup>`), so a pedal
  with `<staff>2</staff>` was anchored ambiguously and rendered above the lower
  staff's voice instead of below the staff. `ir_to_mxml/part.rs` now interleaves
  each direction **inline within its target staff's first voice** at the right
  beat (matching how notation software exports them, e.g. 33a-Spanners). All
  pedal directions now land in the lower-staff stream (after the staff-2
  `<backup>`) with `<staff>2</staff>` placement="below" → rendered below both
  staves. 860 tests (+ `repeats_pedal_emitted_in_lower_staff_stream`).

## 2026-06-13 — Epic E: ABC notation adapter ✅

Branch `epic-e-abc-adapter`. Adds ABC as a fourth interchange format (the first
new format of v1.0.0).

### EET1 — ABC → IR (`src/adapters/abc_to_ir.rs`)
Hand-written parser (`ToMusicAdapter` + `ToIrAdapter` via lower):
- Headers `X/T/C/M/L/K` (+ others → metadata.extra); `M:C`/`C|` symbols;
  `L:` unit length with the meter-derived default (1/16 if meter < 0.75 else
  1/8).
- Notes: explicit accidentals (`^ _ = ^^ __`), the standard octave convention
  (uppercase = MIDI 60–71, lowercase an octave up, `,`/`'` shift), fractional
  durations (`N`, `/`, `//`, `/N`, `N/M`).
- Key `K:` tonic + mode → fifths, including the church modes
  (dorian/mixolydian/…); rests, bar lines + repeats (`|: :| :: || |]`),
  chords `[...]`, ties `-`. Chord symbols `"..."`, decorations `!..!`, grace
  `{..}` and inline `[K:..]` fields are skipped gracefully.

### EET2 — IR → ABC (`src/adapters/ir_to_abc.rs`)
Emits header + body at `L:1/8`; renders pitch/duration/key/meter/barline/
chord/tie. v1 limitation: pitches keep only their explicit accidentals (the
key signature isn't used to re-spell), which is self-consistent on round-trip.

### EET3 — CLI + tests
- `.abc` wired into `convert` (input and `-f abc` output; lift on the way out).
- 3 `.abc` fixtures; `tests/abc_roundtrip.rs` (6 cases incl. parse→emit→parse
  pitch/duration identity, repeat preservation, ABC→LilyPond, ABC→MusicXML) +
  2 CLI tests. 17 unit + 8 integration tests total.

Verified by an adversarial 5-area workflow (pitch/octave, durations,
keys/meters, barlines, robustness over real folk-tune corpora). 855 Rust tests
green; fmt + clippy clean.

## 2026-06-13 — Epic F: dataset utilities (EFT1/EFT2/EFT4) ✅

Branch `epic-f-datasets-metrics` (continued). Adds the dataset/ML-pipeline
layer on top of the representations and metrics.

### New `Score.to_music_document()` binding
Exposes `lift_to_music` to Python so MusicXML/MXL/MIDI scores can be converted
to the Layer-1 Music tree the representations consume (`.pyi` updated).

### EFT1 — dataset classes (`src/lytk/datasets/`)
- `load_document(path)` loads `.ly`/`.ily` (direct) and `.xml`/`.musicxml`/
  `.mxl`/`.mid`/`.midi` (parse + lift) as a `MusicDocument`.
- `Dataset` base: `__len__`/`__getitem__` plus representation converters
  (`to_note_arrays`/`to_event_sequences`/`to_pianorolls`/`to_representation`),
  `metrics()`, `split()`, and lazy `to_pytorch_dataset()` /
  `to_tensorflow_dataset()` adapters (optional-dep imports).
- `FolderDataset` (recursive lazy file discovery) and `Subset`.
- The remote dataset (JSB Chorales downloader) is deferred — it needs network
  access and isn't sandbox-testable.

### EFT2 — splits + caching
- `Dataset.split(ratios, seed)`: deterministic, disjoint, remainder-safe
  partitioning into `Subset`s.
- `FolderDataset(cache_dir=...)`: on-disk `.npy` cache of converted
  representations, keyed by source file + representation + params.

### EFT4 — tests
`tests/test_datasets.py` (14 cases): loaders for every format, folder
discovery, representation conversion, metrics, splits (coverage/determinism),
and caching round-trip.

Epic F is complete bar the optional remote dataset. 830 Rust + 73 Python tests
green; fmt + clippy clean.

## 2026-06-13 — Epic F: objective metrics (EFT3) 🟡

Branch `epic-f-datasets-metrics`. Begins Epic F (datasets & metrics) with the
objective-metric core.

### EFT3 — objective metrics
`src/representations/metrics.rs` (modeled on `muspy.metrics`, operating on a
`NoteArray`):
- `n_pitches_used`, `n_pitch_classes_used`, `pitch_range`,
  `pitch_class_histogram` (normalised 12-bin), `pitch_entropy`,
  `pitch_class_entropy`, `polyphony`, `polyphony_rate`, `empty_beat_rate`,
  `pitch_in_scale_rate`, `scale_consistency`, `groove_consistency`. "No notes"
  cases return `NaN`, matching muspy.
- PyO3 `compute_metrics(doc, resolution, measure_resolution) -> dict` + `.pyi`
  stub + `__init__` re-export.
- 7 Rust unit tests (hand-computed values + empty/NaN edges) + 3 pytest cases.
- **Adversarially verified against muspy** via a 6-group workflow (counts,
  histogram/entropy, polyphony, empty-beat, scale, groove): **0 discrepancies**
  — including the critical `np.roll` scale-mask direction (`rem_euclid` matches
  NumPy) and the inclusive beat-marking / `+1` measure-count edges.

830 Rust + 59 Python tests green; fmt + clippy clean. Next: EFT1/EFT2
(dataset classes, splits, caching, torch/tf adapters).

## 2026-06-13 — Epic D complete: numpy/PyO3 interop (EDT4) ✅

Branch `epic-d-ml-representations` (continued). Exposes the three
representations to Python as numpy arrays, completing Epic D.

### EDT4 — numpy interop
- Added the `numpy` crate (0.22.1) — verified it compiles and runs under the
  project's `pyo3` `abi3-py39` + `extension-module` setup (a `maturin develop`
  abi3 wheel builds and imports cleanly).
- New PyO3 functions in `lib.rs` (operating on `MusicDocument`):
  `to_note_array`/`from_note_array` (`(N, 4)` int32 — onset, duration, pitch,
  velocity), `to_event_sequence`/`from_event_sequence` (1-D int64 codes),
  `to_piano_roll`/`from_piano_roll` (`(T, 128)` uint8). Decoders rebuild a
  `MusicDocument`; bad shapes raise `ValueError`.
- `.pyi` stubs (with `numpy.typing` annotations), `lytk.__init__` re-exports,
  and `numpy>=1.21` added as a Python runtime dependency.
- Verified end-to-end: `maturin develop --release` + `tests/test_representations.py`
  (12 pytest cases — shapes, dtypes, values, round-trips, error cases). Full
  Python suite now 56 tests; Rust 823; fmt + clippy clean.

**Epic D is complete** (EDT1–EDT5). All three muspy-style representations
(note-array, event-sequence, piano-roll) round-trip through the Music tree and
are available in both Rust and Python. Remaining v1.0.0 work: Epic E (ABC),
Epic F (datasets/metrics), Epic G (distribution).

## 2026-06-13 — Epic D: piano-roll representation (EDT3) 🟡

Branch `epic-d-ml-representations` (continued). Completes the three core
representations (EDT5 round-trip coverage now done); only EDT4 (numpy/PyO3
interop) remains in Epic D.

### EDT3 — piano-roll representation
`src/representations/piano_roll.rs`:
- `PianoRoll { resolution, num_steps, encode_velocity, data }` — a dense,
  row-major `T × 128` matrix (`data[t*128 + pitch]`), velocity-valued or
  binary. `cell(t, pitch)` and `shape()` accessors.
- `to_piano_roll(&NoteArray, encode_velocity)` fills `[onset, onset+duration)`
  of each pitch column; `from_piano_roll` reconstructs notes from contiguous
  nonzero runs per column (velocity read at the run start).
- Distinct-pitch and gap-separated material round-trips exactly; adjacent
  same-pitch notes merge into one held note (the classic piano-roll
  limitation — documented and tested).
- 8 tests: single note, chord columns, distinct-pitch round-trip, gap
  round-trip, repeated-pitch merge, binary mode, end-of-roll note, empty.

All three representations compose through the note-array (shared resolution).
823 Rust tests green; fmt + clippy clean. Next: EDT4 (numpy/PyO3 + `.pyi`).

## 2026-06-13 — Epic D: event-sequence representation (EDT2) 🟡

Branch `epic-d-ml-representations` (continued). Adds the event-based
representation on top of EDT1's note-array.

### EDT2 — event-based representation
`src/representations/event_sequence.rs`:
- `EventSequence { codes, resolution, max_time_shift, velocity_bins,
  encode_velocity }` and `EventOptions`. Performance-RNN-style vocabulary
  (muspy-compatible), documented in the module header and via `event_name` /
  `vocab_size`: note-on `0..128`, note-off `128..256`, time-shift
  `256..256+S` (advance `code−256+1` steps, large shifts decomposed),
  velocity-set `256+S..256+S+V` (quantised into `V` bins).
- `to_event_sequence(&NoteArray, &EventOptions)` builds timed `(time, code)`
  events, stable-sorts, and inserts decomposed time-shifts; velocity-set is
  emitted only on change.
- `from_event_sequence(&EventSequence) -> NoteArray` decodes with FIFO
  note-off matching and a running velocity. Onset/duration/pitch round-trip
  exactly; velocity is banded (exact at bin centres).
- 7 tests: exact event codes, time-shift decomposition, melody/chord
  round-trips, velocity banding, `encode_velocity=false`, vocab size.

Encoding/decoding compose through the note-array, so the resolution is shared.
815 Rust tests green; fmt + clippy clean. Next: EDT3 (piano-roll).

## 2026-06-13 — Epic D start: note-array representation (EDT1) 🟡

Branch `epic-d-ml-representations`. Begins the ML half of v1.0.0 — the
muspy-style symbolic representations. New `src/representations/` module.

### EDT1 — note-based representation
`src/representations/note_array.rs`:
- `NoteRow { onset, duration, pitch, velocity }` and `NoteArray { resolution,
  notes }` (serde-serialisable). Time is in integer steps; `resolution` =
  steps per quarter note (default 480).
- `to_note_array(doc, resolution)` walks the Layer-1 Music tree to absolute
  time: unfolds repeats (with `\alternative` voltas), resolves simultaneity,
  grace notes (zero-time, share the next onset) and tuplets (via
  `actual_duration`), and maps a running dynamic to velocity through the shared
  `dynamics_velocity` map. Rows sorted by `(onset, pitch, duration, velocity)`.
- `from_note_array(arr)` reconstructs a Music tree (each note a parallel
  `Skip(onset)·Note(duration)` branch) that re-flattens to the same rows —
  onset/duration/pitch exact; velocity exact at the default, banded otherwise.
- 11 unit tests: melody, rests/skips, chords, overlapping voices, tuplets,
  grace, dynamics→velocity, repeat + alternative unfolding, round-trip.

Per the roadmap decision, representations go through the Music tree (not the
measure-based Score), reusing exact `Frac` durations. 808 Rust tests green.

Next: EDT2 (event sequence) and EDT3 (piano-roll) share this flattening;
EDT4 adds numpy/PyO3 interop.

## 2026-06-13 — Close the 5 remaining open conversion bugs ✅

Branch `fix-pedal-bar58-and-bugs` (continued). Cleared every confirmed-but-open
bug left from the multi-agent hunt; 797 Rust tests green (up from 790).

- **Score-path `\repeat volta N` count** — was hardcoded to 2. Added
  `Barline.repeat_times`, threaded it through the LilyPond parser
  (`modifiers.rs`), MusicXML import/export (`<repeat times>`), the Score-path
  emitter (`emit.rs`), and the lift pass so the count survives all three
  round-trips. Un-ignored `ly_to_ly_score_preserves_volta`.
- **Two-note tremolo emission** — a `<tremolo type="start/stop">` pair was
  dropped in Score→LY. `emit_voice_elements` now does a 2-element lookahead and
  emits `\repeat tremolo N { a b }` (unit `1/2^(marks+2)`, `N = span/(2·unit)`).
- **Multi-staff (PianoStaff) lyrics** — the lyric variable was emitted but never
  referenced. The lyric-bearing staff's voice is now named and `\lyricsto`-ed;
  lyric extraction is staff-scoped (`lyric_staff` + a staff filter on
  `extract_lyrics`) so the syllable stream aligns with that staff only.
- **Cross-staff voice duplication** — `voice_matches_staff` matched every staff a
  voice touched, so a voice spanning two staves was emitted (and played) twice.
  A voice is now assigned to a single *primary* staff (its first staff-bearing
  element); notes are preserved, not duplicated.
- **MIDI conductor track** — tempo/time/key were read from `parts()[0]` only, so
  a meter declared solely on an inner staff (e.g. example.ly's Corno) was lost,
  including the per-measure tick advance. `build_conductor_track` now aggregates
  per measure index across all parts and advances by the unified meter.

Docs: README known-limitations trimmed to the one genuine remaining gap
(cross-staff `\change Staff` beaming); test counts refreshed.

## 2026-06-12 — Fix pedal.ly bar-58 drift + 13 conversion bugs (multi-agent bug hunt) ✅

Branch `fix-pedal-bar58-and-bugs` (stacks on the clef fix). Fixes the deferred
PianoStaff time-signature bug plus 13 further bugs found by an adversarially
verified multi-agent audit. All 790 Rust tests green; the LY→LY fidelity
scoreboard moved from 33/35 to **35/35** (baselines bumped in
`tests/fidelity.rs`).

### The pedal.ly bar-58 fix (4 coordinated changes)
1. **PianoStaff time-signature unification** — `\time` goes to the score-shared
   Timing context, so a staff omitting changes its sibling declares (pedal.ly's
   LH omits the RH's `\time 4/4` sections) must be re-barred. New
   `unify_staff_time_signatures` (`ly_to_ir/merge.rs`) merges the per-staff
   timelines by absolute position and re-bars divergent staves; called from
   `merge_piano_staff_parts` (`walk.rs`).
2. **Position-aware resplit** — `resplit_measures_with_time_changes` now tracks
   each element's absolute time, so sparse voices (a 2nd voice present only in
   some measures) land in the right bars instead of being packed from zero
   (the flaw that sank the earlier `resplit_measures_to_match` attempt).
3. **Duration `*N/M` carry-forward** — LilyPond remembers the scale factor as
   part of the duration (`a32*8/7( e a …` ⇒ all seven notes are 1/28), the
   parser didn't, shifting the RH 1/56 per septuplet run.
4. **`\override` swallowed a bar** — a 3+-component property path
   (`Staff.NoteCollision.merge-differently-dotted`) parses as one
   `assignment_lhs` node that `consume_override` didn't recognise; its
   skip-unknown fallback then consumed the following `<< {} \\ {} >>` bar
   (3×3/8 lost in pedal.ly's LH). Also: phantom extra measure from
   `<< { v1 } \context Voice = "1" { v2 } >>` (first branch's trailing bar was
   left pending during the sibling merge).

Tests: `pedal_piano_staff_bars_aligned_across_staves`,
`piano_staff_time_unification_minimal` (`tests/semantic_roundtrip.rs`),
`test_duration_scale_carries_forward`, `test_override_with_property_path_…`,
`test_parallel_context_voice_no_phantom_measure` (`ly_to_ir/tests.rs`).

### Other bugs fixed (finder → verifier confirmed, then TDD'd)
- **`\addlyrics` inside `<< … >>` injected phantom notes** — the lyric block
  fell through to the music walker, so syllables that are valid pitch names
  became notes (example.ly +9, example2.ly +9 — the whole fidelity-gate gap).
  `walk_parallel_music_staves` now mirrors the score-level handler.
- **`\breve`/`\longa`/`\maxima` silently mis-read** as the previous duration
  (`consume_duration` only looked for integers).
- **Compound `\time 3+2/8` mis-parsed as 2/8** — the grammar splits it into
  `3` `+` `2/8`; the handler now collects the leading addends.
- **`\key` tonic hardcoded in Nederlands** — `\key fis \major` under
  `\language "english"` doesn't compile; `key_to_ly` now spells the tonic via
  the emitted language's `pitch_name`.
- **Header strings unescaped** — embedded `"` produced uncompilable LilyPond;
  new `escape_ly_string` applied to header fields and instrument names.
- **Duplicate part variables for ids `P0`/`P1`** — `index_to_alpha(0) ==
  index_to_alpha(1)`, so one part shadowed the other; `part_var_name` now uses
  a bijective suffix (`n + 1`).
- **MusicXML mid-measure directions snapped to beat 1 on round-trip** — import
  stored the position only in `offset` (divisions) but export reads
  `offset_frac`; import now sets both.
- **Grace notes lost their flag in Music→Score lowering** (`lower/walk.rs`
  TODO) — they came out as regular zero-advance notes; `TimedEvent::Note/Chord`
  now carry `grace: Option<bool>` through to `is_grace`/`grace_slash`.
- **MIDI import serialized chords** — simultaneous note-ons with equal
  start/end now import as `Chord`s instead of sequential notes.
- **MIDI notes crossing a barline lost their remainder** — now split at the
  boundary and tied (`tie start` / `tie stop`), re-queued into the next bar.

### Known issues (confirmed, not yet fixed)
- Score-path `ir_to_ly` hardcodes `\repeat volta 2` (Music path preserves N);
  `ly_to_ly_score_preserves_volta` still `#[ignore]`d.
- Two-note tremolo from MusicXML is dropped in Score→LY emission.
- PianoStaff lyrics: variable emitted but never referenced in `\score`.
- A cross-staff voice is duplicated into every staff it touches (ir_to_ly).
- MIDI export conductor track reads tempo/time/key from part[0] only.

### Docs
README refreshed (chordmode/figuremode are implemented; MIDI is always
compiled, not optional; real test counts 450 unit + 340 integration + 44
Python; added Known-limitations section); CLAUDE.md test counts fixed.

## 2026-06-08 — Fix missing per-staff clefs in piano scores (pedal.ly) ✅

Branch `fix-pedal-clefs` (stacks on the example-bars fix).

### Clef fix
LilyPond leaves the default clef (treble) implicit, so a piano part whose upper
staff has no explicit `\clef` recorded no clef for it. MusicXML then emitted a
single clef with no `number=`, and the upper staff rendered with the wrong clef
(pedal.ly showed only a bass clef). New `ensure_staff_clefs` post-process fills
the first measure with a treble clef for any staff of a multi-staff part that
has none — so each staff gets a numbered `<clef>` (pedal.ly now emits
`<clef number="1">` G2 treble + `<clef number="2">` F4 bass). Defaulting a
missing staff to treble is also correct when that staff changes clef later.

Test: `pedal_piano_clefs_per_staff` (`tests/semantic_roundtrip.rs`).

### Known issue — bar-58 left-hand shift (diagnosed, not yet fixed)
pedal.ly's two hands are separate variables (`voicea` RH / `voiceb` LH). The RH
declares `\time 4/4` sections; the LH never does. In a PianoStaff the time
signature is *shared*, but each staff is pre-parsed independently, so the LH
content is barred without the 4/4 changes and under-fills those bars — by the
4/4 section the LH drifts relative to the RH (e.g. IR m70 is a 4/4 bar with the
RH full but the LH only half-full). `merge_piano_staff_parts` merges staves by
measure index, which assumes aligned boundaries. A proper fix needs a
time-signature-unification + re-bar pass across PianoStaff staves; the existing
`resplit_measures_to_match` (built for spacer/note alignment) does not handle
the multi-voice piano case cleanly (an attempt made other bars worse), so it is
deferred to a dedicated change.

## 2026-06-08 — Fix bar-splitting drift from grace notes (example.ly / example2.ly) ✅

Branch `fix-example-bars` (stacks on Epic C). Fixes wrong durations / bar
splitting when converting example.ly (and example2.ly) to MusicXML.

### Root cause
`voice_element_duration` (`ly_to_ir/merge.rs`) returned a grace note's *notated*
duration. In example.ly only the Corno staff carries `\time 4/4`; the other 5
staves have none, so `synchronize_time_signatures` resplits them to match the
Corno's measure durations. The resplit's position accounting counted each
appoggiatura/grace eighth toward the bar boundary, so every barline after a
grace note drifted — measures that should be 4/4 came out as 7/8, the next as
1/4, etc., and parts disagreed on bar lengths.

### Fix
`voice_element_duration` now returns 0 for grace notes (they never consume
measure time). This is the single source of truth for all measure-position math
(`measure_voice_duration`, the synchronize/resplit split loop, timeline
building), so all bar splitting is now grace-aware.

### Result
- example.ly → MusicXML: all 6 parts, **0 irregular bars** (full 4/4 bars + the
  legitimate cadenza half-bar). Was: 2–11 broken bars per part.
- example2.ly movement 1: all parts consistent. Movement 2 (multi-meter:
  4/4, 3/2, 6/8) consistent on all interior bars.

### Tests (`tests/semantic_roundtrip.rs`, `tests/common/mod.rs`)
- `example_bars_consistent_across_parts`, `example2_bars_consistent_across_parts`:
  assert every part agrees on per-measure durations (the bug made them disagree).
- Known remaining edge (separate, lower priority): a movement's *final* bar can
  carry ragged trailing content the resplit dumps into the last measure
  (excluded from the example2 interior-bar check).

## 2026-06-08 — Epic C: semantic round-trip quality gate ✅

Branch `epic-c-semantic`. Upgrades the test bar from "parses / non-empty" to
*semantic fidelity*, and the scoreboard immediately exposed (and let us fix) two
real CLI LY→LY bugs.

### ECT1 — signature/comparator library (`tests/common/mod.rs`)
- `signature(&Score) -> Sig` summarizes musical content: pitches (MIDI),
  note/rest counts, dynamics, articulations, lyrics, harmonies, figured bass,
  ties/slurs, time signatures. `pitch_multiset`/`sorted_dynamics` give
  order-independent comparisons. Shared across test binaries via `mod common`.

### ECT2 — per-fixture semantic round-trip suite (`tests/semantic_roundtrip.rs`)
- Macro-generated named tests assert pitch-multiset + note-count survive
  LY↔IR↔LY (Music path) and XML↔IR↔XML for representative fixtures (pedal,
  chopin, repeats, relative-repeat, …; XML pitches/chords/lyrics/repeats/grace),
  plus a dynamics-preservation check.

### ECT3 — fidelity scoreboard gate (`tests/fidelity.rs`)
- Round-trips every fixture and tallies note-count + pitch-multiset preservation
  per direction, gating on a committed baseline (non-decreasing fidelity). Runs
  in CI via `cargo test`. Current: **XML 152/152**, **LY 33/35**.

### Bugs surfaced & fixed by the scoreboard
- **Top-level music not parsed:** the Music emitter emits `<< \new Staff … >>`
  with no `\score` wrapper, but `walk_program` only handled
  `escaped_word`/`expression_block`/`assignment_lhs` — so re-parsing emitted LY
  yielded **0 notes** for complex fixtures (chopin, example, pedal…). Added
  top-level `parallel_music` and `named_context` handlers (LY note-count
  fidelity 22 → 33/35).
- **Relative octaves without `\relative`:** the Music-path emitter emitted
  relative octave marks (when the source used `\relative`) but no `\relative {`
  wrapper, so octaves shifted on re-parse. Now always emits absolute pitches —
  unambiguous and round-tripping (LY pitch fidelity 13 → 33/35).

### Tests
- `tests/common/mod.rs`, `tests/fidelity.rs` (new); `tests/semantic_roundtrip.rs`
  extended. Full suite green, clippy clean, audit 0 errors / 0 panics.

## 2026-06-08 — Epic B complete: chordmode, figuremode robustness, partial ✅

Branch `epic-b-finish`. Finishes the remaining Epic B conversion-fidelity tasks
(EBT3/EBT4/EBT6), all TDD. Epic B (EBT1–EBT6) is now done.

### EBT3: `\chordmode` import → Harmony IR
- New `src/adapters/ly_to_ir/chord_mode.rs`: text-based chordmode tokenizer
  (robust against `maj7`/`m7.5-` qualities, `/e` and `/+e` bass, and `_"..."`
  markup). Uses `parse_pitch_name` so roots are language-aware (e.g. German `h`).
  `ly_quality_to_kind` mirrors `harmony_kind_to_ly` so chords round-trip.
- Harmonies are collected from `\new ChordNames \chordmode { … }` (inline or via
  a chordmode variable) into `state.pending_harmonies` and distributed onto the
  first content-bearing part's measures at score-block assembly (mirrors the
  lyrics pending mechanism, so ChordNames-before-Staff ordering works).
- Chordmode variables are still also parsed as music, so `\context Voice \var`
  keeps rendering notes (no regression to `chord-names-bass.ly`).

### EBT4: `\figuremode` robustness
- `parse_figure_chord` now consumes a *run* of accidental punctuation:
  `!`→natural, `++`→double-sharp, `--`→double-flat (was: single `+`/`-` only,
  dropping naturals and doubles). `figure_to_ly` emits `!`/`++`/`--` so they
  round-trip; MusicXML passes the suffix string through.

### EBT6: `\partial` in multi-movement contexts
- `state.metadata.partial_duration` was shared across `\score` blocks, so a
  pickup in movement 1 leaked into later movements (wrongly marking their first
  measure implicit). Reset it at the start of each score block.

### Tests
- `tests/semantic_roundtrip.rs`: chordmode parse + round-trip, `\partial`
  no-leak across movements. `ly_to_ir/tests.rs`: figuremode natural + double
  accidentals. Full suite green (437 lib + others), clippy clean, audit still
  0 errors / 0 panics over 195 fixtures.

## 2026-06-07 — Epic B2: repeat/volta round-trip (Music path) ✅

Branch `epic-b2-repeats`. Makes `\repeat volta` + `\alternative` survive LY→LY
(the CLI path), which previously flattened repeats to linear notes.

### Parser fix (`ly_to_ir/modifiers.rs`)
- `consume_repeat` now flushes the repeat body (`state.flush_measure()`) before
  parsing `\alternative`. Without this, the body's final measure shared an index
  with the first alternative, so `consume_alternatives` mismarked the body as
  alternative 1 and the `RepeatForward` marker was overwritten/lost. This also
  improves the Score (and thus MusicXML/MIDI) representation of voltas.

### Lift reconstruction (`ir/lift.rs`)
- `lift_measures` now detects repeat groups (forward-repeat barline → body →
  volta endings → optional backward-repeat close) and rebuilds `Music::Repeat`
  with a `Sequential` body and `Sequential` alternatives. The Music-path emitter
  already renders `Music::Repeat` as `\repeat volta N { … } \alternative { … }`.
- Structural repeat/volta barlines are suppressed inside the group (represented
  by the wrapper); the redundant empty backward-repeat close measure is dropped.
- Per-measure emission refactored into `lift_one_measure`; helpers added
  (`is_repeat_forward/backward`, `is_alternative_start/stop`, `is_empty_repeat_close`).

### Scope
- Single-staff parts (`lift_measures`). Multi-staff (PianoStaff) repeats and the
  Score-path `ir_to_ly` emitter are still TODO.

### Tests (`tests/semantic_roundtrip.rs`)
- volta round-trip (body + both alternatives), simple no-alternative repeat, and
  a double round-trip stability check (re-parse the emitted LY). 9 passing, 1
  ignored (Score-path volta).

### Also: fixed the long-standing double-flat transpose bug (`ir/pitch.rs`)
- `Pitch::transposed` computed the target octave with truncating division
  (`target_midi / 12`), which disagrees with the floored chroma (`rem_euclid`)
  for negative MIDI numbers. A low pitch (e.g. a double-flat transposed far down)
  therefore round-tripped to the wrong octave. Switched to `div_euclid`.
- This clears the 2 previously-failing proptests (`pitch_transpose_roundtrip`,
  `pitch_transpose_adds_semitones`) that were flaking CI nondeterministically
  (random proptest seeds). **Full suite is now green** (20/20 proptests, verified
  at 2000 cases × 3 runs).

## 2026-06-07 — Epic B/C: conversion fidelity (lyrics, MIDI dynamics) + semantic test harness 🟡

Branch `epic-b-c-fidelity`. Test-first: new `tests/semantic_roundtrip.rs` asserts
*meaningful content* survives conversion (not just "parses").

### EBT1: Lyrics in IR→LY ✅
- **Music path** (`ir_to_ly/music_emit.rs`): previously `Annotation::Lyric` was a no-op, so
  LY→LY (the CLI path) silently dropped all lyrics. Now collects lyric syllables per verse
  from a Staff/Voice context's notes and emits `\addlyrics { ... }` after the block.
- **Parser** (`ly_to_ir/walk.rs`): added `\addlyrics` support in `walk_score_block` —
  parses the following lyric block and attaches syllables to the preceding music's part.
- Score path already emitted lyrics (`\new Lyrics \lyricsto`); verified for XML→LY.

### EBT5: MIDI velocity ↔ dynamics ✅
- New shared `adapters/dynamics_velocity.rs`: `dynamic_to_velocity` / `velocity_to_dynamic`.
- **Export** (`ir_to_midi.rs`): running velocity updated by note/chord dynamic marks
  (was a fixed 80 for everything).
- **Import** (`midi_to_ir.rs`): note velocity quantized to the nearest dynamic; a mark is
  attached only when the band changes (avoids spamming every note).

### EBT2: Repeat/volta round-trip — diagnosed, deferred 🟡
- Root cause: the LY parser stores `\repeat volta` as Score repeat-barlines + volta endings
  and never builds `Music::Repeat`; `lift.rs` doesn't reconstruct it, so LY→LY flattens
  repeats to linear notes (no data loss, structure lost). Needs a lift→`Music::Repeat`
  pass. Characterizing tests left `#[ignore]` in `semantic_roundtrip.rs`.

### Tests
- `tests/semantic_roundtrip.rs`: 6 passing (lyrics ×5, MIDI dynamics ×1), 2 ignored (volta).
- Full suite green except the 2 pre-existing double-flat transpose proptest failures.

## 2026-06-07 — v1.0.0 roadmap review + Epic A (Stabilization & Baseline) ✅

**Goal:** Review references (added `muspy` as a key symbolic-music-for-ML reference) and the
roadmap, assess current conversion status, and define a reviewed roadmap to a v1.0.0 release.

### Reviewed roadmap
- Rewrote the forward-looking sections of [`docs/roadmap.md`](roadmap.md) into a **v1.0.0
  milestone** themed "LilyPond as a first-class symbolic-music-for-ML format", with 7 epics:
  A Stabilization, B Conversion Fidelity, C Semantic Round-Trip Test Bar, D ML
  Representations (note-array/event/piano-roll + numpy), E ABC adapter, F Datasets & Metrics,
  G Distribution. MEI/Humdrum, audio synthesis, and music21-parity MIR deferred past v1.0.0.

### Epic A: Stabilization & Baseline
- **EAT1:** Resolved unresolved git merge conflicts blocking the build —
  `ly_to_ir/consume.rs` (kept the bow/harmonic articulation superset: `\upbow \downbow
  \flageolet \open \snappizzicato`) and `ly_to_ir/merge.rs` (whitespace only).
- **EAT2:** Captured baseline — 435 lib + 19 CLI + 208 fixture_regression pass; 18/20 proptest
  (2 known double-flat transpose failures, pre-existing).
- **EAT3:** Added `muspy/` to the `CLAUDE.md` reference table.
- **EAT4:** Fixed stale "feature-gated behind `midi`" wording in `docs/import-export.md`
  (the gate was removed in Epic 4).
- **EAT5:** New `tests/fixture_audit.rs` — runs the full convert matrix (read ly/xml/mxl/midi
  → IR, then IR → ly/xml/midi) over all 195 fixtures, catching panics and tallying errors per
  stage. Baseline: **0 errors, 0 panics**. This is the running scoreboard; semantic fidelity
  loss (lyrics, dynamics, repeats) is *not* yet caught here and is the focus of Epic C.

### Next up
- **Epic B + C:** conversion fidelity (lyrics IR→LY, repeat/volta round-trip, `\chordmode`
  import, MIDI velocity↔dynamics) developed test-first against a new semantic round-trip bar.

## 2026-03-21 — Fix `<<...>>` simultaneous block merging in repeats.ly

**Goal:** Fix `repeats.ly` (Scott Joplin's "Bethena") producing wrong MusicXML output — RH/LH measure count mismatch (164 vs 172), and `<<...>>` without `\\` blocks being concatenated instead of merged.

### Bug 1: `<<...>>` simultaneous music (no `\\`) not merged — children appended sequentially
- **Root cause:** `walk_parallel_music_staves` handled voice-separating `<<...\\...>>` blocks but not plain `<<...>>` simultaneous blocks. Children were walked sequentially, appending measures instead of overlaying them in time.
- **Fix:** Added `merge_simultaneous_block` function in [walk.rs](src/adapters/ly_to_ir/walk.rs) that tracks a `block_baseline` measure count at entry. For each sibling child after the first, it saves/restores walk state, walks the child, then merges newly added measures with existing sibling measures using spacer merge functions.

### Bug 2: `s1*3/4*3` double multiplier only consuming first `*`
- **Root cause:** `consume_duration_scale` was called once for the `*3/4` fractional scale, but the second `*3` (integer repeat count) wasn't consumed. `s1*3/4*3` produced 1 spacer measure instead of 3.
- **Fix:** In [music.rs](src/adapters/ly_to_ir/music.rs), added a second `consume_duration_scale` call after a fractional scale to handle the integer repeat multiplier. Applied to both `s` (spacer) and `R` (multi-measure rest) handlers.

### Bug 3: `\bar`/`\break`/`\pageBreak` attaching to wrong measure when voice has unflushed content
- **Root cause:** These handlers checked `state.current_measure.is_none()` to decide whether to attach to the last existing measure, but didn't check `state.current_voice.is_empty()`. When notes were in `current_voice` (not yet flushed to a measure), the barline was attached to the previous measure instead of the current one.
- **Fix:** Added `&& state.current_voice.is_empty()` to the condition in [music.rs](src/adapters/ly_to_ir/music.rs).

### Bug 4: Rest-only blocks (with `r4\fermata`) not treated as spacer-like for merge
- **Root cause:** `measures_are_spacer_only` returns false for regular rests (non-spacer). In `segueFourLH` and `outroLH`, a block like `{ s1*3/4*3 s2 r4\fermata }` or `{ \barRest | s4 r r | ... }` contains regular rests, so both sides of the `<<...>>` were treated as "real content" and concatenated instead of merged.
- **Fix:** Added `measures_have_no_pitched_content` function in [merge.rs](src/adapters/ly_to_ir/merge.rs) that allows regular rests but rejects notes/chords. Used as a fallback in `merge_simultaneous_block` when neither side is pure spacer.

### Cleanup
- Removed debug `eprintln!` statements from state.rs and walk.rs
- Removed unused `flush_pending_content` and `consume_duration_multiplier` functions
- Zero compiler warnings, zero clippy warnings

### Results
- `repeats.ly` output: RH and LH both have 164 measures (was 164 vs 172)
- Double barline correctly at end of measure 8
- LH first bar contains `a8 g4 b8 a4` (measure 3, after 2 intro rests — matching source)
- All 723 tests pass (435 lib + 61 round_trip + 208 fixture_regression + 19 CLI)
- pedal.ly regression: fixed

## 2026-03-20 — Bug fixes: LilyPond→MusicXML conversion (pedal.ly, example2.ly) ✅

**Goal:** Fix 5 bugs in the `ly_to_ir` adapter affecting pedal.ly and example2.ly conversions.

### Bug 1: `\markup` variable definitions leaking into music parsing
- **Root cause:** `walk_program` variable definition handler didn't recognize `\markup`/`\markuplist`, causing the following expression_block to be parsed as music (injecting a spurious F pitch).
- **Fix:** In [walk.rs](src/adapters/ly_to_ir/walk.rs), detect `\markup`/`\markuplist` and skip the entire definition.
- **Result:** First note of pedal.ly right hand is now correctly A.

### Bug 2: Dynamics dropped on spacer rests
- **Root cause (multi-layer):**
  1. `"s"` spacer rest handler discarded attachments (`_attachments`)
  2. `attach_dynamic` didn't handle `VoiceElement::Rest`
  3. `Rest` struct lacked `dynamics`/`wedges` fields
  4. MusicXML emitter didn't emit spacer rest dynamics
  5. Spacer merge functions didn't propagate rest-element dynamics
- **Fix:** Added `dynamics`/`wedges` fields to `Rest`; spacer handler uses them; `attach_dynamic` handles rests; `ir_to_mxml` emits them; merge functions propagate them.
- **Result:** pedal.ly dynamics: 8, wedges: 154.

### Bug 3: Pedal placement missing `below`
- **Root cause:** Pedal `Direction` created without `placement: Placement::Below`.
- **Fix:** Added `placement: Placement::Below` in [music.rs](src/adapters/ly_to_ir/music.rs).
- **Result:** 173 pedal directions with `placement="below"`.

### Bug 6: Pedal events at wrong measure positions (all at beat 1)
- **Root cause (two-part):**
  1. `Direction` struct had no fractional offset field — pedal events were pushed with `offset=0` regardless of when `\sustainOn`/`\sustainOff` occurred.
  2. `merge_spacer_by_duration` in [merge.rs](src/adapters/ly_to_ir/merge.rs) distributed all directions from a spacer measure to the single target measure at `spacer_pos`, ignoring each direction's individual absolute position. When the pedal variable has no `\time` command, all its events land in one big spacer measure (`spacer_pos=0`), so they all ended up in P2 measure 1.
- **Fix:**
  - Added `offset_frac: Frac` to `Direction` in [direction.rs](src/ir/direction.rs); set it to `state.elapsed_in_measure` when parsing pedal events in [music.rs](src/adapters/ly_to_ir/music.rs).
  - In `ir_to_mxml` [part.rs](src/adapters/ir_to_mxml/part.rs): directions with `offset_frac > 0` are emitted after a backup+forward sequence to the correct position.
  - In `merge_spacer_by_duration`: each direction is now distributed individually to the target measure containing `spacer_pos + dir.offset_frac`, using a per-direction binary search over `target_boundaries`.
- **Result:** Pedal start/stop events fan out across ~100 measures with correct within-measure positions.

### Bug 4: Scrambled measure numbers / wrong bar content in lower staff
- **Root cause:** `walk_parallel_music_voices` flushed pending voice content (accumulated before a `<< \\ >>` block) AFTER appending the merged parallel block result. This caused measure ordering to be wrong (e.g., m#5 before m#4) and made measure numbers appear scrambled (1, 3, 5, 4, 6, 5…).
- **Fix:** In [walk.rs](src/adapters/ly_to_ir/walk.rs), flush complete pending voice content BEFORE saving state and processing branches, so it's appended to part.measures in the correct order.
- **Result:** Measure numbers sequential; bar 51 has correct 2-voice content.

### Bug 5: Bass part (P4) has 443 measures instead of 62 in example2.ly
- **Root cause (two-part):**
  1. `resplit_measures_to_match` flattened all voices into one, losing multi-voice structure.
  2. When `\forma` (62 spacer measures with time sigs) was merged into `\Ibcn` (443 measures of real music), the existing 443-measure structure was preserved instead of being resplit.
- **Fix 1:** Rewrote `resplit_measures_to_match` in [merge.rs](src/adapters/ly_to_ir/merge.rs) to use per-voice `BTreeMap` streams, preserving voice structure.
- **Fix 2:** In [state.rs](src/adapters/ly_to_ir/state.rs), when a spacer has `has_own_time_sigs=true` and real music has more measures, resplit the real music to match the spacer's authoritative boundaries. Also removed redundant `merge_spacer_measures` call after `resplit_measures_to_match` (directions were being doubled, causing tempo count test failure).
- **Result:** P4 has exactly 62 measures.

### Test counts
- Total: 61 integration tests, all passing (proptest failures pre-existing, unrelated)

## 2026-03-20 — Epic 4c: Replace quick-xml with musicxml crate ✅

**Goal:** Switch all MusicXML I/O from manual quick-xml SAX parsing / Writer event emission + zip MXL handling to the strongly-typed `musicxml` crate (v1.1.2), which provides a full MusicXML 4.0 data model with native MXL support.

### E4cT1: Rewrite `mxml_to_ir` reading path
- `convert_file()` now calls `musicxml::read_score_partwise()` which handles both `.xml` and `.mxl` natively
- `convert_str()` uses `musicxml::read_score_data_partwise()` for in-memory XML parsing
- Replaced manual XmlNode DOM walking with direct traversal of typed `musicxml::elements::ScorePartwise` structs
- Deleted `src/adapters/mxml_to_ir/helpers.rs` (XmlNode, parse_xml helpers no longer needed)
- All 143 XML + 10 MXL fixture tests pass unchanged

### E4cT2: Rewrite `ir_to_mxml` writing path
- Replaced `quick_xml::Writer` event emission with `musicxml::elements::ScorePartwise` struct construction
- `convert()` serializes via `musicxml::write_partwise_score_data()`, returns UTF-8 string
- `write()` detects `.mxl` extension and uses `musicxml::write_partwise_score()` with native MXL compression
- Rewrote all 6 source files: `mod.rs`, `score.rs`, `part.rs`, `note.rs`, `direction.rs`, `helpers.rs`
- Removed `W` type alias and `Writer<Cursor<Vec<u8>>>` machinery

### E4cT3: Cleanup
- Deleted `src/adapters/mxl_zip.rs` — musicxml crate handles MXL natively
- Removed `pub mod mxl_zip` from `src/adapters/mod.rs`
- Removed `AdapterError::Xml`, `AdapterError::XmlAttr`, `AdapterError::Zip` error variants
- Removed `quick-xml` and `zip` dependencies from `Cargo.toml`
- Updated `tests/fixture_regression.rs` to use `MxmlToIrAdapter::convert_file()` instead of `mxl_zip::read_musicxml()`

### Test counts
- Total: 496 tests (435 unit + 61 integration)
- All passing, clippy clean
- 2 pre-existing proptest failures (double-flat pitch transpose edge case, unchanged)

### Next up
- **Epic 5: Complete LilyPond Parser** — `\chordmode`, `\figuremode` robustness, `\partial` in multi-movement

---

## 2025-07-16 — Epic 4b: MIDI Reference Fidelity ✅

### E4bT1: Fix chord relative pitch drift
- First note of a chord was using the wrong relative reference pitch, causing pitch drift across chord sequences
- Fixed relative pitch tracking for chord elements in `ly_to_ir`

### E4bT2: Fix tempo beat-unit handling
- `consume_tempo()` now correctly parses dots on beat-unit durations
- Added `beat_unit_to_quarters()` to convert beat-unit names (with dots) to quarter-note duration ratios
- Tempo microseconds-per-quarter now correctly accounts for dotted beat units (e.g. dotted quarter = 120 BPM → 166667 µs/quarter)

### E4bT3: GM instrument→program lookup
- Added `gm_program_from_name()` with ~100 General MIDI instrument name → program number mappings
- Added `extract_scheme_string()` for parsing `#"string"` embedded scheme values
- `\set Staff.midiInstrument` in `walk_parallel_music_staves` now correctly handles both plain strings and embedded scheme strings
- Added deferred property mechanism for grouping contexts (PianoStaff, GrandStaff, etc.): `\set` properties on grouping contexts are collected and applied post-loop to all newly-created parts, preventing orphan part creation

### E4bT4: Change default PPQN from 480 to 384
- MIDI output now uses 384 PPQN (matching LilyPond's default) instead of 480

### E4bT5: MIDI reference regression tests
- Added 14 MIDI reference regression tests in `tests/round_trip.rs` across 4 fixtures (pedal, example, example2, chopin)
- Tests cover: track count, PPQN, program changes, tempos, note count, pitch range
- Helper functions: `extract_programs`, `extract_tempos`, `count_midi_note_ons`, `collect_midi_note_on_pitches`, `ly_to_midi_vs_ref`, `ly_to_midi_vs_ref_movement`
- Program comparison uses deduplicated `(channel, program)` tuples (LilyPond emits duplicate ProgramChange events)
- Track count allows ±1 tolerance (LilyPond may emit extra tracks for Lyrics contexts)

### Test counts
- Total: 729 tests (440 unit + 19 CLI + 209 fixture regression + 61 round-trip + 18/20 proptest)
- 2 pre-existing proptest failures (double-flat pitch transpose edge case, unchanged)

### Next up
- **Epic 5: Complete LilyPond Parser** — `\chordmode`, `\figuremode` robustness, `\partial` in multi-movement

---

## 2026-03-20 — Epic 4: MIDI as First-Class ✅

### E4T1: Remove MIDI feature gate
- Moved `midly` from optional dependency (`dep:midly` behind `midi` feature) to default dependency
- Removed all 17 `#[cfg(feature = "midi")]` gates across `src/adapters/mod.rs`, `src/lib.rs`, `src/main.rs`
- Updated CI workflow (`.github/workflows/ci.yml`) — removed `--features midi` from clippy and test jobs
- Updated docs: `README.md`, `CLAUDE.md`, `docs/development.md`, `docs/cli.md` — all `--features midi` references removed
- MIDI support is now always compiled; no flag needed

### E4T2: MIDI round-trip tests
- Added 17 MIDI round-trip integration tests in `tests/round_trip.rs`:
  - Simple melody, mixed durations, dotted notes, rests, multiple measures
  - Two parts, 3/4 time, 6/8 time, key signatures with sharps, whole notes
  - Tempo markings, chromatic pitches/accidentals, wide pitch range, eighth notes
  - Cross-format tests: LilyPond→MIDI→Score, MusicXML→MIDI→MusicXML
  - CLI MIDI round-trip test
- Added 4 MIDI CLI integration tests in `tests/cli.rs`:
  - XML→MIDI conversion, MIDI→LY, MIDI→XML, `info` on MIDI file
- Fixed missing `page_layout` field in `ir_to_midi.rs` test helper

### E4T3: ToMusicAdapter/FromMusicAdapter for MIDI
- Implemented `ToMusicAdapter` for `MidiToIrAdapter` — bridges via `convert_file` → `lift_to_music`
- Implemented `FromMusicAdapter` for `IrToMidiAdapter` — bridges via `lower_to_score` → `write`
- Binary format: `convert_music()` / `convert_str_to_music()` return `Unsupported`; `write_music()` / `convert_file_to_music()` work
- Added 3 Music adapter integration tests: MIDI→Music, Music→MIDI, full LY→Music→MIDI→Music→LY round-trip

### Test counts
- Total: 731 tests (437 unit + 19 CLI + 209 fixture regression + 20 proptest + 45 round-trip + 1 doc)
- All passing, clippy clean

### Next up
- **Epic 5: Complete LilyPond Parser** — `\chordmode`, `\figuremode` robustness, `\partial` in multi-movement

---

## 2026-03-18 — Epic 0: Housekeeping & Stabilization ✅

### E0T1: Fix compiler warnings
- Fixed all 76 clippy warnings: assign_op_pattern, unused imports/variables, clone on Copy types, boxed large enum variant (Direction), dead code, ptr_arg, redundant closures, needless lifetimes
- Files: `src/ir/lift.rs`, `src/ir/lower.rs`, `src/ir/music.rs`, `src/adapters/ly_to_ir.rs`, `src/adapters/ir_to_ly.rs`, `src/adapters/ir_to_mxml.rs`

### E0T2: Remove debug `eprintln!` statements
- Removed 12 debug `eprintln!` calls from `ly_to_ir.rs` (RESOLVE, PRE-MERGE, POST-MERGE, SCALE, TIME, RESPLIT) and `lower.rs` (boundaries)
- Kept legitimate `eprintln!` in `main.rs` (CLI error output) and `ly_flatten.rs` (deduplication warnings)

### E0T3: Fix `test_figuremode_distribution_across_measures`
- Root cause: `distribute_figured_bass` placed figures into a leading attribute-only measure (created by `\clef bass` flush before variable resolution). This empty measure was later drained by `merge_leading_attribute_measures`, but figured bass entries were not carried over.
- Fix: `distribute_figured_bass` now skips leading measures with no voice content; `merge_leading_attribute_measures` now merges figured bass from drained measures into the target measure
- All 324 tests pass, 0 failures

### E0T4: Clean up untracked root files
- Added `.gitignore` patterns for root-level scratch/test output files: `/out.xml`, `/example.xml`, `/pedal.xml`, `/rep.xml`, `/test*.ly`, `/test*.midi`, `/test*.pdf`

### E0T5: Add GitHub Actions CI workflow
- Created `.github/workflows/ci.yml` with 4 jobs: fmt (rustfmt check), clippy (with midi feature), test (Linux/macOS/Windows matrix), Python tests (maturin develop + pytest)

### Also in this commit
- Two-layer IR: Music tree types (`music.rs`, `annotation.rs`, `moment.rs`), lift/lower passes (`lift.rs`, `lower.rs`), `MusicTransform` trait with implementations for Transpose, Invert, Retrograde, ChangeLanguage
- Adapter bridging via `ToMusicAdapter`/`FromMusicAdapter` traits
- Updated `docs/roadmap.md` with full epic/task development plan
- Updated `CLAUDE.md` and `.github/copilot-instructions.md` to reference roadmap and changelog
- Added test fixtures: `tests/fixtures/ly/` (chopin_n, pedal, repeats), `tests/fixtures/mxl/` (10 MXL files)

### Next up
- **Epic 2: Break Up Monolithic Files** — starting with E2T1 (split `ly_to_ir.rs` ~8000 lines into module directory). Execution order: E0 → E2 → E1.

---

## 2026-03-19 — Epic 2: Break Up Monolithic Files ✅

Pure refactor — no functional changes. All 324 tests pass, clippy clean.

### E2T1: Split `ly_to_ir.rs` (8418 lines) into module directory
- Converted `src/adapters/ly_to_ir.rs` → `src/adapters/ly_to_ir/` with 12 sub-modules:
  - `mod.rs` (334) — adapter struct, trait impls, top-level orchestration
  - `state.rs` (462) — WalkState struct + impl
  - `walk.rs` (1095) — tree-sitter walking functions
  - `modifiers.rs` (406) — handle_symbol, handle_escaped_word, handle_punctuation
  - `music.rs` (767) — music expression parsing (chords, grace, tuplets, repeats)
  - `consume.rs` (815) — consume_duration, consume_attachments
  - `apply.rs` (491) — apply articulations, dynamics, ornaments
  - `postprocess.rs` (415) — beams, stems, auto-beam grouping
  - `lyrics.rs` (236) — lyric parsing, attachment
  - `figured_bass.rs` (278) — figuremode parsing, distribution
  - `merge.rs` (1085) — merge/synchronize passes, variable resolution
  - `tests.rs` (1976) — all tests

### E2T2: Split `ir_to_ly.rs` (3345 lines) into module directory
- Converted `src/adapters/ir_to_ly.rs` → `src/adapters/ir_to_ly/` with 7 sub-modules:
  - `mod.rs` (383), `maps.rs` (343), `helpers.rs` (67), `parts.rs` (244), `emit.rs` (672), `lyrics.rs` (229), `tests.rs` (1451)

### E2T3: Split `ir_to_mxml.rs` (2832 lines) into module directory
- Converted `src/adapters/ir_to_mxml.rs` → `src/adapters/ir_to_mxml/` with 7 sub-modules:
  - `mod.rs` (98), `score.rs` (301), `part.rs` (368), `note.rs` (417), `direction.rs` (282), `helpers.rs` (121), `tests.rs` (1272)

### E2T4: Split `mxml_to_ir.rs` (2578 lines) into module directory
- Converted `src/adapters/mxml_to_ir.rs` → `src/adapters/mxml_to_ir/` with 6 sub-modules:
  - `mod.rs` (458), `part.rs` (415), `note.rs` (464), `direction.rs` (273), `helpers.rs` (136), `tests.rs` (879)

### E2T5: Split `lower.rs` (1356 lines) into sub-modules
- Converted `src/ir/lower.rs` → `src/ir/lower/` with 5 sub-modules:
  - `mod.rs` (39), `state.rs` (116), `walk.rs` (284), `build.rs` (625), `tests.rs` (329)

### Next up
- **Epic 1: Complete the Two-Layer IR Architecture** — starting with E1T1 (remove Forward/Backup from VoiceElement). Execution order: E0 ✅ → E2 ✅ → E1.

---

## 2026-03-20 — Epic 1: Complete the Two-Layer IR Architecture

**Goal:** Make Music tree the primary IR; Score only for export.

All 341 unit tests + 15 CLI integration tests pass, clippy clean.

### E1T1: Remove Forward/Backup from VoiceElement ✅
- Removed `Forward` and `Backup` structs from `src/ir/note.rs`
- Removed `VoiceElement::Forward` and `VoiceElement::Backup` variants
- `VoiceElement` now has only three variants: `Note(Box<Note>)`, `Rest(Rest)`, `Chord(Chord)`
- Spacer rests (`Rest { is_spacer: true }`) replace Forward's function
- Updated `ir_to_mxml/part.rs` to emit spacer rests as `<forward>` XML elements
- Removed Forward/Backup match arms from: transforms (transpose, invert, retrograde), adapters (ly_to_ir/merge, ly_to_ir/postprocess, ir_to_ly/emit, ir_to_ly/mod, ir_to_mxml/helpers, ir_to_midi, mxml_to_ir/mod), ir/lift, ir/lower/build
- Fixed clippy `never_loop` warning in `lift.rs` (`voice_staff_number` → use `.first()`)
- Files modified: 15+

### E1T2: Interface inversion — Music tree as primary path ✅
- `ToMusicAdapter` and `FromMusicAdapter` traits established as the recommended API path
- Parser natively produces Score; Music tree is derived via `lift_to_music`
- Full native Music tree parser rewrite deferred — the interface is ready, but the 4000+ line parser produces Score directly
- CLI and Python bindings now expose both Score and Music tree paths

### E1T3: Direct Music tree → LilyPond emitter ✅
- Created `src/adapters/ir_to_ly/music_emit.rs` (~530 lines)
- Emits LilyPond directly from `MusicDocument` without going through Score representation
- Handles all Music enum variants: Sequential, Simultaneous, Context, Note, Chord, Rest, Skip, TimeSignature, KeySignature, Clef, Tempo, Barline, Direction, Grace, Tuplet, Repeat, Variable, FiguredBass, Harmony, Lyric
- Preserves structural information (contexts, nesting, simultaneous blocks) lost in Score round-trips
- Emits annotations (articulations, dynamics, slurs, ties, beams, pedal, etc.)
- `FromMusicAdapter` for `IrToLyAdapter` now calls `emit_music_document` directly
- 17 new unit tests + 2 round-trip tests

### E1T4: Update CLI pipeline ✅
- LY→LY single-file conversions now use Music tree path (`ToMusicAdapter` → `FromMusicAdapter`)
- Added `convert_ly_to_ly()` function in `main.rs`
- `run_convert` auto-detects LY→LY case and routes through Music tree
- Imports `FromMusicAdapter` and `ToMusicAdapter` in CLI

### E1T5: Update Python bindings ✅
- Added `PyMusicDocument` class with `title`, `composer` properties, `to_json`/`from_json`, `to_score()`
- Added `from_lilypond_music(path)` — parse LilyPond file to Music tree
- Added `from_lilypond_music_string(text)` — parse LilyPond string to Music tree
- Added `to_lilypond_music(doc, path=None)` — emit Music tree as LilyPond
- Updated `_core.pyi` stubs and `__init__.py` exports
- Both Score and MusicDocument paths are available from Python

### Next up
- **Epic 4: MIDI as First-Class** — remove feature gate, add full test coverage, Music tree adapters

---

## 2025-07-14 — Epic 3: Test Coverage ✅

**Goal:** Comprehensive unit, integration, round-trip, and property-based tests.

Expanded test suite from 357 to 691 tests. All pass, clippy clean.

### E3T1: mxml_to_ir unit tests ✅
- Added 50 new tests to `src/adapters/mxml_to_ir/tests.rs` (20→70 total)
- Coverage: XmlNode helpers, note parsing edge cases (dotted, tuplets, ties, slurs, articulations, ornaments, technicals, fermata, lyrics, beams), direction parsing, barlines, attributes, metadata, harmony, figured bass

### E3T2: ir_to_mxml unit tests ✅
- Added 14 new tests to `src/adapters/ir_to_mxml/tests.rs` (55→69 total)
- Coverage: spacer-as-forward, dotted note, key signature minor, tuplet display, metadata fields, anacrusis partial, slur start/stop, lyrics, ornaments, technicals, rights metadata, transpose attribute, divisions auto-computed
- Pattern: `if let ScoreChild::Part(ref mut part) = score.children[0]` blocks to avoid borrow checker conflicts

### E3T3: ly_to_ir unit tests ✅
- Added 20 new tests to `src/adapters/ly_to_ir/tests.rs` (81→101 total)
- Coverage: multi-measure rest expansion, barline types (`\bar "|."`, `\bar "||"`), tempo parsing, multi-voice `\\`, shorthand articulations, slur events, appoggiatura, dynamics context merge, time signature synchronization, chained variable resolution, voiceOne/Two, `\once \override`, `\skip`, fermata, PianoStaff, tied notes, relative octave

### E3T4: Fixture regression tests ✅
- Created `tests/fixture_regression.rs` with 209 tests
- All 143 XML fixtures: parse → Score, assert non-empty parts
- All 10 MXL fixtures: decompress → parse → Score
- All 35 LY fixtures (named + UUID): parse → Score, no panic
- 14 cross-format XML→LY regression tests
- 8 cross-format XML→MusicXML regression tests
- Uses macro-generated test functions for per-fixture isolation

### E3T5: Round-trip testing framework ✅
- Created `tests/round_trip.rs` with 25 integration tests
- Helper functions: `count_notes()`, `count_rests()`, `collect_pitches()`, `assert_mxml_roundtrip()`, `assert_ly_roundtrip()`
- Categories: MusicXML round-trips (simple melody, chords, dotted, two parts), LilyPond round-trips (simple, key+time, chords), cross-format (MusicXML→LY), MXL fixture round-trips (4), XML test suite round-trips (13)

### E3T6: Property-based tests with proptest ✅
- Created `tests/proptest_tests.rs` with 20 property tests
- Strategies: `arb_pitch_step()`, `arb_pitch()` (integer alters for MIDI safety), `arb_pitch_microtonal()`, `arb_duration()`, `arb_base_duration()`
- Pitch properties: transpose round-trip, zero identity, semitone addition, associativity, MIDI range, step index round-trip/wrapping
- Duration properties: actual_duration positivity, dot monotonicity, single dot = 1.5×, no-dot/no-tuplet = base, tuplet scaling
- Transform properties: transpose inverse, invert self-inverse, retrograde self-inverse, note count preservation (all 3 transforms), retrograde reverses order, composed transforms preserve count

### New files
- `tests/fixture_regression.rs` — 209 fixture regression tests
- `tests/round_trip.rs` — 25 round-trip integration tests
- `tests/proptest_tests.rs` — 20 property-based tests

### Next up
- **Epic 4: MIDI as First-Class** — remove feature gate, add full test coverage, Music tree adapters
