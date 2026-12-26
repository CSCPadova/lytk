//! PyO3 bindings — the `lytk._core` extension module.
//!
//! Every function and method here that reads, writes or transforms music runs
//! inside [`guard`], so a Rust panic reaches Python as `lytk.InternalError`.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

use numpy::ndarray::{Array1, Array2};
use numpy::{IntoPyArray, PyArray1, PyArray2, PyReadonlyArray1, PyReadonlyArray2};
use pyo3::exceptions::{PyIOError, PyValueError};
use pyo3::prelude::*;
use pyo3::sync::GILOnceCell;
use pyo3::types::{PyBytes, PyDict, PyModule, PyTuple, PyType};

use crate::adapters::{FromIrAdapter, ToIrAdapter};
use crate::diagnostics::Diagnostic;
use crate::ir::interval::Interval;
use crate::ir::language::{PitchLanguage, PitchMode};
use crate::ir::pitch::{parse_tonic as _core_parse_tonic, Alter, Pitch, PitchStep};
use crate::ir::Score;
use crate::representations::event_sequence::{EventOptions, EventSequence};
use crate::representations::note_array::{NoteArray, NoteRow};
use crate::representations::piano_roll::{PianoRoll, PITCH_COUNT};
use crate::{adapters, ir, navigation, representations, transforms};

// ---------------------------------------------------------------------------
// Errors and the per-thread panic firewall
// ---------------------------------------------------------------------------

#[allow(unexpected_cfgs)]
mod errors {
    use pyo3::create_exception;

    create_exception!(
        lytk,
        LytkError,
        pyo3::exceptions::PyException,
        "Base class of the errors lytk raises itself."
    );
    create_exception!(
        lytk,
        InternalError,
        LytkError,
        "A bug in lytk: the Rust code panicked. The input is not to blame; please \
         report it at https://github.com/CSCPadova/lytk/issues."
    );
}
use errors::{InternalError, LytkError};

static PARSE_ERROR: GILOnceCell<Py<PyType>> = GILOnceCell::new();
static SYNTAX_ERROR: GILOnceCell<Py<PyType>> = GILOnceCell::new();

fn new_exception(
    py: Python<'_>,
    name: &str,
    bases: Vec<Bound<'_, PyType>>,
    doc: &str,
) -> PyResult<Py<PyType>> {
    let namespace = PyDict::new_bound(py);
    namespace.set_item("__module__", "lytk")?;
    namespace.set_item("__doc__", doc)?;
    let class =
        py.get_type_bound::<PyType>()
            .call1((name, PyTuple::new_bound(py, bases), namespace))?;
    Ok(class.downcast_into::<PyType>()?.unbind())
}

fn parse_error_type(py: Python<'_>) -> PyResult<&Bound<'_, PyType>> {
    let class = PARSE_ERROR.get_or_try_init(py, || {
        new_exception(
            py,
            "ParseError",
            vec![
                py.get_type_bound::<LytkError>(),
                py.get_type_bound::<PyValueError>(),
            ],
            "The input could not be read: malformed, not the format expected, or \
             past the reader's bounds. A ValueError too.",
        )
    })?;
    Ok(class.bind(py))
}

fn syntax_error_type(py: Python<'_>) -> PyResult<&Bound<'_, PyType>> {
    let class = SYNTAX_ERROR.get_or_try_init(py, || {
        new_exception(
            py,
            "LilyPondSyntaxError",
            vec![parse_error_type(py)?.clone()],
            "LilyPond read with strict=True has errors. Its ``diagnostics`` \
             attribute lists them, with the warnings.",
        )
    })?;
    Ok(class.bind(py))
}

fn parse_error(message: String) -> PyErr {
    Python::with_gil(|py| match parse_error_type(py) {
        Ok(class) => PyErr::from_type_bound(class.clone(), message),
        Err(e) => e,
    })
}

fn read_err(e: adapters::AdapterError) -> PyErr {
    match e {
        adapters::AdapterError::Io(_) => PyIOError::new_err(e.to_string()),
        _ => parse_error(e.to_string()),
    }
}

fn adapter_err(e: adapters::AdapterError) -> PyErr {
    let msg = e.to_string();
    match e {
        adapters::AdapterError::Io(_) => PyIOError::new_err(msg),
        _ => PyValueError::new_err(msg),
    }
}

thread_local! {
    static GUARDED: Cell<u32> = const { Cell::new(0) };
    static LAST_PANIC: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".to_string())
}

/// Install (once) a panic hook that suppresses stderr and captures locations
/// only on threads actively running inside [`guard`] or lytk's own LilyPond
/// walker thread, leaving unrelated Rust extensions untouched.
fn install_panic_hook() {
    static HOOK: std::sync::Once = std::sync::Once::new();
    HOOK.call_once(|| {
        let default = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let in_guard = GUARDED.with(|g| g.get() > 0);
            let is_ly_worker = std::thread::current().name() == Some("lytk-ly-reader");
            if !in_guard && !is_ly_worker {
                default(info);
                return;
            }
            let location = info
                .location()
                .map(|l| format!(" (at {}:{})", l.file(), l.line()))
                .unwrap_or_default();
            let message = format!("{}{location}", panic_message(info.payload()));
            if in_guard {
                LAST_PANIC.with(|slot| *slot.borrow_mut() = Some(message));
            }
        }));
    });
}

fn guard<T>(f: impl FnOnce() -> PyResult<T>) -> PyResult<T> {
    GUARDED.with(|g| g.set(g.get() + 1));
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    GUARDED.with(|g| g.set(g.get().saturating_sub(1)));
    result.unwrap_or_else(|payload| {
        let detail = LAST_PANIC
            .with(|slot| slot.borrow_mut().take())
            .unwrap_or_else(|| panic_message(&*payload));
        Err(InternalError::new_err(format!(
            "lytk panicked: {detail}. This is a bug in lytk, not in the input; please \
             report it at https://github.com/CSCPadova/lytk/issues"
        )))
    })
}

fn write_opt(path: Option<PathBuf>, text: &str) -> PyResult<()> {
    if let Some(p) = path {
        std::fs::write(p, text).map_err(|e| PyIOError::new_err(e.to_string()))?;
    }
    Ok(())
}

fn require_resolution(resolution: u16) -> PyResult<u16> {
    if resolution == 0 {
        return Err(PyValueError::new_err("resolution must be >= 1"));
    }
    Ok(resolution)
}

fn parse_pitch_mode(pitch: &str) -> PyResult<bool> {
    match pitch {
        "sounding" => Ok(true),
        "written" => Ok(false),
        other => Err(PyValueError::new_err(format!(
            "pitch must be \"sounding\" or \"written\", not {other:?}"
        ))),
    }
}

fn ir_from_json<T: serde::de::DeserializeOwned>(json: &str) -> PyResult<T> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|e| parse_error(e.to_string()))?;
    check_ir_values(&value).map_err(parse_error)?;
    ir::json::from_value(value).map_err(parse_error)
}

fn ir_to_json<T: serde::Serialize>(ir: &T, pretty: bool) -> PyResult<String> {
    let value = ir::json::to_value(ir).map_err(|e| PyValueError::new_err(e.to_string()))?;
    let text = if pretty {
        serde_json::to_string_pretty(&value)
    } else {
        serde_json::to_string(&value)
    };
    text.map_err(|e| PyValueError::new_err(e.to_string()))
}

