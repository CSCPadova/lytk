"""Tests for the ML representations (Epic D) and their numpy interop (EDT4)."""

from __future__ import annotations

import numpy as np

import lytk

# A small 3-note phrase: c'4 d'4 e'2.
SRC = r"""\version "2.24.0"
\score { \new Staff { c'4 d'4 e'2 } \layout { } }
"""


def _doc():
    return lytk.from_lilypond_string(SRC)


# ---------------------------------------------------------------------------
# Note-array
# ---------------------------------------------------------------------------


class TestNoteArray:
    def test_shape_and_dtype(self):
        arr = lytk.to_note_array(_doc(), 480)
        assert arr.shape == (3, 4)
        assert arr.dtype == np.int32

    def test_values(self):
        arr = lytk.to_note_array(_doc(), 480)
        assert list(arr[:, 0]) == [0, 480, 960]  # onsets
        assert list(arr[:, 1]) == [480, 480, 960]  # durations
        assert list(arr[:, 2]) == [60, 62, 64]  # pitches (C4, D4, E4)

    def test_roundtrip_exact(self):
        arr = lytk.to_note_array(_doc(), 480)
        doc2 = lytk.from_note_array(arr, 480)
        assert np.array_equal(arr, lytk.to_note_array(doc2, 480))

    def test_bad_shape_raises(self):
        import pytest

        with pytest.raises(ValueError):
            lytk.from_note_array(np.zeros((3, 3), dtype=np.int32), 480)

    def test_zero_resolution_raises(self):
        import pytest

        with pytest.raises(ValueError, match="resolution"):
            lytk.to_note_array(_doc(), 0)
        with pytest.raises(ValueError, match="resolution"):
            lytk.from_note_array(np.zeros((0, 4), dtype=np.int32), 0)
        with pytest.raises(ValueError, match="resolution"):
            lytk.to_piano_roll(_doc(), 0)
        with pytest.raises(ValueError, match="resolution"):
            lytk.to_event_sequence(_doc(), 0)
        with pytest.raises(ValueError, match="resolution"):
            lytk.compute_metrics(_doc(), 0)

    def test_pitch_written_vs_sounding(self):
        xml = (
            '<?xml version="1.0" encoding="UTF-8"?>'
            '<score-partwise version="4.0"><part-list><score-part id="P1"><part-name>Clarinet</part-name></score-part></part-list>'
            '<part id="P1"><measure number="1"><attributes><divisions>1</divisions>'
            '<transpose><diatonic>-1</diatonic><chromatic>-2</chromatic></transpose></attributes>'
            '<note><pitch><step>D</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><type>quarter</type></note>'
            '</measure></part></score-partwise>'
        )
        score = lytk.from_musicxml_string(xml)
        # Written D4 (62) sounds as C4 (60).
        assert score.notes(pitch="sounding")[0][2] == 60
        assert score.notes(pitch="written")[0][2] == 62
        assert lytk.to_note_array(score, pitch="sounding")[0, 2] == 60
        assert lytk.to_note_array(score, pitch="written")[0, 2] == 62
        assert lytk.to_piano_roll(score, 4, pitch="written")[0, 62] > 0
        assert lytk.to_piano_roll(score, 4, pitch="sounding")[0, 60] > 0
        ev_w = lytk.to_event_sequence(score, 24, pitch="written")
        ev_s = lytk.to_event_sequence(score, 24, pitch="sounding")
        assert not np.array_equal(ev_w, ev_s)
        assert lytk.compute_metrics(score, pitch="sounding")["pitch_class_histogram"][0] == 1.0
        assert lytk.compute_metrics(score, pitch="written")["pitch_class_histogram"][2] == 1.0


# ---------------------------------------------------------------------------
# Event sequence
# ---------------------------------------------------------------------------


