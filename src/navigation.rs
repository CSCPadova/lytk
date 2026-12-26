//! Read-only **structured note navigation** for [`Score`], exposed to Python
//! as typed, walkable objects.
//!
//! Complements the flat `Score.notes()` tuples and the `to_dict()` JSON blob
//! with a typed `Part → Measure → Voice → Note/Rest/Chord` tree (each note
//! carrying a [`Pitch`]). Every wrapper owns a clone of its IR node, so the
//! objects outlive the parent score and never alias mutable state.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use pyo3::prelude::*;

use crate::ir::articulation::StartStop;
use crate::ir::direction::Barline;
use crate::ir::duration::Duration;
use crate::ir::measure::Measure;
use crate::ir::note::{Chord, Note, Rest, VoiceElement};
use crate::ir::part::Part;
use crate::ir::pitch::Pitch;
use crate::ir::voice::Voice;

/// A duration in quarter-note lengths (a `1/4` note = `1.0`).
fn quarter_length(d: &Duration) -> f64 {
    let f = d.actual_duration();
    (*f.numer() as f64 / *f.denom() as f64) * 4.0
}

/// A duration as an exact `(numerator, denominator)` fraction of a whole note.
fn duration_fraction(d: &Duration) -> (i64, i64) {
    let f = d.actual_duration();
    (*f.numer(), *f.denom())
}

fn barline_dict<'py>(py: Python<'py>, bl: &Barline) -> PyResult<Bound<'py, pyo3::types::PyDict>> {
    let d = pyo3::types::PyDict::new_bound(py);
    d.set_item("style", bl.style.as_str())?;
    d.set_item("repeat", bl.repeat_direction.map(|r| r.as_str()))?;
    d.set_item("repeat_times", bl.repeat_times)?;
    d.set_item("ending_number", bl.ending_number)?;
    d.set_item("ending_type", bl.ending_type.map(|e| e.as_str()))?;
    Ok(d)
}

// ---------------------------------------------------------------------------
// Pitch
// ---------------------------------------------------------------------------

/// A note's pitch: diatonic step, chromatic alteration, octave, MIDI number.
#[pyclass(name = "Pitch", module = "lytk", frozen, eq)]
#[derive(Clone, PartialEq, Eq)]
pub struct PyPitch {
    pub(crate) inner: Pitch,
}

#[pymethods]
impl PyPitch {
    /// Diatonic step name, e.g. ``"C"``.
    #[getter]
    fn step(&self) -> String {
        self.inner.step.name().to_string()
    }

    /// Chromatic alteration in semitones (1.0 = sharp, -1.0 = flat, 0.5 = quarter-sharp).
    #[getter]
    fn alter(&self) -> f64 {
        *self.inner.alter.numer() as f64 / *self.inner.alter.denom() as f64
    }

    /// Exact chromatic alteration as a ``(numerator, denominator)`` fraction of a semitone.
    #[getter]
    fn alter_fraction(&self) -> (i32, i32) {
        (*self.inner.alter.numer(), *self.inner.alter.denom())
    }

    /// Octave number (middle C = octave 4).
    #[getter]
    fn octave(&self) -> i32 {
        self.inner.octave
    }

    /// MIDI note number (middle C = 60).
    #[getter]
    fn midi(&self) -> i32 {
        self.inner.midi_number()
    }

    /// Scientific pitch name with accidentals, e.g. ``"C#4"`` / ``"Eb3"``.
    #[getter]
    fn name(&self) -> String {
        let acc = if self.inner.alter.is_integer() {
            let a = self.inner.alter.to_integer();
            if a > 0 {
                "#".repeat(a as usize)
            } else if a < 0 {
                "b".repeat((-a) as usize)
            } else {
                String::new()
            }
        } else {
            let f = self.alter();
            format!("{f:+}")
        };
        format!("{}{}{}", self.inner.step.name(), acc, self.inner.octave)
    }

    fn __hash__(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.inner.hash(&mut h);
        h.finish()
    }

    fn __repr__(&self) -> String {
        format!("<Pitch {}>", self.name())
    }
}

// ---------------------------------------------------------------------------
// Note / Rest / Chord
// ---------------------------------------------------------------------------

/// A single pitched note.
#[pyclass(name = "Note", module = "lytk", frozen, eq)]
#[derive(Clone, PartialEq)]
pub struct PyNote {
    pub(crate) inner: Note,
}

#[pymethods]
impl PyNote {
    /// The note's :class:`Pitch`.
    #[getter]
    fn pitch(&self) -> PyPitch {
        PyPitch {
            inner: self.inner.pitch,
        }
    }