fn check_ir_values(value: &serde_json::Value) -> Result<(), String> {
    use serde_json::Value;
    const DURATION_TERM_MAX: i64 = 1 << 30;
    let ratio = |v: &Value| Some((v.get(0)?.as_i64()?, v.get(1)?.as_i64()?));
    let bad = |what: String| Err(format!("invalid IR: {what}"));
    match value {
        Value::Object(map) => {
            for (key, v) in map {
                match key.as_str() {
                    "beat_type" | "tuplet_actual" | "tuplet_normal" | "actual" | "normal"
                        if v.as_u64() == Some(0) =>
                    {
                        return bad(format!("{key} is 0"));
                    }
                    "base" | "offset" => match ratio(v) {
                        Some((n, d))
                            if (0..=DURATION_TERM_MAX).contains(&n)
                                && (1..=DURATION_TERM_MAX).contains(&d) => {}
                        Some(_) => return bad(format!("{key} {v} out of range")),
                        None => check_ir_values(v)?,
                    },
                    "lilypond_version"
                        if v.as_str().is_some_and(|s| {
                            s.parse::<adapters::ly_to_ir::LilyPondVersion>().is_err()
                        }) =>
                    {
                        return bad(format!("lilypond_version {v} is not a LilyPond version"));
                    }
                    "octave" if v.as_i64().is_some_and(|o| !(-128..=127).contains(&o)) => {
                        return bad(format!("octave {v} out of range -128..=127"));
                    }
                    "alter" => {
                        let ok = match ratio(v) {
                            Some((n, d)) => d > 0 && i128::from(n).abs() <= 4 * i128::from(d),
                            None => v.as_f64().is_none_or(|x| x.is_finite() && x.abs() <= 4.0),
                        };
                        if !ok {
                            return bad(format!("alteration {v} out of range"));
                        }
                    }
                    "beats"
                        if v.as_str().is_some_and(|b| {
                            ir::measure::TimeSignature::parse_terms(b).count() > 64
                                || ir::measure::TimeSignature::parse_terms(b).any(|n| n > 10_000)
                        }) =>
                    {
                        return bad(format!("time signature beats {v} out of range"));
                    }
                    _ => check_ir_values(v)?,
                }
            }
            Ok(())
        }
        Value::Array(items) => items.iter().try_for_each(check_ir_values),
        _ => Ok(()),
    }
}

#[pyfunction]
fn _panic_for_tests(message: &str) -> PyResult<()> {
    guard(|| panic!("{message}"))
}

// ---------------------------------------------------------------------------
// Diagnostics
// ---------------------------------------------------------------------------

/// One finding of the LilyPond reader: ``severity`` is ``"error"`` (LilyPond
/// rejects the input) or ``"warning"`` (lytk does not read it, or cannot
/// represent it); ``code`` is a stable identifier such as
/// ``"missing-token"``. ``line`` and ``column`` count from 1 (the column in
/// characters); ``text[start:end]`` is the span.
#[pyclass(name = "Diagnostic", module = "lytk", frozen, get_all, eq, hash)]
#[derive(Clone, PartialEq, Eq, Hash)]
struct PyDiagnostic {
    severity: String,
    code: String,
    message: String,
    line: usize,
    column: usize,
    start: usize,
    end: usize,
}

type DiagnosticFields = (String, String, String, usize, usize, usize, usize);

#[pymethods]
impl PyDiagnostic {
    #[new]
    fn new(
        severity: String,
        code: String,
        message: String,
        line: usize,
        column: usize,
        start: usize,
        end: usize,
    ) -> Self {
        Self {
            severity,
            code,
            message,
            line,
            column,
            start,
            end,
        }
    }

    fn __reduce__<'py>(slf: &Bound<'py, Self>) -> (Bound<'py, PyType>, DiagnosticFields) {
        let d = slf.get();
        (
            slf.get_type(),
            (
                d.severity.clone(),
                d.code.clone(),
                d.message.clone(),
                d.line,
                d.column,
                d.start,
                d.end,
            ),
        )
    }

    fn __str__(&self) -> String {
        format!(
            "{}:{}: {}: {} [{}]",
            self.line, self.column, self.severity, self.message, self.code
        )
    }

    fn __repr__(&self) -> String {
        format!("<Diagnostic {}>", self.__str__())
    }
}

fn char_offsets<'t>(
    text: &'t str,
    offsets: impl IntoIterator<Item = usize>,
) -> impl Fn(usize) -> usize + 't {
    let boundary = move |b: usize| {
        let mut b = b.min(text.len());
        while !text.is_char_boundary(b) {
            b -= 1;
        }
        b
    };
    let mut bytes: Vec<usize> = offsets.into_iter().map(boundary).collect();
    bytes.sort_unstable();
    bytes.dedup();
    let (mut chars, mut count, mut at) = (Vec::with_capacity(bytes.len()), 0, 0);
    for &b in &bytes {
        count += text[at..b].chars().count();
        at = b;
        chars.push(count);
    }
    move |b| chars[bytes.binary_search(&boundary(b)).unwrap_or(0)]
}

fn py_diagnostics(text: &str, diagnostics: &[Diagnostic]) -> Vec<PyDiagnostic> {
    let char_at = char_offsets(text, diagnostics.iter().flat_map(|d| [d.start, d.end]));
    diagnostics
        .iter()
        .map(|d| PyDiagnostic {
            severity: d.severity.as_str().to_string(),
            code: d.code.to_string(),
            message: d.message.clone(),
            line: d.line,
            column: d.column,
            start: char_at(d.start),
            end: char_at(d.end),
        })
        .collect()
}

fn check_strict(strict: bool, diagnostics: &[PyDiagnostic]) -> PyResult<()> {
    let mut errors = diagnostics.iter().filter(|d| d.severity == "error");
    let (Some(first), true) = (errors.next(), strict) else {
        return Ok(());
    };
    let more = match errors.count() {
        0 => String::new(),
        1 => " (and 1 more error)".to_string(),
        n => format!(" (and {n} more errors)"),
    };
    Python::with_gil(|py| {
        let class = syntax_error_type(py)?.clone();
        let err = PyErr::from_type_bound(class, format!("{}{more}", first.__str__()));
        err.value_bound(py)
            .setattr("diagnostics", diagnostics.to_vec().into_py(py))?;
        Err(err)
    })
}

/// A field of a LilyPond ``\header`` block, from :func:`header_fields`:
/// ``text[start:end]`` is the whole ``key = value``, and ``score`` the index
/// of the ``\score`` block it is in (in file order), or *None*.
#[pyclass(name = "HeaderField", module = "lytk", frozen, get_all, eq, hash)]
#[derive(Clone, PartialEq, Eq, Hash)]
struct PyHeaderField {
    key: String,
    value: String,
    start: usize,
    end: usize,
    score: Option<usize>,
}

#[pymethods]
impl PyHeaderField {
    fn __repr__(&self) -> String {
        format!(
            "HeaderField({:?}, {:?}, start={}, end={}, score={:?})",
            self.key, self.value, self.start, self.end, self.score
        )
    }
}

/// Every ``\header`` field of LilyPond text, in source order, from the parse
/// tree alone (nothing is read).
#[pyfunction]
fn header_fields(py: Python<'_>, text: &str) -> PyResult<Vec<PyHeaderField>> {
    guard(|| {
        let fields = py.allow_threads(|| adapters::ly_to_ir::header_fields(text));
        let char_at = char_offsets(text, fields.iter().flat_map(|f| [f.start, f.end]));
        Ok(fields
            .into_iter()
            .map(|f| PyHeaderField {
                start: char_at(f.start),
                end: char_at(f.end),
                key: f.key,
                value: f.value,
                score: f.score,
            })
            .collect())
    })
}

fn header_dict<'py>(
    py: Python<'py>,
    meta: &ir::score::ScoreMetadata,
) -> PyResult<Bound<'py, PyDict>> {
    let dict = PyDict::new_bound(py);
    for (key, value) in [
        ("title", &meta.title),
        ("subtitle", &meta.subtitle),
        ("composer", &meta.composer),
        ("arranger", &meta.arranger),
        ("lyricist", &meta.lyricist),
    ] {
        if let Some(value) = value {
            dict.set_item(key, value)?;
        }
    }
    let mut extra: Vec<(&String, &String)> = meta.extra.iter().collect();
    extra.sort();
    for (key, value) in extra {
        dict.set_item(key, value)?;
    }
    Ok(dict)
}

