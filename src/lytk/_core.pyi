"""Type stubs for the compiled Rust extension (``lytk._core``)."""

from __future__ import annotations

import os
from typing import Any

import numpy as np
import numpy.typing as npt

__version__: str

PathLike = str | os.PathLike[str]

class LytkError(Exception):
    """Base class of the errors lytk raises itself."""

class InternalError(LytkError):
    """A bug in lytk: the Rust code panicked. Every function and method that
    reads, writes or transforms music raises this instead of letting a Rust
    panic through; the message names the panic and where it happened."""

class ParseError(LytkError, ValueError):
    """The input could not be read: malformed, not the format expected, or
    past the reader's bounds. A ValueError too."""

class LilyPondSyntaxError(ParseError):
    """LilyPond read with ``strict=True`` has errors."""

    diagnostics: list[Diagnostic]
    """Every diagnostic of the reading, errors and warnings."""

class Diagnostic:
    """One finding of the LilyPond reader. Comparable, hashable, picklable."""

    def __init__(
        self,
        severity: str,
        code: str,
        message: str,
        line: int,
        column: int,
        start: int,
        end: int,
    ) -> None: ...

    @property
    def severity(self) -> str:
        """``"error"``: LilyPond rejects the input; ``"warning"``: lytk does not
        read it, or cannot represent it, and reads around it."""
        ...
    @property
    def code(self) -> str:
        """A stable identifier: ``syntax-error``, ``missing-token``,
        ``invalid-duration``, ``invalid-ratio``, ``not-lilypond``,
        ``too-large``, ``invalid-version`` (errors); ``unknown-command``, ``unrecognized-token``,
        ``ignored-include``, ``unknown-language``, ``dropped-music``,
        ``skipped-score``, ``unsupported-value`` (warnings)."""
        ...
    @property
    def message(self) -> str: ...
    @property
    def line(self) -> int:
        """1-based."""
        ...
    @property
    def column(self) -> int:
        """1-based, in characters."""
        ...
    @property
    def start(self) -> int:
        """Character offset: ``text[d.start:d.end]`` is the span."""
        ...
    @property
    def end(self) -> int: ...
    def __str__(self) -> str:
        """``3:12: error: missing `}` [missing-token]``"""
        ...

class Score:
    """Opaque handle to a parsed music score. Picklable and comparable."""

    @property
    def title(self) -> str | None: ...
    @property
    def composer(self) -> str | None: ...
    @property
    def subtitle(self) -> str | None: ...
    @property
    def arranger(self) -> str | None: ...
    @property
    def lyricist(self) -> str | None: ...
    @property
    def lilypond_version(self) -> LilyPondVersion | None:
        """The version the source's ``\\version`` states, for a score read
        from LilyPond that states a valid one."""
        ...
    @property
    def language(self) -> str | None: ...
    @property
    def num_parts(self) -> int: ...
    @property
    def parts(self) -> list[str]: ...
    @property
    def diagnostics(self) -> list[Diagnostic]:
        """What reading LilyPond reported (empty for other sources); not part
        of ``to_dict``/``to_json``."""
        ...
    @property
    def header(self) -> dict[str, str]:
        """Every header field: ``title``, ``subtitle``, ``composer``,
        ``arranger`` and ``lyricist`` (LilyPond's ``poet``) when set, then the
        others (``copyright``, ``opus``, ``texidoc``, …) by key."""
        ...
    def to_json(self) -> str:
        """The score's IR as JSON, marked ``"schema": 1``. Values at their
        default are left out: read a key with its default
        (``syllable.get("number", 1)``)."""
        ...
    @staticmethod
    def from_json(json: str) -> Score:
        """A score from :meth:`to_json`'s JSON. JSON without ``"schema": 1``
        (written by lytk 0.5 or earlier) is a :class:`ParseError`."""
        ...
    def to_dict(self) -> dict[str, Any]:
        """:meth:`to_json` as a dict."""
        ...
    @staticmethod
    def from_dict(dict: dict[str, Any]) -> Score:
        """:meth:`from_json` from a dict."""
        ...
    def notes(
        self, resolution: int = 480, *, pitch: str = "sounding"
    ) -> list[tuple[int, int, int, int]]:
        """Notes as ``(onset, duration, pitch, velocity)`` tuples in time steps.
        Pitches sound as played unless ``pitch="written"``."""
        ...
    def iter_parts(self) -> list[Part]:
        """Structured navigation: parts as typed :class:`Part` objects."""
        ...
    def __eq__(self, other: object) -> bool: ...
    def __repr__(self) -> str: ...
    def __str__(self) -> str: ...