    /// MIDI note number (shortcut for ``note.pitch.midi``).
    #[getter]
    fn midi(&self) -> i32 {
        self.inner.pitch.midi_number()
    }

    /// Duration in quarter-note lengths.
    #[getter]
    fn duration(&self) -> f64 {
        quarter_length(&self.inner.duration)
    }

    /// Exact duration as a ``(numerator, denominator)`` fraction of a whole note.
    #[getter]
    fn duration_fraction(&self) -> (i64, i64) {
        duration_fraction(&self.inner.duration)
    }

    /// 1-based voice number.
    #[getter]
    fn voice(&self) -> u8 {
        self.inner.voice
    }

    /// 1-based staff number.
    #[getter]
    fn staff(&self) -> u8 {
        self.inner.staff
    }

    /// Whether this is a grace note.
    #[getter]
    fn is_grace(&self) -> bool {
        self.inner.is_grace
    }

    /// Whether this grace note carries a slash (acciaccatura).
    #[getter]
    fn grace_slash(&self) -> bool {
        self.inner.grace_slash
    }

    /// Whether this grace note follows its principal note (``\afterGrace``).
    #[getter]
    fn after_grace(&self) -> bool {
        self.inner.after_grace
    }

    /// Whether this is a cue-size note.
    #[getter]
    fn is_cue(&self) -> bool {
        self.inner.is_cue
    }

    /// Number of tremolo strokes on this note (0 if none).
    #[getter]
    fn tremolo_marks(&self) -> u8 {
        self.inner.tremolo_marks
    }

    /// Stem direction (``"up"``, ``"down"``, ``"none"``, ``"double"``) or ``None``.
    #[getter]
    fn stem_direction(&self) -> Option<String> {
        self.inner.stem_direction.map(|s| s.as_str().to_string())
    }

    /// Notehead shape name (e.g. ``"x"``, ``"diamond"``) or ``None``.
    #[getter]
    fn notehead(&self) -> Option<String> {
        self.inner.notehead.map(|n| n.as_str().to_string())
    }

    /// Fermata shape name (e.g. ``"normal"``, ``"angled"``) or ``None``.
    #[getter]
    fn fermata(&self) -> Option<String> {
        self.inner
            .fermata
            .as_ref()
            .map(|f| f.shape.as_str().to_string())
    }

    /// The MIDI velocity (1–127) the note was played with, when known (from a
    /// MIDI file or a MusicXML ``dynamics`` attribute); ``None`` otherwise.
    #[getter]
    fn velocity(&self) -> Option<u8> {
        self.inner.velocity
    }

    /// Tie events on this note, as ``"start"`` / ``"stop"`` / ``"continue"``.
    #[getter]
    fn ties(&self) -> Vec<String> {
        self.inner
            .ties
            .iter()
            .map(|t| start_stop(&t.tie_type).to_string())
            .collect()
    }

    /// Slur events on this note, as ``(type, number)`` tuples.
    #[getter]
    fn slurs(&self) -> Vec<(String, u8)> {
        self.inner
            .slurs
            .iter()
            .map(|s| (start_stop(&s.slur_type).to_string(), s.number))
            .collect()
    }

    /// Articulation names (e.g. ``"staccato"``, ``"accent"``).
    #[getter]
    fn articulations(&self) -> Vec<String> {
        self.inner
            .articulations
            .iter()
            .map(|a| a.name.to_string())
            .collect()
    }

    /// Ornament names (e.g. ``"trill-mark"``, ``"mordent"``).
    #[getter]
    fn ornaments(&self) -> Vec<String> {
        self.inner
            .ornaments
            .iter()
            .map(|o| o.name.to_string())
            .collect()
    }

    /// Technical markings as ``(name, value)`` tuples (e.g. ``("fingering", "3")``).
    #[getter]
    fn technicals(&self) -> Vec<(String, String)> {
        self.inner
            .technicals
            .iter()
            .map(|t| (t.name.to_string(), t.value.clone()))
            .collect()
    }

    /// Beam events as ``(number, type)`` tuples (e.g. ``(1, "begin")``).
    #[getter]
    fn beams(&self) -> Vec<(u8, String)> {
        self.inner
            .beams
            .iter()
            .map(|b| (b.number, b.beam_type.to_string()))
            .collect()
    }

    /// Tuplet ratio ``(actual, normal)`` if scaled, else ``None``.
    #[getter]
    fn tuplet(&self) -> Option<(u8, u8)> {
        let d = &self.inner.duration;
        if d.tuplet_actual != 1 || d.tuplet_normal != 1 {
            Some((d.tuplet_actual, d.tuplet_normal))
        } else {
            None
        }
    }