fn read_lilypond(
    py: Python<'_>,
    source: Result<&Path, &str>,
    language: Option<&str>,
    include_paths: Option<Vec<PathBuf>>,
) -> PyResult<(String, adapters::ly_to_ir::LyReading)> {
    let mut adapter = adapters::ly_to_ir::LyToIrAdapter::new();
    if let Some(lang_str) = language {
        adapter = adapter.with_language(parse_language(lang_str)?);
    }
    if let Some(paths) = include_paths {
        adapter = adapter.with_include_paths(paths);
    }
    py.allow_threads(|| {
        let (text, base_dir) = match source {
            Ok(path) => (
                Cow::Owned(adapters::ly_to_ir::read_source(path)?),
                path.parent(),
            ),
            Err(text) => (Cow::Borrowed(text), None),
        };
        let reading = adapter.read_text(&text, base_dir)?;
        Ok((text.into_owned(), reading))
    })
    .map_err(read_err)
}

fn read_ly_first(
    py: Python<'_>,
    source: Result<&Path, &str>,
    language: Option<&str>,
    strict: bool,
    include_paths: Option<Vec<PathBuf>>,
) -> PyResult<PyScore> {
    let (text, reading) = read_lilypond(py, source, language, include_paths)?;
    let (score, diagnostics) = reading.into_first();
    let diagnostics = py_diagnostics(&text, &diagnostics);
    check_strict(strict, &diagnostics)?;
    Ok(PyScore {
        inner: score,
        diagnostics,
    })
}

fn read_ly_all(
    py: Python<'_>,
    source: Result<&Path, &str>,
    language: Option<&str>,
    strict: bool,
    include_paths: Option<Vec<PathBuf>>,
) -> PyResult<Vec<PyScore>> {
    let (text, reading) = read_lilypond(py, source, language, include_paths)?;
    let diagnostics = py_diagnostics(&text, &reading.diagnostics);
    check_strict(strict, &diagnostics)?;
    Ok(reading
        .scores
        .into_iter()
        .map(|inner| PyScore {
            inner,
            diagnostics: diagnostics.clone(),
        })
        .collect())
}

/// Check LilyPond text and return its :class:`Diagnostic` list, errors and
/// warnings in source order.
#[pyfunction]
#[pyo3(signature = (text, *, semantic=false, base_dir=None, include_paths=None))]
fn check_lilypond(
    py: Python<'_>,
    text: &str,
    semantic: bool,
    base_dir: Option<PathBuf>,
    include_paths: Option<Vec<PathBuf>>,
) -> PyResult<Vec<PyDiagnostic>> {
    guard(|| {
        let mut adapter = adapters::ly_to_ir::LyToIrAdapter::new();
        if let Some(paths) = include_paths {
            adapter = adapter.with_include_paths(paths);
        }
        let diagnostics = py
            .allow_threads(|| adapter.check_text(text, base_dir.as_deref(), semantic))
            .map_err(read_err)?;
        Ok(py_diagnostics(text, &diagnostics))
    })
}

// ---------------------------------------------------------------------------
// LilyPond versions
// ---------------------------------------------------------------------------

/// A LilyPond version, as ``\\version`` states it, compared numerically:
/// ``LilyPondVersion("2.24") == LilyPondVersion("2.24.0")``.
#[pyclass(name = "LilyPondVersion", module = "lytk", frozen)]
#[derive(Clone)]
struct PyLilyPondVersion(adapters::ly_to_ir::LilyPondVersion);

#[pymethods]
impl PyLilyPondVersion {
    #[new]
    fn new(text: &str) -> PyResult<Self> {
        text.parse().map(Self).map_err(parse_error)
    }

    #[getter]
    fn major(&self) -> u32 {
        self.0.major
    }

    #[getter]
    fn minor(&self) -> u32 {
        self.0.minor
    }

    #[getter]
    fn patch(&self) -> u32 {
        self.0.patch
    }

    /// The fourth part (``"foo"`` in ``2.25.3.foo``), if any.
    #[getter]
    fn extra(&self) -> Option<String> {
        self.0.extra.clone()
    }

    fn __str__(&self) -> String {
        self.0.to_string()
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        let text = pyo3::types::PyString::new_bound(py, &self.0.to_string());
        Ok(format!("LilyPondVersion({})", text.repr()?))
    }

    fn __richcmp__(&self, other: PyRef<'_, Self>, op: pyo3::basic::CompareOp) -> bool {
        op.matches(self.0.cmp(&other.0))
    }

    fn __hash__(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.0.hash(&mut hasher);
        hasher.finish()
    }

    fn __reduce__<'py>(slf: &Bound<'py, Self>) -> (Bound<'py, PyType>, (String,)) {
        (slf.get_type(), (slf.get().0.to_string(),))
    }
}

fn version_arg(version: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(v) = version.downcast::<PyLilyPondVersion>() {
        return Ok(v.get().0.to_string());
    }
    let text = version.extract::<String>()?;
    text.parse::<adapters::ly_to_ir::LilyPondVersion>()
        .map_err(parse_error)?;
    Ok(text)
}

fn meta_version(meta: &ir::score::ScoreMetadata) -> Option<PyLilyPondVersion> {
    let version = meta.lilypond_version.as_deref()?.parse().ok()?;
    Some(PyLilyPondVersion(version))
}

#[pyfunction]
fn lilypond_version(py: Python<'_>, text: &str) -> PyResult<Option<PyLilyPondVersion>> {
    guard(|| {
        let version = py.allow_threads(|| adapters::ly_to_ir::lilypond_version(text));
        Ok(version.map(PyLilyPondVersion))
    })
}

#[pyfunction]
fn set_lilypond_version(
    py: Python<'_>,
    text: &str,
    version: &Bound<'_, PyAny>,
) -> PyResult<String> {
    let version = version_arg(version)?;
    guard(|| {
        py.allow_threads(|| adapters::ly_to_ir::set_lilypond_version(text, &version))
            .map_err(read_err)
    })
}

#[pyfunction]
fn strip_lilypond_version(py: Python<'_>, text: &str) -> PyResult<String> {
    guard(|| {
        py.allow_threads(|| adapters::ly_to_ir::strip_lilypond_version(text))
            .map_err(read_err)
    })
}

// ---------------------------------------------------------------------------
// Tokens
// ---------------------------------------------------------------------------

/// A token of LilyPond text, from :func:`tokenize`.
#[pyclass(name = "Token", module = "lytk", frozen, get_all, eq, hash)]
#[derive(Clone, PartialEq, Eq, Hash)]
struct PyToken {
    kind: &'static str,
    text: String,
    start: usize,
    end: usize,
    line: usize,
    column: usize,
    scheme: bool,
}

#[pymethods]
impl PyToken {
    fn __repr__(&self) -> String {
        format!(
            "Token({:?}, {:?}, start={}, end={}, line={}, column={}, scheme={})",
            self.kind,
            self.text,
            self.start,
            self.end,
            self.line,
            self.column,
            if self.scheme { "True" } else { "False" }
        )
    }
}

#[pyfunction]
fn tokenize(py: Python<'_>, text: &str) -> PyResult<Vec<PyToken>> {
    guard(|| {
        let tokens = py
            .allow_threads(|| adapters::ly_to_ir::tokenize(text))
            .map_err(read_err)?;
        let char_at = char_offsets(text, tokens.iter().flat_map(|t| [t.start, t.end]));
        Ok(tokens
            .into_iter()
            .map(|t| PyToken {
                kind: t.kind.as_str(),
                text: text[t.start..t.end].to_string(),
                start: char_at(t.start),
                end: char_at(t.end),
                line: t.line,
                column: t.column,
                scheme: t.scheme,
            })
            .collect())
    })
}

#[pyfunction]
fn strip_comments(py: Python<'_>, text: &str) -> PyResult<String> {
    guard(|| {
        py.allow_threads(|| adapters::ly_to_ir::strip_comments(text))
            .map_err(read_err)
    })
}

#[pyfunction]
fn source_stats<'py>(py: Python<'py>, text: &str) -> PyResult<Bound<'py, PyDict>> {
    guard(|| {
        let s = py
            .allow_threads(|| adapters::ly_to_ir::source_stats(text))
            .map_err(read_err)?;
        let dict = PyDict::new_bound(py);
        for (key, value) in [
            ("bytes", s.bytes),
            ("lines", s.lines),
            ("tokens", s.tokens),
            ("comments", s.comments),
            ("scheme", s.scheme),
            ("error_tokens", s.error_tokens),
        ] {
            dict.set_item(key, value)?;
        }
        Ok(dict)
    })
}