class TestEventSequence:
    def test_1d_int(self):
        ev = lytk.to_event_sequence(_doc(), 24)
        assert ev.ndim == 1
        assert ev.dtype == np.int64

    def test_roundtrip_onset_duration_pitch(self):
        doc = _doc()
        ev = lytk.to_event_sequence(doc, 24)
        back = lytk.from_event_sequence(ev, 24)
        a = lytk.to_note_array(back, 24)
        ref = lytk.to_note_array(doc, 24)
        assert np.array_equal(a[:, :3], ref[:, :3])

    def test_no_velocity_smaller_vocab(self):
        with_vel = lytk.to_event_sequence(_doc(), 24, encode_velocity=True)
        without = lytk.to_event_sequence(_doc(), 24, encode_velocity=False)
        # Dropping velocity events shortens the sequence.
        assert len(without) < len(with_vel)

    def test_vocab_helpers_and_negative_codes(self):
        assert lytk.event_vocab_size() == 128 + 128 + 100 + 32
        assert lytk.event_vocab_size(encode_velocity=False) == 128 + 128 + 100
        assert lytk.event_name(60) == "note-on:60"
        assert lytk.event_name(128 + 60) == "note-off:60"
        assert lytk.event_name(256) == "time-shift:1"
        assert lytk.event_name(356) == "velocity:0"
        assert lytk.event_name(9999) == "unknown:9999"
        # Negative / out-of-range codes must not corrupt decoding or panic.
        raw = np.array([-5, 60, 256, 128 + 60, 999999], dtype=np.int64)
        back = lytk.from_event_sequence(raw, 24)
        assert len(lytk.to_note_array(back, 24)) == 1


# ---------------------------------------------------------------------------
# Piano-roll
# ---------------------------------------------------------------------------


class TestPianoRoll:
    def test_shape_and_dtype(self):
        pr = lytk.to_piano_roll(_doc(), 4)  # quarter = 4 steps
        assert pr.shape == (16, 128)  # 4 + 4 + 8 steps
        assert pr.dtype == np.uint8

    def test_velocity_cells(self):
        pr = lytk.to_piano_roll(_doc(), 4)
        assert pr[0, 60] == 90  # default velocity, what to_midi plays
        assert pr[0, 59] == 0

    def test_binary_mode(self):
        pr = lytk.to_piano_roll(_doc(), 4, encode_velocity=False)
        assert pr[0, 60] == 1

    def test_roundtrip_distinct_pitches(self):
        doc = _doc()
        pr = lytk.to_piano_roll(doc, 4)
        back = lytk.from_piano_roll(pr, 4)
        a = lytk.to_note_array(back, 4)
        ref = lytk.to_note_array(doc, 4)
        assert np.array_equal(a[:, :3], ref[:, :3])

    def test_bad_shape_raises(self):
        import pytest

        with pytest.raises(ValueError):
            lytk.from_piano_roll(np.zeros((4, 64), dtype=np.uint8), 4)


# ---------------------------------------------------------------------------
# Objective metrics (EFT3)
# ---------------------------------------------------------------------------


class TestMetrics:
    def test_keys_and_basic_values(self):
        m = lytk.compute_metrics(_doc(), 480)
        assert m["n_pitches_used"] == 3  # C4, D4, E4
        assert m["n_pitch_classes_used"] == 3
        assert m["pitch_range"] == 4  # E4(64) - C4(60)
        # Sequential single notes → polyphony 1.
        assert m["polyphony"] == 1.0
        assert len(m["pitch_class_histogram"]) == 12

    def test_scale_consistency_c_major(self):
        # c'4 d'4 e'2 are all in C major.
        m = lytk.compute_metrics(_doc(), 480)
        assert m["scale_consistency"] == 1.0

    def test_pitch_class_histogram_normalized(self):
        m = lytk.compute_metrics(_doc(), 480)
        hist = m["pitch_class_histogram"]
        assert abs(sum(hist) - 1.0) < 1e-9

    def test_pitch_in_scale_rate(self):
        assert lytk.pitch_in_scale_rate(_doc(), root=0, mode="major") == 1.0
        assert lytk.pitch_in_scale_rate(_doc(), root=0, mode="minor") == 2 / 3
        import pytest

        with pytest.raises(ValueError, match="mode"):
            lytk.pitch_in_scale_rate(_doc(), root=0, mode="locrian")


# ---------------------------------------------------------------------------
# DLPack interop
#
# Every representation is returned as a real numpy array, and numpy implements
# the DLPack protocol (`__dlpack__` since 1.22), so torch / JAX / CuPy /
# TensorFlow consume lytk arrays zero-copy without lytk depending on any of
# them. These tests pin that guarantee.
# ---------------------------------------------------------------------------


def test_representations_export_dlpack():
    doc = _doc()
    for arr in (
        lytk.to_note_array(doc),
        lytk.to_piano_roll(doc),
        lytk.to_event_sequence(doc),
    ):
        assert hasattr(arr, "__dlpack__")
        # kDLCPU == 1; the second element is the device id.
        assert arr.__dlpack_device__()[0] == 1


def test_dlpack_exchange_is_zero_copy():
    arr = lytk.to_note_array(_doc())
    view = np.from_dlpack(arr)
    assert view.shape == arr.shape and view.dtype == arr.dtype
    view[0, 0] = 12345
    assert arr[0, 0] == 12345, "DLPack exchange copied instead of sharing memory"