# -- Structured note navigation (read-only tree) -----------------------------

class Pitch:
    """A note's pitch (read-only, comparable, hashable)."""

    @property
    def step(self) -> str:
        """Diatonic step name, e.g. ``"C"``."""
        ...
    @property
    def alter(self) -> float:
        """Chromatic alteration in semitones (1.0 = sharp, -1.0 = flat, 0.5 = quarter-sharp)."""
        ...
    @property
    def alter_fraction(self) -> tuple[int, int]:
        """Exact chromatic alteration as ``(numerator, denominator)`` of a semitone."""
        ...
    @property
    def octave(self) -> int: ...
    @property
    def midi(self) -> int:
        """MIDI note number (middle C = 60)."""
        ...
    @property
    def name(self) -> str:
        """Scientific pitch name, e.g. ``"C#4"``."""
        ...
    def __eq__(self, other: object) -> bool: ...
    def __hash__(self) -> int: ...
    def __repr__(self) -> str: ...

class Note:
    """A single pitched note (read-only, comparable)."""

    @property
    def pitch(self) -> Pitch: ...
    @property
    def midi(self) -> int: ...
    @property
    def duration(self) -> float:
        """Duration in quarter-note lengths."""
        ...
    @property
    def duration_fraction(self) -> tuple[int, int]:
        """Exact duration as ``(numerator, denominator)`` of a whole note."""
        ...
    @property
    def voice(self) -> int: ...
    @property
    def staff(self) -> int: ...
    @property
    def is_grace(self) -> bool: ...
    @property
    def grace_slash(self) -> bool: ...
    @property
    def after_grace(self) -> bool: ...
    @property
    def is_cue(self) -> bool: ...
    @property
    def tremolo_marks(self) -> int: ...
    @property
    def stem_direction(self) -> str | None: ...
    @property
    def notehead(self) -> str | None: ...
    @property
    def fermata(self) -> str | None: ...
    @property
    def velocity(self) -> int | None:
        """MIDI velocity the note was played with, when known."""
        ...
    @property
    def ties(self) -> list[str]:
        """Tie events: ``"start"`` / ``"stop"`` / ``"continue"``."""
        ...
    @property
    def slurs(self) -> list[tuple[str, int]]:
        """Slur events as ``(type, number)`` tuples."""
        ...
    @property
    def articulations(self) -> list[str]: ...
    @property
    def ornaments(self) -> list[str]: ...
    @property
    def technicals(self) -> list[tuple[str, str]]: ...
    @property
    def beams(self) -> list[tuple[int, str]]: ...
    @property
    def tuplet(self) -> tuple[int, int] | None:
        """Tuplet ratio ``(actual, normal)`` if scaled, else ``None``."""
        ...
    @property
    def lyrics(self) -> list[str]: ...
    @property
    def lyric_syllables(self) -> list[dict[str, object]]:
        """The note's syllables with their verse: dicts of ``verse``, ``name``,
        ``text``, ``syllabic`` (``"single"``, ``"begin"``, ``"middle"``,
        ``"end"``), ``extend`` and ``elision`` (words sung on one note, joined
        with ``‿``)."""
        ...
    def __eq__(self, other: object) -> bool: ...
    def __repr__(self) -> str: ...