// ---------------------------------------------------------------------------
// Statistics
// ---------------------------------------------------------------------------

/// A score's metadata and counts, as ``lytk info --json`` prints them.
#[pyfunction]
fn info<'py>(py: Python<'py>, score: &PyScore) -> PyResult<Bound<'py, PyDict>> {
    guard(|| {
        let s = &score.inner;
        let counts = ir::stats::score_info(s);
        let meta = &s.metadata;
        let dict = PyDict::new_bound(py);
        let language = meta.pitch_language.map(|l| l.as_str().to_string());
        for (key, value) in [
            ("title", &meta.title),
            ("subtitle", &meta.subtitle),
            ("composer", &meta.composer),
            ("arranger", &meta.arranger),
            ("lyricist", &meta.lyricist),
            ("language", &language),
            ("lilypond_version", &meta.lilypond_version),
        ] {
            dict.set_item(key, value)?;
        }
        let quarters = counts.duration_quarters;
        dict.set_item("part_count", counts.parts.len())?;
        dict.set_item("note_count", counts.note_count)?;
        dict.set_item("voice_count", counts.voice_count)?;
        dict.set_item("bar_count", counts.bar_count)?;
        dict.set_item(
            "duration_quarters",
            *quarters.numer() as f64 / *quarters.denom() as f64,
        )?;
        dict.set_item("lyric_count", counts.lyric_count)?;
        dict.set_item("chord_symbol_count", counts.chord_symbol_count)?;
        dict.set_item("grace_note_count", counts.grace_note_count)?;
        let parts = s
            .parts()
            .into_iter()
            .zip(&counts.parts)
            .map(|(part, c)| {
                let d = PyDict::new_bound(py);
                d.set_item("id", &part.part_id)?;
                d.set_item("name", &part.name)?;
                d.set_item("abbreviation", &part.abbreviation)?;
                d.set_item("measures", c.measures)?;
                d.set_item("staves", part.staves)?;
                d.set_item("midi_program", part.midi_program)?;
                d.set_item("midi_instrument", &part.midi_instrument)?;
                d.set_item("voices", c.voices)?;
                d.set_item("notes", c.notes)?;
                Ok(d)
            })
            .collect::<PyResult<Vec<_>>>()?;
        dict.set_item("parts", parts)?;
        Ok(dict)
    })
}

// ---------------------------------------------------------------------------
// PyScore — the one IR handle
// ---------------------------------------------------------------------------

/// Reconstruct a :class:`Score` from JSON + diagnostics (used by ``pickle``).
#[pyfunction]
fn _unpickle_score(json: &str, diagnostics: Vec<PyDiagnostic>) -> PyResult<PyScore> {
    guard(|| {
        let inner = ir_from_json::<Score>(json)?;
        Ok(PyScore { inner, diagnostics })
    })
}

/// An opaque handle to a parsed music score.
///
/// Provides read-only access to metadata, structured navigation, and JSON/dict
/// serialisation. All parsing, transforms, exports and ML encoders work
/// directly on :class:`Score`.
#[pyclass(name = "Score", module = "lytk")]
#[derive(Clone)]
struct PyScore {
    inner: Score,
    diagnostics: Vec<PyDiagnostic>,
}

impl From<Score> for PyScore {
    fn from(inner: Score) -> Self {
        Self {
            inner,
            diagnostics: Vec::new(),
        }
    }
}

#[pymethods]
impl PyScore {
    /// What reading LilyPond reported, as :class:`Diagnostic` objects (empty
    /// for other sources). Not part of :meth:`to_dict` or :meth:`to_json`.
    #[getter]
    fn diagnostics(&self) -> Vec<PyDiagnostic> {
        self.diagnostics.clone()
    }

    #[getter]
    fn title(&self) -> Option<String> {
        self.inner.metadata.title.clone()
    }

    #[getter]
    fn composer(&self) -> Option<String> {
        self.inner.metadata.composer.clone()
    }

    #[getter]
    fn subtitle(&self) -> Option<String> {
        self.inner.metadata.subtitle.clone()
    }

    #[getter]
    fn arranger(&self) -> Option<String> {
        self.inner.metadata.arranger.clone()
    }

    #[getter]
    fn lyricist(&self) -> Option<String> {
        self.inner.metadata.lyricist.clone()
    }

    #[getter]
    fn lilypond_version(&self) -> Option<PyLilyPondVersion> {
        meta_version(&self.inner.metadata)
    }

    #[getter]
    fn header<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        header_dict(py, &self.inner.metadata)
    }

    #[getter]
    fn language(&self) -> Option<String> {
        self.inner
            .metadata
            .pitch_language
            .map(|l| l.as_str().to_string())
    }

    #[getter]
    fn num_parts(&self) -> usize {
        self.inner.parts().len()
    }

    #[getter]
    fn parts(&self) -> Vec<String> {
        self.inner
            .parts()
            .iter()
            .map(|p| {
                if p.name.is_empty() {
                    p.part_id.clone()
                } else {
                    p.name.clone()
                }
            })
            .collect()
    }

    /// Structured note navigation: the score's parts as typed :class:`Part`
    /// objects, walkable as ``part.measures → measure.voices → voice.elements``.
    fn iter_parts(&self) -> PyResult<Vec<navigation::PyPart>> {
        guard(|| {
            Ok(self
                .inner
                .parts()
                .iter()
                .map(|p| navigation::PyPart::from_ir(p))
                .collect())
        })
    }

    fn to_json(&self) -> PyResult<String> {
        guard(|| ir_to_json(&self.inner, true))
    }

    #[staticmethod]
    fn from_json(json: &str) -> PyResult<Self> {
        guard(|| Ok(PyScore::from(ir_from_json::<Score>(json)?)))
    }

    fn to_dict<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        guard(|| {
            let json_str = ir_to_json(&self.inner, false)?;
            let json_mod = PyModule::import_bound(py, "json")?;
            json_mod.call_method1("loads", (json_str,))
        })
    }

    #[staticmethod]
    fn from_dict(dict: &Bound<'_, PyAny>) -> PyResult<Self> {
        guard(|| {
            let py = dict.py();
            let json_mod = PyModule::import_bound(py, "json")?;
            let json_str: String = json_mod.call_method1("dumps", (dict,))?.extract()?;
            Ok(PyScore::from(ir_from_json::<Score>(&json_str)?))
        })
    }

    /// The score's notes as ``(onset, duration, pitch, velocity)`` tuples in
    /// time steps (``resolution`` = steps per quarter note). Pitches are
    /// sounding unless ``pitch="written"``.
    #[pyo3(signature = (resolution = representations::note_array::DEFAULT_RESOLUTION, *, pitch = "sounding"))]
    fn notes(
        &self,
        py: Python<'_>,
        resolution: u16,
        pitch: &str,
    ) -> PyResult<Vec<(u32, u32, u8, u8)>> {
        let resolution = require_resolution(resolution)?;
        let sounding = parse_pitch_mode(pitch)?;
        guard(|| {
            let arr = py.allow_threads(|| {
                representations::note_array::to_note_array_pitched(
                    &self.inner,
                    resolution,
                    sounding,
                )
            });
            Ok(arr
                .notes
                .iter()
                .map(|n| (n.onset, n.duration, n.pitch, n.velocity))
                .collect())
        })
    }

    fn __reduce__<'py>(
        &self,
        py: Python<'py>,
    ) -> PyResult<(PyObject, (String, Vec<PyDiagnostic>))> {
        let json = ir_to_json(&self.inner, false)?;
        let core = PyModule::import_bound(py, "lytk._core")?;
        let ctor = core.getattr("_unpickle_score")?.unbind();
        Ok((ctor, (json, self.diagnostics.clone())))
    }

    fn __repr__(&self) -> String {
        format!("{}", self.inner)
    }

    fn __str__(&self) -> String {
        format!("{}", self.inner)
    }

    fn __eq__(&self, other: &PyScore) -> bool {
        self.inner == other.inner
    }
}

