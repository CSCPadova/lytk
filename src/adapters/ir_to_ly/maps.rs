//! Mapping/conversion functions: articulation, ornament, clef, key, time,
//! duration, pitch, harmony, figured-bass, tempo.

use num::rational::Ratio;

use crate::ir::articulation::{
    ArticulationType, DynamicType, OrnamentType, Technical, TechnicalType, WedgeType,
};
use crate::ir::direction::PedalType;
use crate::ir::duration::Duration;
use crate::ir::duration::NoteType;
use crate::ir::harmony::{Figure, FigureAccidental};
use crate::ir::language::{pitch_name, PitchLanguage, PitchMode};
use crate::ir::measure::{Clef, ClefSign, KeyMode, KeySignature, TimeSignature};
use crate::ir::note::Note;
use crate::ir::pitch::Pitch;

/// Articulation -> LilyPond suffix.
pub(super) fn articulation_to_ly(name: &ArticulationType) -> &'static str {
    use ArticulationType as A;
    match name {
        A::Accent | A::Stress => "->",
        A::StrongAccent => "-^",
        A::Staccato | A::Spiccato => "-.",
        A::Staccatissimo | A::Unstress => "-!",
        A::Tenuto => "--",
        A::DetachedLegato => "-_",
        A::BreathMark => "\\breathe",
        _ => "",
    }
}

/// Ornament -> LilyPond suffix.
pub(super) fn ornament_to_ly(name: &OrnamentType) -> &'static str {
    use OrnamentType as O;
    match name {
        O::TrillMark => "\\trill",
        O::Mordent => "\\mordent",
        O::InvertedMordent => "\\prall",
        O::Turn => "\\turn",
        O::InvertedTurn => "\\reverseturn",
        O::Shake => "\\shake",
        O::Tremolo => ":",
        _ => "",
    }
}

/// Hairpin -> LilyPond command (none for a continuation over a line
/// break: LilyPond's hairpins just go on).
pub(super) fn wedge_to_ly(kind: WedgeType) -> &'static str {
    match kind {
        WedgeType::Crescendo => "\\<",
        WedgeType::Diminuendo => "\\>",
        WedgeType::Stop => "\\!",
        WedgeType::Continue => "",
    }
}

/// Pedal mark -> LilyPond command (none for the marks LilyPond's sustain
/// pedal doesn't have).
pub(super) fn pedal_to_ly(kind: PedalType) -> &'static str {
    match kind {
        PedalType::Start => "\\sustainOn",
        PedalType::Stop => "\\sustainOff",
        PedalType::Change => "\\sustainOff\\sustainOn",
        _ => "",
    }
}

/// A fingering: `-3` for a number, `-\finger "…"` for any other text,
/// which LilyPond read as something else after the `-`: an articulation
/// (`+3`, `-7`), a rest (`R`), a note (`d`), a fraction (`1/2`), Scheme
/// (`#1`), or a word ending at a space (`3 5`). None when empty: a lone `-`
/// was a syntax error.
pub(super) fn fingering_to_ly(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        None
    } else if text.bytes().all(|b| b.is_ascii_digit()) {
        Some(format!("-{text}"))
    } else {
        let text = super::helpers::escape_ly_string(text);
        Some(format!("-\\finger \"{text}\""))
    }
}

/// Technical indication -> LilyPond post-event (none for the ones
/// LilyPond has no command for).
pub(super) fn technical_to_ly(tech: &Technical) -> Option<String> {
    use TechnicalType as T;
    Some(match tech.name {
        T::Fingering => return fingering_to_ly(&tech.value),
        T::UpBow => "\\upbow".into(),
        T::DownBow => "\\downbow".into(),
        T::OpenString => "\\open".into(),
        T::SnapPizzicato => "\\snappizzicato".into(),
        T::Harmonic => "\\flageolet".into(),
        T::Stopped => "-+".into(),
        // `\3`; a string named otherwise is no LilyPond command
        T::String if !tech.value.is_empty() && tech.value.bytes().all(|b| b.is_ascii_digit()) => {
            format!("\\{}", tech.value)
        }
        _ => return None,
    })
}

/// Clef (sign, line, octave_change) -> LilyPond clef name.
pub(super) fn clef_to_ly(clef: &Clef) -> String {
    let base = match (clef.sign, clef.line) {
        (ClefSign::G, 2) => "treble",
        (ClefSign::G, 1) => "french",
        (ClefSign::C, 1) => "soprano",
        (ClefSign::C, 2) => "mezzosoprano",
        (ClefSign::C, 3) => "alto",
        (ClefSign::C, 4) => "tenor",
        (ClefSign::C, 5) => "baritone",
        (ClefSign::F, 4) => "bass",
        (ClefSign::F, 3) => "varbaritone",
        (ClefSign::F, 5) => "subbass",
        (ClefSign::Percussion, _) => "percussion",
        (ClefSign::Tab, _) => "tab",
        _ => "treble",
    };

    let suffix = match clef.octave_change {
        1 => "^8",
        -1 => "_8",
        2 => "^15",
        -2 => "_15",
        _ => "",
    };

    format!("\\clef \"{base}{suffix}\"")
}