class Rest:
    """A rest or spacer (read-only, comparable)."""

    @property
    def duration(self) -> float: ...
    @property
    def duration_fraction(self) -> tuple[int, int]: ...
    @property
    def voice(self) -> int: ...
    @property
    def staff(self) -> int: ...
    @property
    def is_measure_rest(self) -> bool: ...
    @property
    def is_spacer(self) -> bool: ...
    def __eq__(self, other: object) -> bool: ...
    def __repr__(self) -> str: ...

class Chord:
    """A chord — notes sounding together (read-only, comparable)."""

    @property
    def duration(self) -> float: ...
    @property
    def duration_fraction(self) -> tuple[int, int]: ...
    @property
    def voice(self) -> int: ...
    @property
    def staff(self) -> int: ...
    @property
    def notes(self) -> list[Note]: ...
    def __len__(self) -> int: ...
    def __eq__(self, other: object) -> bool: ...
    def __repr__(self) -> str: ...

class Voice:
    """A voice within a measure (read-only, comparable)."""

    @property
    def number(self) -> int: ...
    @property
    def elements(self) -> list[Note | Rest | Chord]: ...
    @property
    def notes(self) -> list[Note]:
        """Every sounding note (chord members flattened)."""
        ...
    def __len__(self) -> int: ...
    def __eq__(self, other: object) -> bool: ...
    def __repr__(self) -> str: ...

class Measure:
    """A measure / bar (read-only, comparable)."""

    @property
    def number(self) -> int: ...
    @property
    def number_label(self) -> str | None: ...
    @property
    def implicit(self) -> bool: ...
    @property
    def senza_misura(self) -> bool: ...
    @property
    def measure_repeat(self) -> int | None: ...
    @property
    def time_signature(self) -> tuple[str, int, str | None] | None:
        """``(beats, beat_type, symbol)`` if set at this measure, else None."""
        ...
    @property
    def key_signature(self) -> tuple[int, str] | None:
        """``(fifths, mode)`` if set at this measure, else None."""
        ...
    @property
    def clefs(self) -> dict[int, tuple[str, int, int]]:
        """Clefs set at this measure: ``{staff: (sign, line, octave_change)}``."""
        ...
    @property
    def harmonies(self) -> list[dict[str, Any]]:
        """Chord symbols in this measure."""
        ...
    @property
    def left_barline(self) -> dict[str, Any] | None: ...
    @property
    def right_barline(self) -> dict[str, Any] | None: ...
    @property
    def voices(self) -> list[Voice]: ...
    @property
    def notes(self) -> list[Note]: ...
    def __len__(self) -> int: ...
    def __eq__(self, other: object) -> bool: ...
    def __repr__(self) -> str: ...

class Part:
    """An instrument part — a sequence of measures (read-only, comparable)."""

    @property
    def name(self) -> str: ...
    @property
    def abbreviation(self) -> str: ...
    @property
    def part_id(self) -> str: ...
    @property
    def midi_program(self) -> int: ...
    @property
    def midi_instrument(self) -> str: ...
    @property
    def midi_channel(self) -> int:
        """MIDI channel (1–16, or 0 if unset)."""
        ...
    @property
    def staves(self) -> int: ...
    @property
    def measures(self) -> list[Measure]: ...
    @property
    def notes(self) -> list[Note]:
        """Every sounding note in the part."""
        ...
    def __len__(self) -> int: ...
    def __eq__(self, other: object) -> bool: ...
    def __repr__(self) -> str: ...

# -- Adapters ----------------------------------------------------------------

class HeaderField:
    """A field of a LilyPond ``\\header`` block (see :func:`header_fields`)."""

    @property
    def key(self) -> str: ...
    @property
    def value(self) -> str:
        """The value as text: strings decoded, ``\\markup`` as its words,
        ``#"…"`` as its string."""
        ...
    @property
    def start(self) -> int:
        """Character offset: ``text[f.start:f.end]`` is the whole ``key = value``."""
        ...
    @property
    def end(self) -> int: ...
    @property
    def score(self) -> int | None:
        """Index of the ``\\score`` block the field is in (file order), or
        ``None`` at the top level."""
        ...