// ---------------------------------------------------------------------------
// Adapter functions
// ---------------------------------------------------------------------------

fn parse_language(name: &str) -> PyResult<PitchLanguage> {
    PitchLanguage::from_str_loose(name)
        .ok_or_else(|| PyValueError::new_err(format!("unknown language: {name}")))
}

#[pyfunction]
fn from_musicxml(py: Python<'_>, path: PathBuf) -> PyResult<PyScore> {
    guard(|| {
        let score = py
            .allow_threads(|| adapters::mxml_to_ir::MxmlToIrAdapter::new().convert_file(&path))
            .map_err(read_err)?;
        Ok(PyScore::from(score))
    })
}

#[pyfunction]
fn from_musicxml_string(py: Python<'_>, xml: &str) -> PyResult<PyScore> {
    guard(|| {
        let score = py
            .allow_threads(|| adapters::mxml_to_ir::MxmlToIrAdapter::new().convert_str(xml))
            .map_err(read_err)?;
        Ok(PyScore::from(score))
    })
}

#[pyfunction]
fn from_musicxml_bytes(py: Python<'_>, data: &[u8]) -> PyResult<PyScore> {
    guard(|| {
        let score = py
            .allow_threads(|| adapters::mxml_to_ir::MxmlToIrAdapter::new().convert_bytes(data))
            .map_err(read_err)?;
        Ok(PyScore::from(score))
    })
}

#[pyfunction]
#[pyo3(signature = (path, *, language=None, strict=false, include_paths=None))]
fn from_lilypond(
    py: Python<'_>,
    path: PathBuf,
    language: Option<&str>,
    strict: bool,
    include_paths: Option<Vec<PathBuf>>,
) -> PyResult<PyScore> {
    guard(|| read_ly_first(py, Ok(&path), language, strict, include_paths))
}

#[pyfunction]
#[pyo3(signature = (text, *, language=None, strict=false, include_paths=None))]
fn from_lilypond_string(
    py: Python<'_>,
    text: &str,
    language: Option<&str>,
    strict: bool,
    include_paths: Option<Vec<PathBuf>>,
) -> PyResult<PyScore> {
    guard(|| read_ly_first(py, Err(text), language, strict, include_paths))
}

#[pyfunction]
#[pyo3(signature = (path, *, language=None, strict=false, include_paths=None))]
fn from_lilypond_movements(
    py: Python<'_>,
    path: PathBuf,
    language: Option<&str>,
    strict: bool,
    include_paths: Option<Vec<PathBuf>>,
) -> PyResult<Vec<PyScore>> {
    guard(|| read_ly_all(py, Ok(&path), language, strict, include_paths))
}

#[pyfunction]
#[pyo3(signature = (text, *, language=None, strict=false, include_paths=None))]
fn from_lilypond_movements_string(
    py: Python<'_>,
    text: &str,
    language: Option<&str>,
    strict: bool,
    include_paths: Option<Vec<PathBuf>>,
) -> PyResult<Vec<PyScore>> {
    guard(|| read_ly_all(py, Err(text), language, strict, include_paths))
}

#[pyfunction]
#[pyo3(signature = (score, path=None, *, language=None, relative=None, version=None))]
fn to_lilypond(
    py: Python<'_>,
    score: &PyScore,
    path: Option<PathBuf>,
    language: Option<&str>,
    relative: Option<bool>,
    version: Option<&Bound<'_, PyAny>>,
) -> PyResult<String> {
    let version = version.map(version_arg).transpose()?;
    let lang = match language {
        Some(lang_str) => Some(parse_language(lang_str)?),
        None => score.inner.metadata.pitch_language,
    };
    guard(|| {
        let mut adapter = adapters::ir_to_ly::IrToLyAdapter::new();
        if let Some(v) = &version {
            adapter = adapter.with_version(v);
        }
        if let Some(lang) = lang {
            adapter = adapter.with_language(lang);
        }
        let output = py
            .allow_threads(|| match relative {
                None => adapter.convert(&score.inner),
                Some(relative) => {
                    let mut s = score.inner.clone();
                    s.metadata.pitch_mode = if relative {
                        PitchMode::Relative
                    } else {
                        PitchMode::Absolute
                    };
                    adapter.convert(&s)
                }
            })
            .map_err(|e| PyValueError::new_err(e.to_string()))?;
        write_opt(path, &output)?;
        Ok(output)
    })
}

#[pyfunction]
#[pyo3(signature = (score, path=None))]
fn to_musicxml(py: Python<'_>, score: &PyScore, path: Option<PathBuf>) -> PyResult<String> {
    guard(|| {
        let adapter = adapters::ir_to_mxml::IrToMxmlAdapter::new();
        let output = py
            .allow_threads(|| adapter.convert(&score.inner))
            .map_err(|e| PyValueError::new_err(e.to_string()))?;
        if let Some(p) = path {
            let is_mxl = p
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("mxl"));
            if is_mxl {
                py.allow_threads(|| adapter.write(&score.inner, &p))
                    .map_err(|e| PyIOError::new_err(e.to_string()))?;
            } else {
                std::fs::write(&p, &output).map_err(|e| PyIOError::new_err(e.to_string()))?;
            }
        }
        Ok(output)
    })
}

#[pyfunction]
#[pyo3(signature = (input, output=None, *, include_paths=None, add_markers=true))]
fn flatten(
    py: Python<'_>,
    input: PathBuf,
    output: Option<PathBuf>,
    include_paths: Option<Vec<PathBuf>>,
    add_markers: bool,
) -> PyResult<String> {
    guard(|| {
        let opts = adapters::ly_flatten::FlattenOpts {
            include_paths: include_paths.unwrap_or_default(),
            add_markers,
            ..Default::default()
        };
        let text = py
            .allow_threads(|| adapters::ly_flatten::flatten(&input, opts))
            .map_err(flatten_error)?;
        write_opt(output, &text)?;
        Ok(text)
    })
}

#[pyfunction]
#[pyo3(signature = (text, *, base_dir=None, include_paths=None, add_markers=true))]
fn flatten_string(
    py: Python<'_>,
    text: &str,
    base_dir: Option<PathBuf>,
    include_paths: Option<Vec<PathBuf>>,
    add_markers: bool,
) -> PyResult<String> {
    guard(|| {
        let opts = adapters::ly_flatten::FlattenOpts {
            include_paths: include_paths.unwrap_or_default(),
            add_markers,
            ..Default::default()
        };
        py.allow_threads(|| adapters::ly_flatten::flatten_str(text, base_dir.as_deref(), opts))
            .map_err(flatten_error)
    })
}

fn flatten_error(e: adapters::ly_flatten::FlattenError) -> PyErr {
    match e {
        adapters::ly_flatten::FlattenError::Io { .. } => PyIOError::new_err(e.to_string()),
        e => parse_error(e.to_string()),
    }
}

#[pyfunction]
fn from_abc(py: Python<'_>, path: PathBuf) -> PyResult<PyScore> {
    guard(|| {
        let score = py
            .allow_threads(|| adapters::abc_to_ir::AbcToIrAdapter::new().convert_file(&path))
            .map_err(read_err)?;
        Ok(PyScore::from(score))
    })
}

#[pyfunction]
fn from_abc_string(py: Python<'_>, text: &str) -> PyResult<PyScore> {
    guard(|| {
        let score = py
            .allow_threads(|| adapters::abc_to_ir::AbcToIrAdapter::new().convert_str(text))
            .map_err(read_err)?;
        Ok(PyScore::from(score))
    })
}

#[pyfunction]
fn from_abc_tunes(py: Python<'_>, path: PathBuf) -> PyResult<Vec<PyScore>> {
    guard(|| {
        let scores = py
            .allow_threads(|| adapters::abc_to_ir::AbcToIrAdapter::new().convert_file_tunes(&path))
            .map_err(read_err)?;
        Ok(scores.into_iter().map(PyScore::from).collect())
    })
}

