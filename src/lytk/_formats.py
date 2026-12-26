"""Shared format tables and reader/writer dispatch for CLI and datasets."""

from __future__ import annotations

from pathlib import Path
from typing import Any, Sequence

from lytk import _core

# Canonical short format names used by the CLI (`--format` / `--from`).
EXT_TO_CLI_FORMAT: dict[str, str] = {
    ".ly": "ly",
    ".ily": "ly",
    ".xml": "xml",
    ".musicxml": "xml",
    ".mxl": "mxl",
    ".mid": "midi",
    ".midi": "midi",
    ".abc": "abc",
    ".krn": "krn",
    ".kern": "krn",
}

CLI_FORMAT_TO_EXT: dict[str, str] = {
    "ly": ".ly",
    "xml": ".xml",
    "mxl": ".mxl",
    "midi": ".mid",
    "abc": ".abc",
    "krn": ".krn",
}

# Long format names used by `lytk.datasets` (e.g. `RecordsDataset(format=...)`).
CLI_TO_DATASET_FORMAT: dict[str, str] = {
    "ly": "lilypond",
    "xml": "musicxml",
    "mxl": "musicxml",
    "midi": "midi",
    "abc": "abc",
    "krn": "humdrum",
}

FORMAT_OF_EXT: dict[str, str] = {
    ext: CLI_TO_DATASET_FORMAT[short] for ext, short in EXT_TO_CLI_FORMAT.items()
}

SUPPORTED_EXTENSIONS: set[str] = set(EXT_TO_CLI_FORMAT)

# Formats a record's text can hold (MIDI is binary).
TEXT_FORMATS: tuple[str, ...] = ("lilypond", "musicxml", "abc", "humdrum")

# Every accepted spelling (CLI or dataset name) -> CLI short name.
FORMAT_ALIASES: dict[str, str] = {
    **{short: short for short in CLI_FORMAT_TO_EXT},
    "ily": "ly",
    "lilypond": "ly",
    "musicxml": "xml",
    "mid": "midi",
    "kern": "krn",
    "humdrum": "krn",
}


def read_scores(
    source: str | Path,
    fmt: str,
    *,
    from_text: bool = False,
    movements: str = "first",
    language: str | None = None,
    include_paths: Sequence[str | Path] | None = None,
    strict: bool = False,
    quantize: int | None = None,
    swing: bool | None = None,
) -> list[_core.Score]:
    """Read one movement (``movements="first"``) or all movements
    (``movements="all"``) from a file or text into :class:`lytk.Score` objects.

    Accepts either long dataset format names (``"lilypond"``, ``"musicxml"``,
    ``"abc"``, ``"humdrum"``, ``"midi"``) or CLI short names (``"ly"``,
    ``"xml"``, ``"mxl"``, ``"abc"``, ``"krn"``, ``"midi"``).
    """
    short = FORMAT_ALIASES.get(fmt)
    if short is None:
        raise ValueError(f"unsupported format: {fmt!r}")
    every = movements == "all"
    if short == "ly":
        opts: dict[str, Any] = {"language": language, "strict": strict}
        if include_paths is not None:
            opts["include_paths"] = [str(p) for p in include_paths]
        if from_text:
            text = str(source)
            return (
                _core.from_lilypond_movements_string(text, **opts)
                if every
                else [_core.from_lilypond_string(text, **opts)]
            )
        return (
            _core.from_lilypond_movements(source, **opts)
            if every
            else [_core.from_lilypond(source, **opts)]
        )
    if short == "abc":
        if from_text:
            text = str(source)
            return (
                _core.from_abc_tunes_string(text)
                if every
                else [_core.from_abc_string(text)]
            )
        return _core.from_abc_tunes(source) if every else [_core.from_abc(source)]
    if short in ("xml", "mxl"):
        score = (
            _core.from_musicxml_string(str(source))
            if from_text
            else _core.from_musicxml(source)
        )
        return [score]
    if short == "krn":
        score = (
            _core.from_humdrum_string(str(source))
            if from_text
            else _core.from_humdrum(source)
        )
        return [score]
    if short == "midi" and not from_text:
        return [_core.from_midi(source, quantize=quantize, swing=swing)]
    raise ValueError(f"unsupported format: {fmt!r}")