def header_fields(text: str) -> list[HeaderField]:
    """Every ``\\header`` field of LilyPond text, from the parse tree alone
    (nothing is read); fields with values other than text (``##f``) are left
    out."""
    ...

class LilyPondVersion:
    """A LilyPond version, compared numerically (``2.24`` equals ``2.24.0``).
    Accepted as LilyPond 2.24 accepts it: ``major.minor.patch`` with an
    optional fourth part (kept, not compared), or ``major.minor`` with an even
    minor. Other strings raise :class:`ParseError`. Hashable, picklable."""

    def __init__(self, text: str) -> None: ...
    @property
    def major(self) -> int: ...
    @property
    def minor(self) -> int: ...
    @property
    def patch(self) -> int: ...
    @property
    def extra(self) -> str | None:
        """The fourth part, if any."""
        ...
    def __lt__(self, other: LilyPondVersion) -> bool: ...
    def __le__(self, other: LilyPondVersion) -> bool: ...
    def __gt__(self, other: LilyPondVersion) -> bool: ...
    def __ge__(self, other: LilyPondVersion) -> bool: ...
    def __hash__(self) -> int: ...

def lilypond_version(text: str) -> LilyPondVersion | None:
    """The version the first ``\\version`` statement states, from the parse
    tree (a commented-out one does not count); *None* when there is none or
    it is invalid (``check_lilypond`` reports ``invalid-version``)."""
    ...

def set_lilypond_version(text: str, version: LilyPondVersion | str) -> str:
    """*text* with every ``\\version`` statement stating *version* (a string
    is written as given, once checked), or with one added at the top."""
    ...

def strip_lilypond_version(text: str) -> str:
    """*text* without its ``\\version`` statements."""
    ...

class Token:
    """A token of LilyPond text (see :func:`tokenize`). Hashable."""

    @property
    def kind(self) -> str:
        """``comment``, ``string``, ``command``, ``symbol``, ``number``,
        ``fraction``, ``punctuation``, ``scheme`` (the ``#`` or ``$`` that
        starts embedded Scheme), ``boolean``, ``character``, ``keyword``
        (Scheme's) or ``error``."""
        ...
    @property
    def scheme(self) -> bool:
        """Whether the token is Scheme rather than LilyPond."""
        ...
    @property
    def text(self) -> str: ...
    @property
    def start(self) -> int:
        """Character offset: ``text[t.start:t.end]`` is the token."""
        ...
    @property
    def end(self) -> int: ...
    @property
    def line(self) -> int:
        """1-based."""
        ...
    @property
    def column(self) -> int:
        """1-based, in characters."""
        ...

def tokenize(text: str) -> list[Token]:
    """The tokens of LilyPond text, from the parse tree; strings and comments
    whole, embedded Scheme as Scheme tokens. Every character but whitespace
    is in exactly one token, ``error`` tokens holding what the grammar cannot
    tokenize."""
    ...

def strip_comments(text: str) -> str:
    """*text* without its comments, LilyPond's and embedded Scheme's."""
    ...

def source_stats(text: str) -> dict[str, int]:
    """Counts of LilyPond source text from its tokens: ``bytes``, ``lines``,
    ``tokens``, ``comments``, ``scheme``, ``error_tokens``."""
    ...

def info(score: Score) -> dict[str, Any]:
    """A score's metadata and counts, as ``lytk info --json`` prints them:
    ``title`` … ``language``, ``lilypond_version``; ``part_count``,
    ``note_count``, ``voice_count``, ``bar_count``, ``duration_quarters``,
    ``lyric_count``, ``chord_symbol_count``, ``grace_note_count``; and
    ``parts``, a dict per part."""
    ...

def check_lilypond(
    text: str,
    *,
    semantic: bool = False,
    base_dir: PathLike | None = None,
    include_paths: list[PathLike] | None = None,
) -> list[Diagnostic]:
    """Diagnostics of LilyPond text, in source order: the syntax only (fast,
    nothing is read), or with ``semantic=True`` what a reading reports too.
    Never raises for bad input: input too large to read is a ``too-large``
    error. *base_dir* and *include_paths* follow includes as the readers do;
    an included file that cannot be read raises ``OSError``."""
    ...