#[pyfunction]
fn from_abc_tunes_string(py: Python<'_>, text: &str) -> PyResult<Vec<PyScore>> {
    guard(|| {
        let scores = py
            .allow_threads(|| adapters::abc_to_ir::AbcToIrAdapter::new().convert_str_tunes(text))
            .map_err(read_err)?;
        Ok(scores.into_iter().map(PyScore::from).collect())
    })
}

#[pyfunction]
#[pyo3(signature = (score, path=None))]
fn to_abc(py: Python<'_>, score: &PyScore, path: Option<PathBuf>) -> PyResult<String> {
    guard(|| {
        let output = py
            .allow_threads(|| adapters::ir_to_abc::IrToAbcAdapter::new().convert(&score.inner))
            .map_err(|e| PyValueError::new_err(e.to_string()))?;
        write_opt(path, &output)?;
        Ok(output)
    })
}

#[pyfunction]
fn from_humdrum(py: Python<'_>, path: PathBuf) -> PyResult<PyScore> {
    guard(|| {
        let score = py
            .allow_threads(|| {
                adapters::humdrum_to_ir::HumdrumToIrAdapter::new().convert_file(&path)
            })
            .map_err(read_err)?;
        Ok(PyScore::from(score))
    })
}

#[pyfunction]
fn from_humdrum_string(py: Python<'_>, text: &str) -> PyResult<PyScore> {
    guard(|| {
        let score = py
            .allow_threads(|| adapters::humdrum_to_ir::HumdrumToIrAdapter::new().convert_str(text))
            .map_err(read_err)?;
        Ok(PyScore::from(score))
    })
}

#[pyfunction]
#[pyo3(signature = (score, path=None))]
fn to_humdrum(py: Python<'_>, score: &PyScore, path: Option<PathBuf>) -> PyResult<String> {
    guard(|| {
        let output = py
            .allow_threads(|| {
                adapters::ir_to_humdrum::IrToHumdrumAdapter::new().convert(&score.inner)
            })
            .map_err(|e| PyValueError::new_err(e.to_string()))?;
        write_opt(path, &output)?;
        Ok(output)
    })
}

#[pyfunction]
#[pyo3(signature = (path, *, quantize=None, swing=None))]
fn from_midi(
    py: Python<'_>,
    path: PathBuf,
    quantize: Option<u32>,
    swing: Option<bool>,
) -> PyResult<PyScore> {
    guard(|| {
        let bytes = std::fs::read(&path).map_err(|e| PyIOError::new_err(e.to_string()))?;
        from_midi_bytes(py, &bytes, quantize, swing)
    })
}

#[pyfunction]
#[pyo3(signature = (data, *, quantize=None, swing=None))]
fn from_midi_bytes(
    py: Python<'_>,
    data: &[u8],
    quantize: Option<u32>,
    swing: Option<bool>,
) -> PyResult<PyScore> {
    guard(|| {
        let adapter = adapters::midi_to_ir::MidiToIrAdapter::new()
            .with_quantize(quantize)
            .with_swing(swing);
        let score = py
            .allow_threads(|| adapter.convert_bytes(data))
            .map_err(read_err)?;
        Ok(PyScore::from(score))
    })
}

#[pyfunction]
#[pyo3(signature = (score, path, *, unfold_repeats=true))]
fn to_midi(py: Python<'_>, score: &PyScore, path: PathBuf, unfold_repeats: bool) -> PyResult<()> {
    guard(|| {
        let adapter =
            adapters::ir_to_midi::IrToMidiAdapter::new().with_unfold_repeats(unfold_repeats);
        py.allow_threads(|| adapter.write(&score.inner, &path))
            .map_err(adapter_err)?;
        Ok(())
    })
}

#[pyfunction]
fn to_mxl_bytes<'py>(py: Python<'py>, score: &PyScore) -> PyResult<Bound<'py, PyBytes>> {
    guard(|| {
        let adapter = adapters::ir_to_mxml::IrToMxmlAdapter::new();
        let bytes = py
            .allow_threads(|| adapter.convert_mxl_bytes(&score.inner))
            .map_err(adapter_err)?;
        Ok(PyBytes::new_bound(py, &bytes))
    })
}

#[pyfunction]
#[pyo3(signature = (score, *, unfold_repeats=true))]
fn to_midi_bytes<'py>(
    py: Python<'py>,
    score: &PyScore,
    unfold_repeats: bool,
) -> PyResult<Bound<'py, PyBytes>> {
    guard(|| {
        let adapter =
            adapters::ir_to_midi::IrToMidiAdapter::new().with_unfold_repeats(unfold_repeats);
        let bytes = py
            .allow_threads(|| adapter.convert_bytes(&score.inner))
            .map_err(adapter_err)?;
        Ok(PyBytes::new_bound(py, &bytes))
    })
}

// ---------------------------------------------------------------------------
// Transform functions
// ---------------------------------------------------------------------------

#[pyfunction]
fn transpose(py: Python<'_>, score: &PyScore, semitones: i32) -> PyResult<PyScore> {
    guard(|| {
        if !(-127..=127).contains(&semitones) {
            return Err(PyValueError::new_err(format!(
                "transpose by {semitones} semitones: at most 127 either way"
            )));
        }
        let inner = py.allow_threads(|| transforms::transpose::transpose(&score.inner, semitones));
        Ok(PyScore::from(inner))
    })
}

#[pyfunction]
fn transpose_interval(py: Python<'_>, score: &PyScore, interval: &str) -> PyResult<PyScore> {
    guard(|| {
        let iv = Interval::from_name(interval).map_err(PyValueError::new_err)?;
        let inner =
            py.allow_threads(|| transforms::transpose::transpose_interval(&score.inner, iv));
        Ok(PyScore::from(inner))
    })
}

#[pyfunction]
fn transpose_to_key(py: Python<'_>, score: &PyScore, key: &str) -> PyResult<PyScore> {
    guard(|| {
        let tonic = _core_parse_tonic(key).map_err(PyValueError::new_err)?;
        let inner =
            py.allow_threads(|| transforms::transpose::transpose_to_key(&score.inner, tonic));
        Ok(PyScore::from(inner))
    })
}

#[pyfunction]
fn change_language(py: Python<'_>, score: &PyScore, language: &str) -> PyResult<PyScore> {
    guard(|| {
        let lang = parse_language(language)?;
        let inner = py.allow_threads(|| transforms::language::change_language(&score.inner, lang));
        Ok(PyScore::from(inner))
    })
}

#[pyfunction]
#[pyo3(signature = (score, *, step="C", alter=0, octave=4))]
fn invert(
    py: Python<'_>,
    score: &PyScore,
    step: &str,
    alter: i32,
    octave: i32,
) -> PyResult<PyScore> {
    guard(|| {
        let s = PitchStep::from_name(step)
            .ok_or_else(|| PyValueError::new_err(format!("invalid step: {step}")))?;
        if !(-128..=127).contains(&octave) || !(-4..=4).contains(&alter) {
            return Err(PyValueError::new_err(format!(
                "invert axis out of range: octave {octave} (-128..=127), alter {alter} (-4..=4)"
            )));
        }
        let axis = Pitch::with_alter(s, Alter::from_integer(alter), octave);
        let inner = py.allow_threads(|| transforms::invert::invert(&score.inner, axis));
        Ok(PyScore::from(inner))
    })
}

#[pyfunction]
fn retrograde(py: Python<'_>, score: &PyScore) -> PyResult<PyScore> {
    guard(|| {
        let inner = py.allow_threads(|| transforms::retrograde::retrograde(&score.inner));
        Ok(PyScore::from(inner))
    })
}

// ---------------------------------------------------------------------------
// ML representations — numpy interop
// ---------------------------------------------------------------------------