    /// Lyric syllables attached to this note.
    #[getter]
    fn lyrics(&self) -> Vec<String> {
        self.inner.lyrics.iter().map(|l| l.text.clone()).collect()
    }

    /// The note's syllables with their verse: dicts of `verse`, `name`,
    /// `text`, `syllabic` (`"single"`, `"begin"`, `"middle"`, `"end"`),
    /// `extend` and `elision` (words sung on one note, joined with `‿`).
    #[getter]
    fn lyric_syllables<'py>(
        &self,
        py: Python<'py>,
    ) -> PyResult<Vec<Bound<'py, pyo3::types::PyDict>>> {
        use crate::ir::articulation::SyllabicType;
        self.inner
            .lyrics
            .iter()
            .map(|l| {
                let d = pyo3::types::PyDict::new_bound(py);
                d.set_item("verse", l.number)?;
                d.set_item("name", l.name.clone())?;
                d.set_item("text", l.text.clone())?;
                let syllabic = match l.syllabic {
                    SyllabicType::Single => "single",
                    SyllabicType::Begin => "begin",
                    SyllabicType::Middle => "middle",
                    SyllabicType::End => "end",
                };
                d.set_item("syllabic", syllabic)?;
                d.set_item("extend", l.extend)?;
                d.set_item("elision", l.elision)?;
                Ok(d)
            })
            .collect()
    }

    fn __repr__(&self) -> String {
        format!(
            "<Note {} dur={}>",
            PyPitch {
                inner: self.inner.pitch
            }
            .name(),
            self.duration()
        )
    }
}

/// A rest (silence) or spacer.
#[pyclass(name = "Rest", module = "lytk", frozen, eq)]
#[derive(Clone, PartialEq)]
pub struct PyRest {
    pub(crate) inner: Rest,
}

#[pymethods]
impl PyRest {
    #[getter]
    fn duration(&self) -> f64 {
        quarter_length(&self.inner.duration)
    }

    #[getter]
    fn duration_fraction(&self) -> (i64, i64) {
        duration_fraction(&self.inner.duration)
    }

    #[getter]
    fn voice(&self) -> u8 {
        self.inner.voice
    }

    #[getter]
    fn staff(&self) -> u8 {
        self.inner.staff
    }

    /// Whether this is a whole-measure rest.
    #[getter]
    fn is_measure_rest(&self) -> bool {
        self.inner.is_measure_rest
    }

    /// Whether this is an invisible spacer (LilyPond ``s``).
    #[getter]
    fn is_spacer(&self) -> bool {
        self.inner.is_spacer
    }

    fn __repr__(&self) -> String {
        format!("<Rest dur={}>", self.duration())
    }
}

/// A chord — several notes sounding together with a shared duration.
#[pyclass(name = "Chord", module = "lytk", frozen, eq)]
#[derive(Clone, PartialEq)]
pub struct PyChord {
    pub(crate) inner: Chord,
}

#[pymethods]
impl PyChord {
    #[getter]
    fn duration(&self) -> f64 {
        quarter_length(&self.inner.duration)
    }

    #[getter]
    fn duration_fraction(&self) -> (i64, i64) {
        duration_fraction(&self.inner.duration)
    }

    #[getter]
    fn voice(&self) -> u8 {
        self.inner.voice
    }

    #[getter]
    fn staff(&self) -> u8 {
        self.inner.staff
    }

    /// The chord's notes, as :class:`Note` objects.
    #[getter]
    fn notes(&self) -> Vec<PyNote> {
        self.inner
            .notes
            .iter()
            .map(|n| PyNote { inner: n.clone() })
            .collect()
    }

    fn __len__(&self) -> usize {
        self.inner.notes.len()
    }

    fn __repr__(&self) -> String {
        let names: Vec<String> = self
            .inner
            .notes
            .iter()
            .map(|n| PyPitch { inner: n.pitch }.name())
            .collect();
        format!("<Chord [{}] dur={}>", names.join(", "), self.duration())
    }
}

/// Convert a voice element into its Python wrapper object.
fn element_to_py(py: Python<'_>, el: &VoiceElement) -> PyObject {
    match el {
        VoiceElement::Note(n) => PyNote {
            inner: (**n).clone(),
        }
        .into_py(py),
        VoiceElement::Rest(r) => PyRest { inner: r.clone() }.into_py(py),
        VoiceElement::Chord(c) => PyChord { inner: c.clone() }.into_py(py),
    }
}