def from_musicxml(path: PathLike) -> Score: ...
def from_musicxml_string(xml: str) -> Score: ...
def from_musicxml_bytes(data: bytes) -> Score:
    """Parse MusicXML or compressed MXL from in-memory bytes."""
    ...
def from_lilypond(
    path: PathLike,
    *,
    language: str | None = None,
    strict: bool = False,
    include_paths: list[PathLike] | None = None,
) -> Score:
    """The first movement; ``strict=True`` raises LilyPondSyntaxError on an
    error. The diagnostics are in ``Score.diagnostics`` either way. With
    *include_paths*, ``\\include`` statements are followed (the file's directory,
    then the paths); a diagnostic in an included file is reported at its
    ``\\include``, and one not found is an ``ignored-include`` warning."""
    ...
def from_lilypond_string(
    text: str,
    *,
    language: str | None = None,
    strict: bool = False,
    include_paths: list[PathLike] | None = None,
) -> Score: ...
def from_lilypond_movements(
    path: PathLike,
    *,
    language: str | None = None,
    strict: bool = False,
    include_paths: list[PathLike] | None = None,
) -> list[Score]:
    """Every movement of a LilyPond file: one score per ``\\score`` block and
    per top-level music expression, each with the file's diagnostics."""
    ...
def from_lilypond_movements_string(
    text: str,
    *,
    language: str | None = None,
    strict: bool = False,
    include_paths: list[PathLike] | None = None,
) -> list[Score]:
    """Every movement of LilyPond text, each with the text's diagnostics."""
    ...
def to_lilypond(
    score: Score,
    path: PathLike | None = None,
    *,
    language: str | None = None,
    relative: bool | None = None,
    version: LilyPondVersion | str | None = None,
) -> str:
    """*relative*: ``True`` for ``\\relative`` entry, ``False`` for absolute,
    ``None`` for the score's own."""
    ...
def to_musicxml(score: Score, path: PathLike | None = None) -> str: ...
def to_mxl_bytes(score: Score) -> bytes:
    """Serialize a score to compressed MusicXML (a ZIP archive)."""
    ...
def flatten_string(
    text: str,
    *,
    base_dir: PathLike | None = None,
    include_paths: list[PathLike] | None = None,
    add_markers: bool = True,
) -> str:
    """Expand the ``\\include`` directives of LilyPond text (relative ones
    against *base_dir*, then *include_paths*), found on the parse tree.
    ParseError for a missing file (LilyPond's own, like ``english.ly``, stay
    as they are), a circular include or an expansion past the bounds."""
    ...
def flatten(
    input: PathLike,
    output: PathLike | None = None,
    *,
    include_paths: list[PathLike] | None = None,
    add_markers: bool = True,
) -> str: ...
def from_abc(path: PathLike) -> Score: ...
def from_abc_string(text: str) -> Score: ...
def from_abc_tunes(path: PathLike) -> list[Score]:
    """Every tune of an ABC file, one score each (``from_abc`` reads the first)."""
    ...
def from_abc_tunes_string(text: str) -> list[Score]:
    """Every tune of an ABC string, one score each."""
    ...
def to_abc(score: Score, path: PathLike | None = None) -> str: ...
def from_humdrum(path: PathLike) -> Score: ...
def from_humdrum_string(text: str) -> Score: ...
def to_humdrum(score: Score, path: PathLike | None = None) -> str: ...
def from_midi(
    path: PathLike, *, quantize: int | None = None, swing: bool | None = None
) -> Score:
    """Parse a Standard MIDI File. ``quantize`` (4, 8, 16 or 32) is the
    shortest plain note value a played file is snapped to; ``swing`` reads
    swung eighths as straight ones marked "Swing" (``True``), never
    (``False``), or when a played file swings (``None``)."""
    ...
def from_midi_bytes(
    data: bytes, *, quantize: int | None = None, swing: bool | None = None
) -> Score:
    """Parse a Standard MIDI File from in-memory bytes."""
    ...