#[pyfunction]
#[pyo3(signature = (score, resolution=representations::note_array::DEFAULT_RESOLUTION, *, pitch="sounding"))]
fn to_note_array<'py>(
    py: Python<'py>,
    score: &PyScore,
    resolution: u16,
    pitch: &str,
) -> PyResult<Bound<'py, PyArray2<i32>>> {
    let resolution = require_resolution(resolution)?;
    let sounding = parse_pitch_mode(pitch)?;
    guard(|| {
        let arr = py.allow_threads(|| {
            representations::note_array::to_note_array_pitched(&score.inner, resolution, sounding)
        });
        let n = arr.notes.len();
        let mut data = Array2::<i32>::zeros((n, 4));
        for (i, row) in arr.notes.iter().enumerate() {
            data[[i, 0]] = row.onset.min(i32::MAX as u32) as i32;
            data[[i, 1]] = row.duration.min(i32::MAX as u32) as i32;
            data[[i, 2]] = row.pitch as i32;
            data[[i, 3]] = row.velocity as i32;
        }
        Ok(data.into_pyarray_bound(py))
    })
}

#[pyfunction]
#[pyo3(signature = (array, resolution=representations::note_array::DEFAULT_RESOLUTION))]
fn from_note_array(
    py: Python<'_>,
    array: PyReadonlyArray2<i32>,
    resolution: u16,
) -> PyResult<PyScore> {
    let resolution = require_resolution(resolution)?;
    guard(|| {
        let view = array.as_array();
        if view.ncols() != 4 {
            return Err(PyValueError::new_err(
                "note array must have shape (N, 4): (onset, duration, pitch, velocity)",
            ));
        }
        let notes: Vec<NoteRow> = view
            .rows()
            .into_iter()
            .map(|r| NoteRow {
                onset: r[0].max(0) as u32,
                duration: r[1].max(0) as u32,
                pitch: r[2].clamp(0, 127) as u8,
                velocity: r[3].clamp(0, 127) as u8,
            })
            .collect();
        let na = NoteArray { resolution, notes };
        let score = py.allow_threads(|| representations::from_note_array(&na));
        Ok(PyScore::from(score))
    })
}

#[pyfunction]
#[pyo3(signature = (
    score,
    resolution=representations::note_array::DEFAULT_RESOLUTION,
    max_time_shift=representations::DEFAULT_MAX_TIME_SHIFT,
    velocity_bins=representations::DEFAULT_VELOCITY_BINS,
    encode_velocity=true,
    *,
    pitch="sounding",
))]
fn to_event_sequence<'py>(
    py: Python<'py>,
    score: &PyScore,
    resolution: u16,
    max_time_shift: u32,
    velocity_bins: u8,
    encode_velocity: bool,
    pitch: &str,
) -> PyResult<Bound<'py, PyArray1<i64>>> {
    let resolution = require_resolution(resolution)?;
    let sounding = parse_pitch_mode(pitch)?;
    guard(|| {
        let codes: Vec<i64> = py.allow_threads(|| {
            let arr = representations::note_array::to_note_array_pitched(
                &score.inner,
                resolution,
                sounding,
            );
            let opts = EventOptions {
                max_time_shift,
                velocity_bins,
                encode_velocity,
            };
            representations::to_event_sequence(&arr, &opts)
                .codes
                .into_iter()
                .map(|c| c as i64)
                .collect()
        });
        Ok(Array1::from(codes).into_pyarray_bound(py))
    })
}

#[pyfunction]
#[pyo3(signature = (
    array,
    resolution=representations::note_array::DEFAULT_RESOLUTION,
    max_time_shift=representations::DEFAULT_MAX_TIME_SHIFT,
    velocity_bins=representations::DEFAULT_VELOCITY_BINS,
    encode_velocity=true,
))]
fn from_event_sequence(
    py: Python<'_>,
    array: PyReadonlyArray1<i64>,
    resolution: u16,
    max_time_shift: u32,
    velocity_bins: u8,
    encode_velocity: bool,
) -> PyResult<PyScore> {
    let resolution = require_resolution(resolution)?;
    guard(|| {
        // Ignore negative padding (e.g. pad_value=-1) and out-of-range codes
        // rather than clamping them to 0 (note-on C-1).
        let codes: Vec<u32> = array
            .as_array()
            .iter()
            .filter_map(|&c| u32::try_from(c).ok())
            .collect();
        let score = py.allow_threads(|| {
            let seq = EventSequence {
                codes,
                resolution,
                max_time_shift,
                velocity_bins,
                encode_velocity,
            };
            let na = representations::from_event_sequence(&seq);
            representations::from_note_array(&na)
        });
        Ok(PyScore::from(score))
    })
}

/// Event-sequence vocabulary size for the given options.
#[pyfunction]
#[pyo3(signature = (
    max_time_shift=representations::DEFAULT_MAX_TIME_SHIFT,
    velocity_bins=representations::DEFAULT_VELOCITY_BINS,
    encode_velocity=true,
))]
fn event_vocab_size(max_time_shift: u32, velocity_bins: u8, encode_velocity: bool) -> u32 {
    EventSequence {
        codes: Vec::new(),
        resolution: 1,
        max_time_shift: max_time_shift.max(1),
        velocity_bins: velocity_bins.max(1),
        encode_velocity,
    }
    .vocab_size()
}

/// Human-readable name of an event-sequence code (e.g. ``"note-on:60"``).
#[pyfunction]
#[pyo3(signature = (
    code,
    max_time_shift=representations::DEFAULT_MAX_TIME_SHIFT,
    velocity_bins=representations::DEFAULT_VELOCITY_BINS,
    encode_velocity=true,
))]
fn event_name(code: i64, max_time_shift: u32, velocity_bins: u8, encode_velocity: bool) -> String {
    let Ok(code) = u32::try_from(code) else {
        return format!("unknown:{code}");
    };
    EventSequence {
        codes: Vec::new(),
        resolution: 1,
        max_time_shift: max_time_shift.max(1),
        velocity_bins: velocity_bins.max(1),
        encode_velocity,
    }
    .event_name(code)
}

#[pyfunction]
#[pyo3(signature = (
    score,
    resolution=representations::note_array::DEFAULT_RESOLUTION,
    encode_velocity=true,
    *,
    pitch="sounding",
))]
fn to_piano_roll<'py>(
    py: Python<'py>,
    score: &PyScore,
    resolution: u16,
    encode_velocity: bool,
    pitch: &str,
) -> PyResult<Bound<'py, PyArray2<u8>>> {
    let resolution = require_resolution(resolution)?;
    let sounding = parse_pitch_mode(pitch)?;
    guard(|| {
        let pr = py.allow_threads(|| {
            let arr = representations::note_array::to_note_array_pitched(
                &score.inner,
                resolution,
                sounding,
            );
            representations::to_piano_roll(&arr, encode_velocity)
        });
        let t = pr.num_steps as usize;
        let data = Array2::from_shape_vec((t, PITCH_COUNT), pr.data)
            .expect("piano-roll data length matches T*128");
        Ok(data.into_pyarray_bound(py))
    })
}

#[pyfunction]
#[pyo3(signature = (array, resolution=representations::note_array::DEFAULT_RESOLUTION, encode_velocity=true))]
fn from_piano_roll(
    py: Python<'_>,
    array: PyReadonlyArray2<u8>,
    resolution: u16,
    encode_velocity: bool,
) -> PyResult<PyScore> {
    let resolution = require_resolution(resolution)?;
    guard(|| {
        let view = array.as_array();
        if view.ncols() != PITCH_COUNT {
            return Err(PyValueError::new_err("piano roll must have shape (T, 128)"));
        }
        let num_steps = view.nrows() as u32;
        let data: Vec<u8> = view.iter().copied().collect();
        let score = py.allow_threads(|| {
            let pr = PianoRoll {
                resolution,
                num_steps,
                encode_velocity,
                data,
            };
            let na = representations::from_piano_roll(&pr);
            representations::from_note_array(&na)
        });
        Ok(PyScore::from(score))
    })
}