/// Key signature -> LilyPond `\key` command, with the tonic spelled in the
/// emitted `\language` (a Nederlands "fis" under `\language "english"` would
/// not compile and was silently dropped on re-parse).
pub(super) fn key_to_ly(key: &KeySignature, lang: PitchLanguage) -> String {
    let mode = match key.mode {
        KeyMode::Minor | KeyMode::Aeolian => "\\minor",
        KeyMode::Dorian => "\\dorian",
        KeyMode::Phrygian => "\\phrygian",
        KeyMode::Lydian => "\\lydian",
        KeyMode::Mixolydian => "\\mixolydian",
        KeyMode::Locrian => "\\locrian",
        KeyMode::Major | KeyMode::Ionian => "\\major",
    };
    let (step, alter) = key.tonic();
    let alter = Ratio::from_integer(alter);
    let tonic = pitch_name(step, alter, lang)
        .or_else(|| pitch_name(step, alter, PitchLanguage::Nederlands))
        .unwrap_or_else(|| step.name().to_lowercase());
    format!("\\key {tonic} {mode}")
}

/// Time signature -> LilyPond `\time` command.
/// `\time 3/4`; an additive meter as LilyPond writes it, `\compoundMeter
/// #'((3 2 8))` (`\time 3+2/8` is no LilyPond syntax).
pub(super) fn time_to_ly(ts: &TimeSignature) -> String {
    if ts.beats.contains('+') {
        let parts: Vec<&str> = ts.beats.split('+').map(str::trim).collect();
        format!("\\compoundMeter #'(({} {}))", parts.join(" "), ts.beat_type)
    } else {
        format!("\\time {}/{}", ts.beats, ts.beat_type)
    }
}

/// Duration -> LilyPond duration string (e.g. "4", "8.", "2..").
/// A length no value can write (a 3/4 bar rest) is a scaled whole: `1*3/4`.
pub(super) fn duration_to_ly(dur: &Duration) -> String {
    let base = if dur.base == Ratio::new(2, 1) {
        "\\breve".to_string()
    } else if dur.base == Ratio::new(4, 1) {
        "\\longa".to_string()
    } else if dur.base == Ratio::new(8, 1) {
        "\\maxima".to_string()
    } else if let Some(log) = dur.lilypond_log() {
        (1i64 << log).to_string()
    } else {
        // The dotted length, as dots can't follow a factor.
        let dotted = Duration {
            tuplet_normal: 1,
            tuplet_actual: 1,
            ..dur.clone()
        }
        .actual_duration();
        return match (*dotted.numer(), *dotted.denom()) {
            (n, 1) => format!("1*{n}"),
            (n, d) => format!("1*{n}/{d}"),
        };
    };
    let dots = ".".repeat(dur.dots as usize);
    format!("{base}{dots}")
}

/// A length as one LilyPond duration (a `\partial`, a chord-mode chord):
/// one written value when it is one (`2.`), else a
/// multiple of its unit (`8*5`, and `4*2/3` for a tuplet's length).
pub(super) fn length_to_ly(dur: &Duration) -> String {
    let len = dur.actual_duration();
    if let [one] = crate::ir::notate::notate(len, None).as_slice() {
        if one.actual_duration() == len {
            return duration_to_ly(one);
        }
    }
    let den = *len.denom();
    if (den as u64).is_power_of_two() {
        format!("{den}*{}", len.numer())
    } else {
        let q = len * Ratio::from_integer(4);
        format!("4*{}/{}", q.numer(), q.denom())
    }
}

/// Tremolo suffix -> `:N` for single-note tremolo (e.g. `:32`), empty if no tremolo.
/// Whole/half/quarter notes carry 0 stem beams, so their subdivision denominator
/// starts from 4 (`4 << marks`); beamed notes (8th, 16th, ...) add `marks` beams.
pub(super) fn tremolo_suffix(note: &Note) -> String {
    if note.tremolo_marks > 0 && !note.two_note_tremolo {
        let base_denom = (*note.duration.base.denom() as u32).max(4);
        let marks = note.tremolo_marks.min(crate::ir::note::MAX_TREMOLO_MARKS);
        let n = u64::from(base_denom) << marks;
        format!(":{n}")
    } else {
        String::new()
    }
}

/// Pitch -> LilyPond pitch string with octave marks.
///
/// In absolute mode, octave marks are relative to `c` (octave 3 in our
/// numbering: LilyPond's unadorned `c` = middle-C-minus-one-octave = C3).
/// In relative mode, the closest interval to `prev` is computed and
/// extra `'` or `,` marks adjust from the inferred octave.
pub(super) fn pitch_to_ly(
    pitch: &Pitch,
    lang: PitchLanguage,
    prev: Option<&Pitch>,
    mode: PitchMode,
) -> String {
    let name = pitch_name(pitch.step, pitch.alter, lang)
        .unwrap_or_else(|| pitch.step.name().to_lowercase());

    let octave_diff = match mode {
        PitchMode::Relative => {
            if let Some(prev) = prev {
                relative_octave(prev, pitch)
            } else {
                // First note in relative mode: absolute-style from c (octave 3)
                pitch.octave - 3
            }
        }
        PitchMode::Absolute => pitch.octave - 3,
    };

    let oct_marks = super::helpers::octave_marks(octave_diff);

    let acc_suffix = match pitch.accidental {
        crate::ir::pitch::AccidentalDisplay::Forced => "!",
        crate::ir::pitch::AccidentalDisplay::Cautionary => "?",
        _ => "",
    };

    format!("{name}{oct_marks}{acc_suffix}")
}