def to_midi(score: Score, path: PathLike, *, unfold_repeats: bool = True) -> None:
    """Write a score to a Standard MIDI File, playing repeats out unless
    ``unfold_repeats=False``."""
    ...
def to_midi_bytes(score: Score, *, unfold_repeats: bool = True) -> bytes:
    """Serialize a score to Standard MIDI File bytes."""
    ...

# -- Transforms --------------------------------------------------------------

def transpose(score: Score, semitones: int) -> Score: ...
def transpose_interval(score: Score, interval: str) -> Score: ...
def transpose_to_key(score: Score, key: str) -> Score: ...
def change_language(score: Score, language: str) -> Score: ...
def invert(
    score: Score,
    *,
    step: str = "C",
    alter: int = 0,
    octave: int = 4,
) -> Score: ...
def retrograde(score: Score) -> Score: ...

# -- ML representations (Epic D) ---------------------------------------------

def to_note_array(
    score: Score, resolution: int = 480, *, pitch: str = "sounding"
) -> npt.NDArray[np.int32]:
    """Encode a score as a ``(N, 4)`` array: (onset, duration, pitch, velocity).

    Pitches sound as played (a B♭ clarinet's written D is a C) unless
    ``pitch="written"``. Velocities are those ``to_midi`` plays (LilyPond's
    dynamics table, 90 without a dynamic)."""
    ...

def from_note_array(
    array: npt.NDArray[np.int32], resolution: int = 480
) -> Score:
    """Decode a ``(N, 4)`` note array back into a score."""
    ...

def to_event_sequence(
    score: Score,
    resolution: int = 480,
    max_time_shift: int = 100,
    velocity_bins: int = 32,
    encode_velocity: bool = True,
    *,
    pitch: str = "sounding",
) -> npt.NDArray[np.int64]:
    """Encode a score as a 1-D event-code sequence (Performance-RNN style)."""
    ...

def from_event_sequence(
    array: npt.NDArray[np.int64],
    resolution: int = 480,
    max_time_shift: int = 100,
    velocity_bins: int = 32,
    encode_velocity: bool = True,
) -> Score:
    """Decode an event-code sequence back into a score."""
    ...

def event_vocab_size(
    max_time_shift: int = 100,
    velocity_bins: int = 32,
    encode_velocity: bool = True,
) -> int:
    """Total number of token codes for the given event-sequence vocabulary parameters."""
    ...

def event_name(
    code: int,
    max_time_shift: int = 100,
    velocity_bins: int = 32,
    encode_velocity: bool = True,
) -> str:
    """Human-readable name of an event code (e.g. ``"note-on:60"``, ``"time-shift:12"``)."""
    ...

def to_piano_roll(
    score: Score,
    resolution: int = 480,
    encode_velocity: bool = True,
    *,
    pitch: str = "sounding",
) -> npt.NDArray[np.uint8]:
    """Encode a score as a ``(T, 128)`` piano-roll matrix."""
    ...

def from_piano_roll(
    array: npt.NDArray[np.uint8],
    resolution: int = 480,
    encode_velocity: bool = True,
) -> Score:
    """Decode a ``(T, 128)`` piano-roll matrix back into a score."""
    ...

def compute_metrics(
    score: Score,
    resolution: int = 480,
    measure_resolution: int | None = None,
    *,
    pitch: str = "sounding",
) -> dict[str, Any]:
    """Compute objective evaluation metrics (NaN where undefined).

    Keys: n_pitches_used, n_pitch_classes_used, pitch_range,
    pitch_class_histogram, pitch_entropy, pitch_class_entropy, polyphony,
    polyphony_rate, empty_beat_rate, scale_consistency, groove_consistency.
    """
    ...

def pitch_in_scale_rate(
    score: Score,
    root: int,
    mode: str = "major",
    resolution: int = 480,
    *,
    pitch: str = "sounding",
) -> float:
    """Fraction of notes falling in the given scale (``root`` 0–11, ``mode`` ``"major"`` or ``"minor"``)."""
    ...