#[pyfunction]
#[pyo3(signature = (
    score,
    resolution=representations::note_array::DEFAULT_RESOLUTION,
    measure_resolution=None,
    *,
    pitch="sounding",
))]
fn compute_metrics<'py>(
    py: Python<'py>,
    score: &PyScore,
    resolution: u16,
    measure_resolution: Option<u32>,
    pitch: &str,
) -> PyResult<Bound<'py, pyo3::types::PyDict>> {
    let resolution = require_resolution(resolution)?;
    let sounding = parse_pitch_mode(pitch)?;
    guard(|| {
        use representations::metrics as mx;
        let mr = measure_resolution.unwrap_or(4 * resolution as u32).max(1);
        let (
            n_pitches,
            n_pcs,
            range,
            hist,
            p_ent,
            pc_ent,
            poly,
            poly_rate,
            empty_beat,
            scale_c,
            groove_c,
        ) = py.allow_threads(|| {
            let arr = representations::note_array::to_note_array_pitched(
                &score.inner,
                resolution,
                sounding,
            );
            (
                mx::n_pitches_used(&arr),
                mx::n_pitch_classes_used(&arr),
                mx::pitch_range(&arr),
                mx::pitch_class_histogram(&arr).to_vec(),
                mx::pitch_entropy(&arr),
                mx::pitch_class_entropy(&arr),
                mx::polyphony(&arr),
                mx::polyphony_rate(&arr, 2),
                mx::empty_beat_rate(&arr),
                mx::scale_consistency(&arr),
                mx::groove_consistency(&arr, mr),
            )
        });

        let dict = pyo3::types::PyDict::new_bound(py);
        dict.set_item("n_pitches_used", n_pitches)?;
        dict.set_item("n_pitch_classes_used", n_pcs)?;
        dict.set_item("pitch_range", range)?;
        dict.set_item("pitch_class_histogram", hist)?;
        dict.set_item("pitch_entropy", p_ent)?;
        dict.set_item("pitch_class_entropy", pc_ent)?;
        dict.set_item("polyphony", poly)?;
        dict.set_item("polyphony_rate", poly_rate)?;
        dict.set_item("empty_beat_rate", empty_beat)?;
        dict.set_item("scale_consistency", scale_c)?;
        dict.set_item("groove_consistency", groove_c)?;
        Ok(dict)
    })
}

/// Fraction of notes falling in the given diatonic scale (`root`: 0..=11,
/// `mode`: `"major"` or `"minor"`).
#[pyfunction]
#[pyo3(signature = (
    score,
    root,
    mode="major",
    resolution=representations::note_array::DEFAULT_RESOLUTION,
))]
fn pitch_in_scale_rate(
    py: Python<'_>,
    score: &PyScore,
    root: u8,
    mode: &str,
    resolution: u16,
) -> PyResult<f64> {
    let resolution = require_resolution(resolution)?;
    if root >= 12 {
        return Err(PyValueError::new_err(format!(
            "root must be 0..=11, not {root}"
        )));
    }
    let scale_mode = match mode.to_ascii_lowercase().as_str() {
        "major" => "major",
        "minor" => "minor",
        other => {
            return Err(PyValueError::new_err(format!(
                "mode must be \"major\" or \"minor\", not {other:?}"
            )))
        }
    };
    guard(|| {
        Ok(py.allow_threads(|| {
            let arr = representations::to_note_array(&score.inner, resolution);
            representations::metrics::pitch_in_scale_rate(&arr, root, scale_mode)
        }))
    })
}

// ---------------------------------------------------------------------------
// Module registration
// ---------------------------------------------------------------------------

/// The compiled Rust extension module (``lytk._core``).
#[pymodule]
fn _core(m: &Bound<'_, PyModule>) -> PyResult<()> {
    install_panic_hook();
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    m.add("LytkError", m.py().get_type_bound::<LytkError>())?;
    m.add("InternalError", m.py().get_type_bound::<InternalError>())?;
    m.add("ParseError", parse_error_type(m.py())?)?;
    m.add("LilyPondSyntaxError", syntax_error_type(m.py())?)?;
    m.add_class::<PyDiagnostic>()?;
    m.add_function(wrap_pyfunction!(check_lilypond, m)?)?;
    m.add_class::<PyHeaderField>()?;
    m.add_function(wrap_pyfunction!(header_fields, m)?)?;
    m.add_class::<PyLilyPondVersion>()?;
    m.add_function(wrap_pyfunction!(lilypond_version, m)?)?;
    m.add_function(wrap_pyfunction!(set_lilypond_version, m)?)?;
    m.add_function(wrap_pyfunction!(strip_lilypond_version, m)?)?;
    m.add_class::<PyToken>()?;
    m.add_function(wrap_pyfunction!(tokenize, m)?)?;
    m.add_function(wrap_pyfunction!(strip_comments, m)?)?;
    m.add_function(wrap_pyfunction!(source_stats, m)?)?;
    m.add_function(wrap_pyfunction!(info, m)?)?;
    m.add_function(wrap_pyfunction!(_panic_for_tests, m)?)?;
    m.add_function(wrap_pyfunction!(_unpickle_score, m)?)?;

    // Score class
    m.add_class::<PyScore>()?;

    // Structured note-navigation classes (Part / Measure / Voice / Note / …)
    navigation::register(m)?;

    // Adapter functions
    m.add_function(wrap_pyfunction!(from_musicxml, m)?)?;
    m.add_function(wrap_pyfunction!(from_musicxml_string, m)?)?;
    m.add_function(wrap_pyfunction!(from_musicxml_bytes, m)?)?;
    m.add_function(wrap_pyfunction!(from_lilypond, m)?)?;
    m.add_function(wrap_pyfunction!(from_lilypond_string, m)?)?;
    m.add_function(wrap_pyfunction!(from_lilypond_movements, m)?)?;
    m.add_function(wrap_pyfunction!(from_lilypond_movements_string, m)?)?;
    m.add_function(wrap_pyfunction!(to_lilypond, m)?)?;
    m.add_function(wrap_pyfunction!(flatten, m)?)?;
    m.add_function(wrap_pyfunction!(flatten_string, m)?)?;
    m.add_function(wrap_pyfunction!(to_musicxml, m)?)?;
    m.add_function(wrap_pyfunction!(to_mxl_bytes, m)?)?;
    m.add_function(wrap_pyfunction!(from_abc, m)?)?;
    m.add_function(wrap_pyfunction!(from_abc_string, m)?)?;
    m.add_function(wrap_pyfunction!(from_abc_tunes, m)?)?;
    m.add_function(wrap_pyfunction!(from_abc_tunes_string, m)?)?;
    m.add_function(wrap_pyfunction!(to_abc, m)?)?;
    m.add_function(wrap_pyfunction!(from_humdrum, m)?)?;
    m.add_function(wrap_pyfunction!(from_humdrum_string, m)?)?;
    m.add_function(wrap_pyfunction!(to_humdrum, m)?)?;
    m.add_function(wrap_pyfunction!(from_midi, m)?)?;
    m.add_function(wrap_pyfunction!(from_midi_bytes, m)?)?;
    m.add_function(wrap_pyfunction!(to_midi, m)?)?;
    m.add_function(wrap_pyfunction!(to_midi_bytes, m)?)?;

    // Transform functions
    m.add_function(wrap_pyfunction!(transpose, m)?)?;
    m.add_function(wrap_pyfunction!(transpose_interval, m)?)?;
    m.add_function(wrap_pyfunction!(transpose_to_key, m)?)?;
    m.add_function(wrap_pyfunction!(change_language, m)?)?;
    m.add_function(wrap_pyfunction!(invert, m)?)?;
    m.add_function(wrap_pyfunction!(retrograde, m)?)?;

    // ML representations & metrics
    m.add_function(wrap_pyfunction!(to_note_array, m)?)?;
    m.add_function(wrap_pyfunction!(from_note_array, m)?)?;
    m.add_function(wrap_pyfunction!(to_event_sequence, m)?)?;
    m.add_function(wrap_pyfunction!(from_event_sequence, m)?)?;
    m.add_function(wrap_pyfunction!(event_vocab_size, m)?)?;
    m.add_function(wrap_pyfunction!(event_name, m)?)?;
    m.add_function(wrap_pyfunction!(to_piano_roll, m)?)?;
    m.add_function(wrap_pyfunction!(from_piano_roll, m)?)?;
    m.add_function(wrap_pyfunction!(compute_metrics, m)?)?;
    m.add_function(wrap_pyfunction!(pitch_in_scale_rate, m)?)?;

    Ok(())
}