/// Collect every sounding [`Note`] in an element stream (chord members included).
fn collect_notes(elements: &[VoiceElement]) -> Vec<PyNote> {
    elements
        .iter()
        .flat_map(VoiceElement::notes)
        .map(|n| PyNote { inner: n.clone() })
        .collect()
}

// ---------------------------------------------------------------------------
// Voice / Measure / Part
// ---------------------------------------------------------------------------

/// A voice within a measure — one rhythmic stream of notes/rests/chords.
#[pyclass(name = "Voice", module = "lytk", frozen, eq)]
#[derive(Clone, PartialEq)]
pub struct PyVoice {
    pub(crate) inner: Voice,
}

#[pymethods]
impl PyVoice {
    /// 1-based voice number.
    #[getter]
    fn number(&self) -> u8 {
        self.inner.number
    }

    /// The voice's elements, as a list of :class:`Note` / :class:`Rest` /
    /// :class:`Chord` objects.
    #[getter]
    fn elements(&self, py: Python<'_>) -> Vec<PyObject> {
        self.inner
            .elements
            .iter()
            .map(|e| element_to_py(py, e))
            .collect()
    }

    /// Every sounding note in the voice (chord members flattened).
    #[getter]
    fn notes(&self) -> Vec<PyNote> {
        collect_notes(&self.inner.elements)
    }

    fn __len__(&self) -> usize {
        self.inner.elements.len()
    }

    fn __repr__(&self) -> String {
        format!(
            "<Voice {} elements={}>",
            self.inner.number,
            self.inner.elements.len()
        )
    }
}

/// A single measure / bar.
#[pyclass(name = "Measure", module = "lytk", frozen, eq)]
#[derive(Clone, PartialEq)]
pub struct PyMeasure {
    pub(crate) inner: Measure,
}

#[pymethods]
impl PyMeasure {
    /// 1-based measure number.
    #[getter]
    fn number(&self) -> u32 {
        self.inner.number
    }

    /// Original non-numeric label (e.g. ``"3A"``), or *None*.
    #[getter]
    fn number_label(&self) -> Option<String> {
        self.inner.number_label.clone()
    }

    /// Whether this is an implicit measure (anacrusis / pickup).
    #[getter]
    fn implicit(&self) -> bool {
        self.inner.implicit
    }

    /// Whether this measure is senza-misura (free time, no bar length).
    #[getter]
    fn senza_misura(&self) -> bool {
        self.inner.senza_misura
    }

    /// Number of preceding measures repeated by a measure-repeat sign, or *None*.
    #[getter]
    fn measure_repeat(&self) -> Option<u8> {
        self.inner.measure_repeat
    }

    /// Time signature taking effect here, as ``(beats, beat_type, symbol)``,
    /// or *None* if unchanged from the previous measure.
    #[getter]
    fn time_signature(&self) -> Option<(String, u8, Option<String>)> {
        self.inner
            .attributes
            .as_ref()
            .and_then(|a| a.time.as_ref())
            .map(|t| {
                (
                    t.beats.clone(),
                    t.beat_type,
                    t.symbol.map(|s| s.to_string()),
                )
            })
    }

    /// Key signature taking effect here, as ``(fifths, mode)``, or *None*.
    #[getter]
    fn key_signature(&self) -> Option<(i8, String)> {
        self.inner
            .attributes
            .as_ref()
            .and_then(|a| a.key.as_ref())
            .map(|k| (k.fifths, k.mode.as_str().to_string()))
    }

    /// Clefs taking effect at this measure, mapping 1-based staff number to
    /// ``(sign, line, octave_change)``.
    #[getter]
    fn clefs(&self) -> HashMap<u8, (String, u8, i8)> {
        self.inner
            .attributes
            .as_ref()
            .map(|a| {
                a.clefs
                    .iter()
                    .map(|(&staff, c)| {
                        (
                            staff,
                            (c.sign.as_str().to_string(), c.line, c.octave_change),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Chord symbols (harmonies) in this measure, as dicts with ``root``,
    /// ``kind``, ``bass``, ``offset`` (quarter notes) and ``function``.
    #[getter]
    fn harmonies<'py>(&self, py: Python<'py>) -> PyResult<Vec<Bound<'py, pyo3::types::PyDict>>> {
        self.inner
            .harmonies
            .iter()
            .map(|h| {
                let d = pyo3::types::PyDict::new_bound(py);
                d.set_item("root", (h.root.step.name(), h.root.alter))?;
                d.set_item("kind", h.kind.as_str())?;
                d.set_item("bass", h.bass.as_ref().map(|b| (b.step.name(), b.alter)))?;
                let off_q = (*h.offset.numer() as f64 / *h.offset.denom() as f64) * 4.0;
                d.set_item("offset", off_q)?;
                d.set_item("function", h.function.clone())?;
                Ok(d)
            })
            .collect()
    }

    /// Left barline metadata dict, or *None*.
    #[getter]
    fn left_barline<'py>(
        &self,
        py: Python<'py>,
    ) -> PyResult<Option<Bound<'py, pyo3::types::PyDict>>> {
        self.inner
            .left_barline
            .as_ref()
            .map(|b| barline_dict(py, b))
            .transpose()
    }

    /// Right barline metadata dict, or *None*.
    #[getter]
    fn right_barline<'py>(
        &self,
        py: Python<'py>,
    ) -> PyResult<Option<Bound<'py, pyo3::types::PyDict>>> {
        self.inner
            .right_barline
            .as_ref()
            .map(|b| barline_dict(py, b))
            .transpose()
    }