/// Calculate the octave marks needed for LilyPond relative mode.
///
/// In relative mode each pitch is interpreted as the nearest interval (within
/// a fourth) from the previous pitch. Extra `'` or `,` marks adjust from
/// that inferred octave.
pub(super) fn relative_octave(prev: &Pitch, curr: &Pitch) -> i32 {
    let prev_abs = prev.octave * 7 + prev.step.index();

    // Find the octave LilyPond infers (closest diatonic distance to `prev`).
    let mut best_octave = prev.octave;
    let mut best_diff = i32::MAX;

    for oct_try in [prev.octave - 1, prev.octave, prev.octave + 1] {
        let try_abs = oct_try * 7 + curr.step.index();
        let diff = (try_abs - prev_abs).abs();
        if diff < best_diff {
            best_diff = diff;
            best_octave = oct_try;
        }
    }

    curr.octave - best_octave
}

/// Beat-unit name -> LilyPond duration number.
pub(super) fn beat_unit_to_ly(unit: NoteType) -> &'static str {
    match unit {
        NoteType::Whole => "1",
        NoteType::Half => "2",
        NoteType::Eighth => "8",
        NoteType::Sixteenth => "16",
        NoteType::ThirtySecond => "32",
        NoteType::SixtyFourth => "64",
        NoteType::OneHundredTwentyEighth => "128",
        _ => "4",
    }
}

/// Single figured bass figure -> LilyPond string.
pub(super) fn figure_to_ly(fig: &Figure) -> String {
    let num = match fig.number {
        Some(n) => n.to_string(),
        None => "_".to_string(),
    };
    // The suffix's accidental, else the prefix's.
    let alter = match fig.suffix.as_ref().or(fig.prefix.as_ref()) {
        Some(FigureAccidental::Sharp) => "+",
        Some(FigureAccidental::DoubleSharp | FigureAccidental::SharpSharp) => "++",
        Some(FigureAccidental::Flat) => "-",
        Some(FigureAccidental::FlatFlat) => "--",
        Some(FigureAccidental::Natural) => "!",
        _ => "",
    };
    format!("{num}{alter}")
}

/// Tempo direction -> LilyPond `\tempo` command.
pub(super) fn tempo_to_ly(tempo: &crate::ir::direction::TempoDirection) -> String {
    let dots = ".".repeat(tempo.dots as usize);

    let escaped = tempo.text.as_deref().map(super::helpers::escape_ly_string);
    // LilyPond takes a whole number of beats a minute.
    let per_minute = tempo.per_minute.map(|b| b.round().max(1.0) as u32);
    match (&escaped, &tempo.beat_unit, per_minute) {
        (Some(text), Some(unit), Some(bpm)) => {
            let ly_dur = beat_unit_to_ly(*unit);
            format!("\\tempo \"{text}\" {ly_dur}{dots} = {bpm}")
        }
        (None, Some(unit), Some(bpm)) => {
            let ly_dur = beat_unit_to_ly(*unit);
            format!("\\tempo {ly_dur}{dots} = {bpm}")
        }
        (Some(text), _, _) => {
            format!("\\tempo \"{text}\"")
        }
        (None, None, Some(bpm)) => {
            format!("\\tempo 4 = {bpm}")
        }
        _ => String::new(),
    }
}

/// A dynamic as LilyPond writes it: `\\pp` for the ones it defines,
/// `-#(make-dynamic-script "pppppp")` (a post-event) for any other.
pub(super) fn dynamic_to_ly(sign: &DynamicType) -> String {
    use DynamicType as D;
    match sign {
        // `ly/dynamic-scripts-init.ly`.
        D::Ppppp
        | D::Pppp
        | D::Ppp
        | D::Pp
        | D::P
        | D::Mp
        | D::Mf
        | D::F
        | D::Ff
        | D::Fff
        | D::Ffff
        | D::Fffff
        | D::Fp
        | D::Sf
        | D::Sfp
        | D::Sff
        | D::Sfz
        | D::Fz
        | D::Sp
        | D::Spp
        | D::Rfz
        | D::N => format!("\\{sign}"),
        _ => {
            let sign = sign.as_str().replace(['"', '\\'], "");
            format!("-#(make-dynamic-script \"{sign}\")")
        }
    }
}

#[cfg(test)]
mod partial_tests {
    use super::*;

    #[test]
    fn partial_lengths() {
        let p = |n, d| length_to_ly(&Duration::new(Ratio::new(n, d)));
        assert_eq!(p(1, 4), "4");
        assert_eq!(p(3, 4), "2.");
        assert_eq!(p(5, 8), "8*5");
        assert_eq!(p(1, 6), "4*2/3");
    }
}