    /// The measure's voices.
    #[getter]
    fn voices(&self) -> Vec<PyVoice> {
        self.inner
            .voices
            .iter()
            .map(|v| PyVoice { inner: v.clone() })
            .collect()
    }

    /// Every sounding note across all voices in this measure.
    #[getter]
    fn notes(&self) -> Vec<PyNote> {
        self.inner
            .voices
            .iter()
            .flat_map(|v| collect_notes(&v.elements))
            .collect()
    }

    fn __len__(&self) -> usize {
        self.inner.voices.len()
    }

    fn __repr__(&self) -> String {
        format!(
            "<Measure {} voices={}>",
            self.inner.number,
            self.inner.voices.len()
        )
    }
}

/// A single instrument part — a sequence of measures.
#[pyclass(name = "Part", module = "lytk", frozen, eq)]
#[derive(Clone, PartialEq)]
pub struct PyPart {
    pub(crate) inner: Part,
}

impl PyPart {
    /// Build a navigation wrapper from an IR part (crate-internal).
    pub(crate) fn from_ir(part: &Part) -> Self {
        PyPart {
            inner: part.clone(),
        }
    }
}

#[pymethods]
impl PyPart {
    /// Full instrument name (may be empty).
    #[getter]
    fn name(&self) -> String {
        self.inner.name.clone()
    }

    /// Abbreviated instrument name.
    #[getter]
    fn abbreviation(&self) -> String {
        self.inner.abbreviation.clone()
    }

    /// Unique part identifier.
    #[getter]
    fn part_id(&self) -> String {
        self.inner.part_id.clone()
    }

    /// MIDI program number (0-indexed General MIDI program).
    #[getter]
    fn midi_program(&self) -> u8 {
        self.inner.midi_program
    }

    /// MIDI instrument name (e.g. ``"violin"``; may be empty).
    #[getter]
    fn midi_instrument(&self) -> String {
        self.inner.midi_instrument.clone()
    }

    /// MIDI channel (1–16, or 0 if unset).
    #[getter]
    fn midi_channel(&self) -> u8 {
        self.inner.midi_channel
    }

    /// Number of staves (e.g. 2 for piano).
    #[getter]
    fn staves(&self) -> u8 {
        self.inner.staves
    }

    /// The part's measures.
    #[getter]
    fn measures(&self) -> Vec<PyMeasure> {
        self.inner
            .measures
            .iter()
            .map(|m| PyMeasure { inner: m.clone() })
            .collect()
    }

    /// Every sounding note in the part (all measures, voices, chord members).
    #[getter]
    fn notes(&self) -> Vec<PyNote> {
        self.inner
            .measures
            .iter()
            .flat_map(|m| m.voices.iter())
            .flat_map(|v| collect_notes(&v.elements))
            .collect()
    }

    fn __len__(&self) -> usize {
        self.inner.measures.len()
    }

    fn __repr__(&self) -> String {
        let label = if self.inner.name.is_empty() {
            &self.inner.part_id
        } else {
            &self.inner.name
        };
        format!("<Part {:?} measures={}>", label, self.inner.measures.len())
    }
}

/// String label for a tie/slur start-stop value.
fn start_stop(s: &StartStop) -> &'static str {
    use StartStop::*;
    match s {
        Start => "start",
        Stop => "stop",
        Continue => "continue",
    }
}

/// Register the navigation classes on the `_core` module.
pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<PyPitch>()?;
    m.add_class::<PyNote>()?;
    m.add_class::<PyRest>()?;
    m.add_class::<PyChord>()?;
    m.add_class::<PyVoice>()?;
    m.add_class::<PyMeasure>()?;
    m.add_class::<PyPart>()?;
    Ok(())
}
