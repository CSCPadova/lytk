use super::*;
use crate::ir::articulation::{
    Articulation, ArticulationType, DynamicType, LyricSyllable, OrnamentType, Placement,
    ShowNumber, SlurEvent, StartStop, SyllabicType, TieEvent, WedgeType,
};
use crate::ir::duration::{Duration, Frac};
use crate::ir::measure::{Clef, KeyMode, KeySignature, Measure, MeasureAttributes, TimeSignature};
use crate::ir::note::{Note, Rest, VoiceElement};
use crate::ir::pitch::{Pitch, PitchStep};
use crate::ir::score::{Score, ScoreChild};
use crate::ir::voice::Voice;
use num::rational::Ratio;
use std::collections::HashMap;

use crate::ir::direction::{OctaveShiftType, PedalType};
use crate::ir::harmony::{ChordKind, DegreeType, FigureAccidental};
use emit::{attachments_to_ly, chord_to_ly, rest_to_ly};
use maps::{clef_to_ly, duration_to_ly, figure_to_ly, key_to_ly, pitch_to_ly};

fn make_note(step: PitchStep, octave: i32, dur: Duration) -> Note {
    Note::new(Pitch::new(step, octave), dur)
}

fn make_simple_score() -> Score {
    // C4 quarter, D4 quarter, E4 quarter, F4 quarter
    let notes: Vec<VoiceElement> = vec![
        VoiceElement::Note(Box::new(make_note(PitchStep::C, 4, Duration::quarter()))),
        VoiceElement::Note(Box::new(make_note(PitchStep::D, 4, Duration::quarter()))),
        VoiceElement::Note(Box::new(make_note(PitchStep::E, 4, Duration::quarter()))),
        VoiceElement::Note(Box::new(make_note(PitchStep::F, 4, Duration::quarter()))),
    ];
    let voice = Voice {
        number: 1,
        elements: notes,
    };
    let mut measure = Measure::new(1);
    measure.attributes = Some(MeasureAttributes {
        key: Some(KeySignature {
            fifths: 0,
            mode: KeyMode::Major,
        }),
        time: Some(TimeSignature::default()), // 4/4
        clefs: {
            let mut m = HashMap::new();
            m.insert(1, Clef::default()); // treble
            m
        },
        ..Default::default()
    });
    measure.voices.push(voice);

    let mut part = Part::new("P1");
    part.name = "Piano".to_string();
    part.measures.push(measure);

    let mut score = Score::new();
    score.metadata.title = Some("Test".to_string());
    score.children.push(ScoreChild::Part(part));
    score
}

#[test]
fn test_emit_simple_score() {
    let score = make_simple_score();
    let adapter = IrToLyAdapter::new();
    let ly = adapter.convert(&score).unwrap();

    assert!(ly.contains("\\version \"2.24.0\""));
    assert!(ly.contains("\\language \"nederlands\""));
    assert!(ly.contains("title = \"Test\""));
    assert!(ly.contains("\\key c \\major"));
    assert!(ly.contains("\\time 4/4"));
    assert!(ly.contains("\\clef \"treble\""));
    // Check notes are present (absolute mode: C4 = c')
    assert!(ly.contains("c'"));
    assert!(ly.contains("d'"));
    assert!(ly.contains("e'"));
    assert!(ly.contains("f'"));
    assert!(ly.contains("\\score {"));
    assert!(ly.contains("\\layout { }"));
    assert!(ly.contains("\\midi { }"));
}

#[test]
fn test_duration_ratio_tuplet_emits_wrapper() {
    // Three triplet eighths carrying only a Duration ratio (no TupletDisplay) —
    // as produced by MIDI import / MusicXML <time-modification> without a
    // <tuplet> bracket. They must be wrapped in `\tuplet 3/2 { … }`, not emitted
    // as three plain eighths (which would overfill the bar → invalid LilyPond).
    let mut e = Duration::eighth();
    e.tuplet_actual = 3;
    e.tuplet_normal = 2;
    let notes = vec![
        VoiceElement::Note(Box::new(make_note(PitchStep::C, 5, e.clone()))),
        VoiceElement::Note(Box::new(make_note(PitchStep::D, 5, e.clone()))),
        VoiceElement::Note(Box::new(make_note(PitchStep::E, 5, e))),
    ];
    let mut measure = Measure::new(1);
    measure.attributes = Some(MeasureAttributes {
        time: Some(TimeSignature::default()),
        clefs: {
            let mut m = HashMap::new();
            m.insert(1, Clef::default());
            m
        },
        ..Default::default()
    });
    measure.voices.push(Voice {
        number: 1,
        elements: notes,
    });
    let mut part = Part::new("P1");
    part.measures.push(measure);
    let mut score = Score::new();
    score.children.push(ScoreChild::Part(part));

    let ly = IrToLyAdapter::new().convert(&score).unwrap();
    assert!(
        ly.contains("\\tuplet 3/2 {"),
        "duration-ratio triplet must emit a \\tuplet wrapper; got:\n{ly}"
    );
    // Exactly one wrapper opened and closed (braces balanced overall).
    assert_eq!(ly.matches('{').count(), ly.matches('}').count());
}

#[test]
fn test_emit_duration_formats() {
    assert_eq!(duration_to_ly(&Duration::whole()), "1");
    assert_eq!(duration_to_ly(&Duration::half()), "2");
    assert_eq!(duration_to_ly(&Duration::quarter()), "4");
    assert_eq!(duration_to_ly(&Duration::eighth()), "8");
    assert_eq!(duration_to_ly(&Duration::sixteenth()), "16");
    assert_eq!(duration_to_ly(&Duration::dotted(Ratio::new(1, 4), 1)), "4.");
    assert_eq!(
        duration_to_ly(&Duration::dotted(Ratio::new(1, 4), 2)),
        "4.."
    );
}

#[test]
fn test_emit_pitch_absolute() {
    // C4 = c', D5 = d'', B3 = b
    let c4 = Pitch::new(PitchStep::C, 4);
    let d5 = Pitch::new(PitchStep::D, 5);
    let b3 = Pitch::new(PitchStep::B, 3);
    let c3 = Pitch::new(PitchStep::C, 3);

    let lang = PitchLanguage::Nederlands;

    assert_eq!(pitch_to_ly(&c4, lang, None, PitchMode::Absolute), "c'");
    assert_eq!(pitch_to_ly(&d5, lang, None, PitchMode::Absolute), "d''");
    assert_eq!(pitch_to_ly(&b3, lang, None, PitchMode::Absolute), "b");
    assert_eq!(pitch_to_ly(&c3, lang, None, PitchMode::Absolute), "c");
}

#[test]
fn test_emit_pitch_with_alter() {
    let fsharp4 = Pitch::with_alter(PitchStep::F, Ratio::new(1, 1), 4);
    let bflat3 = Pitch::with_alter(PitchStep::B, Ratio::new(-1, 1), 3);

    assert_eq!(
        pitch_to_ly(
            &fsharp4,
            PitchLanguage::Nederlands,
            None,
            PitchMode::Absolute
        ),
        "fis'"
    );
    assert_eq!(
        pitch_to_ly(
            &bflat3,
            PitchLanguage::Nederlands,
            None,
            PitchMode::Absolute
        ),
        "bes"
    );
}

#[test]
fn test_emit_rest_types() {
    assert_eq!(rest_to_ly(&Rest::new(Duration::quarter())), "r4");
    assert_eq!(rest_to_ly(&Rest::measure_rest(Duration::whole())), "R1");
    let mut spacer = Rest::new(Duration::half());
    spacer.is_spacer = true;
    assert_eq!(rest_to_ly(&spacer), "s2");
    // A 3/4 or 5/8 bar rest, as `R1*3/4` reads.
    let bar = |n, d| Rest::measure_rest(Duration::new(Ratio::new(n, d)));
    assert_eq!(rest_to_ly(&bar(3, 4)), "R1*3/4");
    assert_eq!(rest_to_ly(&bar(5, 8)), "R1*5/8");
    assert_eq!(rest_to_ly(&bar(3, 1)), "R1*3");
}

#[test]
fn test_emit_key_signatures() {
    assert_eq!(
        key_to_ly(
            &KeySignature {
                fifths: 0,
                mode: KeyMode::Major
            },
            PitchLanguage::Nederlands
        ),
        "\\key c \\major"
    );
    assert_eq!(
        key_to_ly(
            &KeySignature {
                fifths: 2,
                mode: KeyMode::Major
            },
            PitchLanguage::Nederlands
        ),
        "\\key d \\major"
    );
    assert_eq!(
        key_to_ly(
            &KeySignature {
                fifths: -3,
                mode: KeyMode::Minor
            },
            PitchLanguage::Nederlands
        ),
        "\\key c \\minor"
    );
}

#[test]
fn test_part_var_names_unique_for_zero_based_ids() {
    // P0 and P1 both mapped to "pA" (index_to_alpha(0) == index_to_alpha(1)),
    // so one part's variable shadowed the other on compile.
    let p0 = crate::ir::Part::new("P0");
    let p1 = crate::ir::Part::new("P1");
    assert_ne!(
        helpers::part_var_name(&p0),
        helpers::part_var_name(&p1),
        "0-based part ids must map to distinct LilyPond variables"
    );
}

#[test]
fn test_header_strings_escaped() {
    let mut score = Score::default();
    score.metadata.title = Some(r#"The "Great" Fugue"#.to_string());
    let adapter = IrToLyAdapter::new();
    let ly = adapter.convert(&score).unwrap();
    assert!(
        ly.contains(r#"title = "The \"Great\" Fugue""#),
        "embedded quotes must be escaped, got:\n{ly}"
    );
}

#[test]
fn test_emit_key_signature_matches_language() {
    // The tonic must be spelled in the emitted \language: a Nederlands "fis"
    // under \language "english" does not compile and was silently dropped on
    // re-parse.
    assert_eq!(
        key_to_ly(
            &KeySignature {
                fifths: 6,
                mode: KeyMode::Major
            },
            PitchLanguage::Nederlands
        ),
        "\\key fis \\major"
    );
    assert_eq!(
        key_to_ly(
            &KeySignature {
                fifths: 6,
                mode: KeyMode::Major
            },
            PitchLanguage::English
        ),
        "\\key fs \\major"
    );
    // Deutsch E-flat is "es" (LilyPond's scm/define-note-names.scm has no
    // "ees" in deutsch), same as note emission.
    assert_eq!(
        key_to_ly(
            &KeySignature {
                fifths: -3,
                mode: KeyMode::Major
            },
            PitchLanguage::Deutsch
        ),
        "\\key es \\major"
    );
}

#[test]
fn test_emit_clef() {
    use crate::ir::measure::ClefSign;
    assert_eq!(clef_to_ly(&Clef::default()), "\\clef \"treble\"");
    assert_eq!(
        clef_to_ly(&Clef {
            sign: ClefSign::F,
            line: 4,
            octave_change: 0
        }),
        "\\clef \"bass\""
    );
    assert_eq!(
        clef_to_ly(&Clef {
            sign: ClefSign::G,
            line: 2,
            octave_change: -1
        }),
        "\\clef \"treble_8\""
    );
}

#[test]
fn test_emit_attachments() {
    let mut note = make_note(PitchStep::C, 4, Duration::quarter());
    note.ties.push(TieEvent {
        tie_type: StartStop::Start,
    });
    note.slurs.push(SlurEvent {
        slur_type: StartStop::Start,
        number: 1,
        placement: Placement::Unspecified,
    });
    note.articulations.push(Articulation {
        name: ArticulationType::Staccato,
        placement: Placement::Unspecified,
    });

    let attach = attachments_to_ly(&note);
    assert!(attach.contains('~'));
    assert!(attach.contains('('));
    assert!(attach.contains("-."));
}

#[test]
fn breath_marks_take_no_direction() {
    // `\breathe` is no post-event: `_\breathe` was a syntax error in
    // LilyPond 2.26 (OpenScore's Lieder).
    let mut note = make_note(PitchStep::C, 4, Duration::quarter());
    note.articulations.push(Articulation {
        name: ArticulationType::BreathMark,
        placement: Placement::Below,
    });
    assert_eq!(attachments_to_ly(&note), "\\breathe");
}

#[test]
fn test_emit_chord() {
    use crate::ir::note::Chord;
    let notes = vec![
        make_note(PitchStep::C, 4, Duration::quarter()),
        make_note(PitchStep::E, 4, Duration::quarter()),
        make_note(PitchStep::G, 4, Duration::quarter()),
    ];
    let chord = Chord::new(Duration::quarter(), notes);
    let (ly, _) = chord_to_ly(&chord, PitchLanguage::Nederlands, PitchMode::Absolute, None);
    assert!(ly.starts_with('<'));
    assert!(ly.contains("c'"));
    assert!(ly.contains("e'"));
    assert!(ly.contains("g'"));
    assert!(ly.contains(">4"));
}

#[test]
fn test_roundtrip_mxml_to_ly() {
    // Parse a MusicXML fixture, then emit as LilyPond
    use crate::adapters::mxml_to_ir::MxmlToIrAdapter;
    use crate::adapters::ToIrAdapter;

    let xml_path = std::path::Path::new("tests/fixtures/xml/01a-Pitches-Pitches.xml");
    if !xml_path.exists() {
        return; // skip if fixtures not available
    }

    let to_ir = MxmlToIrAdapter;
    let score = to_ir.convert_file(xml_path).unwrap();

    let from_ir = IrToLyAdapter::new();
    let ly = from_ir.convert(&score).unwrap();

    assert!(ly.contains("\\version"));
    assert!(ly.contains("\\score {"));
    // Should have at least some notes
    assert!(ly.len() > 100);
}

#[test]
fn test_roundtrip_ly_to_ir_to_ly_with_variables() {
    use crate::adapters::ly_to_ir::LyToIrAdapter;
    use crate::adapters::ToIrAdapter;

    let input = r#"\version "2.24.0"

melody = {
  \key g \major
  \time 3/4
  c'4 d' e' |
  f' g' a' |
}

\score {
  \new Staff \melody
  \layout {}
}
"#;
    let to_ir = LyToIrAdapter::new();
    let score = to_ir.convert_str(input).unwrap();

    // Score should have notes from the variable
    let parts = score.parts();
    assert!(!parts.is_empty());
    let notes: Vec<_> = parts[0]
        .measures
        .iter()
        .flat_map(|m| &m.voices)
        .flat_map(|v| &v.elements)
        .filter_map(|e| match e {
            crate::ir::note::VoiceElement::Note(n) => Some(n.as_ref()),
            _ => None,
        })
        .collect();
    assert!(notes.len() >= 6, "Expected >= 6 notes, got {}", notes.len());

    // Emit back to LilyPond
    let from_ir = IrToLyAdapter::new();
    let ly = from_ir.convert(&score).unwrap();

    assert!(ly.contains("\\version"));
    assert!(ly.contains("\\score {"));
    // Should contain actual notes, not empty
    assert!(ly.contains("c'") || ly.contains("d'") || ly.contains("e'"));
}

#[test]
fn test_roundtrip_ly_preserves_relative_mode() {
    use crate::adapters::ly_to_ir::LyToIrAdapter;
    use crate::adapters::ToIrAdapter;

    let input = r#"\relative c' { c4 d e f }"#;
    let to_ir = LyToIrAdapter::new();
    let score = to_ir.convert_str(input).unwrap();

    let from_ir = IrToLyAdapter::new();
    let ly = from_ir.convert(&score).unwrap();

    // Should emit \relative since the score used relative mode
    assert!(
        ly.contains("\\relative"),
        "Output should contain \\relative when input used relative mode. Got:\n{}",
        ly
    );
}

#[test]
fn test_roundtrip_all_xml_fixtures_to_ly() {
    // MusicXML -> IR -> LilyPond for every fixture file; verify
    // non-empty output with required structural elements.
    use crate::adapters::mxml_to_ir::MxmlToIrAdapter;
    use crate::adapters::ToIrAdapter;

    let fixture_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("xml");
    let to_ir = MxmlToIrAdapter::new();
    let from_ir = IrToLyAdapter::new();

    let mut failures: Vec<(String, String)> = Vec::new();
    let mut success_count = 0;

    for entry in std::fs::read_dir(&fixture_dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "xml") {
            let xml = std::fs::read_to_string(&path).unwrap();
            let score = match to_ir.convert_str(&xml) {
                Ok(s) => s,
                Err(e) => {
                    failures.push((
                        path.file_name().unwrap().to_string_lossy().to_string(),
                        format!("parse: {e}"),
                    ));
                    continue;
                }
            };

            match from_ir.convert(&score) {
                Ok(ly) => {
                    if !ly.contains("\\version") || !ly.contains("\\score {") {
                        failures.push((
                            path.file_name().unwrap().to_string_lossy().to_string(),
                            "missing \\version or \\score block".to_string(),
                        ));
                    } else {
                        success_count += 1;
                    }
                }
                Err(e) => {
                    failures.push((
                        path.file_name().unwrap().to_string_lossy().to_string(),
                        format!("emit: {e}"),
                    ));
                }
            }
        }
    }

    if !failures.is_empty() {
        let report: Vec<String> = failures
            .iter()
            .map(|(f, e)| format!("  {f}: {e}"))
            .collect();
        panic!(
            "{} of {} fixture files failed roundtrip:\n{}",
            failures.len(),
            success_count + failures.len(),
            report.join("\n")
        );
    }

    assert!(
        success_count >= 100,
        "expected at least 100 fixtures, got {success_count}"
    );
}

#[test]
fn test_roundtrip_musicxml_fixture_to_ly_and_back() {
    // MusicXML -> IR -> LilyPond -> IR (re-parse) -> IR -> MusicXML
    // Verify the full round-trip produces non-empty output with
    // matching part counts.
    use crate::adapters::ir_to_mxml::IrToMxmlAdapter;
    use crate::adapters::ly_to_ir::LyToIrAdapter;
    use crate::adapters::mxml_to_ir::MxmlToIrAdapter;
    use crate::adapters::{FromIrAdapter, ToIrAdapter};

    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("musicxml")
        .join("ross_32_Rossini_Duetto_for_Cello_and_Bass_mvt.1.musicxml");
    if !fixture.exists() {
        return;
    }

    // MusicXML -> IR
    let mxml_to_ir = MxmlToIrAdapter::new();
    let score1 = mxml_to_ir.convert_file(&fixture).unwrap();
    let part_count = score1.parts().len();

    // IR -> LilyPond
    let ir_to_ly = IrToLyAdapter::new();
    let ly = ir_to_ly.convert(&score1).unwrap();
    assert!(ly.contains("\\version"));
    assert!(ly.len() > 500, "LilyPond output unexpectedly short");

    // LilyPond -> IR (re-parse)
    let ly_to_ir = LyToIrAdapter::new();
    let score2 = ly_to_ir.convert_str(&ly).unwrap();
    assert!(!score2.parts().is_empty(), "re-parsed IR should have parts");

    // IR -> MusicXML
    let ir_to_mxml = IrToMxmlAdapter::new();
    let mxml = ir_to_mxml.convert(&score2).unwrap();
    assert!(mxml.contains("<score-partwise"));
    assert!(mxml.contains("<part "));

    // Part count should match
    assert_eq!(
        score2.parts().len(),
        part_count,
        "re-parsed score should have same number of parts"
    );
}

#[test]
fn test_emit_tuplet() {
    use crate::ir::articulation::TupletDisplay;
    // Build a score with 3 notes in a 3/2 tuplet
    let notes: Vec<VoiceElement> = (0..3)
        .map(|i| {
            let mut n = Note::new(Pitch::new(PitchStep::C, 4), Duration::quarter());
            n.duration.tuplet_actual = 3;
            n.duration.tuplet_normal = 2;
            if i == 0 {
                n.tuplet = Some(TupletDisplay {
                    tuplet_type: StartStop::Start,
                    bracket: true,
                    show_number: Some(ShowNumber::Actual),
                });
            } else if i == 2 {
                n.tuplet = Some(TupletDisplay {
                    tuplet_type: StartStop::Stop,
                    bracket: true,
                    show_number: None,
                });
            }
            VoiceElement::Note(Box::new(n))
        })
        .collect();

    let voice = Voice {
        number: 1,
        elements: notes,
    };
    let mut measure = Measure::new(1);
    measure.voices.push(voice);

    let mut part = Part::new("P1");
    part.measures.push(measure);

    let mut score = Score::new();
    score.children.push(ScoreChild::Part(part));
    let adapter = IrToLyAdapter::new();
    let ly = adapter.convert(&score).unwrap();
    assert!(
        ly.contains("\\tuplet 3/2"),
        "should emit \\tuplet 3/2: {}",
        ly
    );
}

#[test]
fn test_emit_acciaccatura() {
    let mut n = Note::new(
        Pitch::new(PitchStep::E, 5),
        Duration::new(Ratio::new(1, 16)),
    );
    n.is_grace = true;
    n.grace_slash = true;
    let main = Note::new(Pitch::new(PitchStep::C, 4), Duration::quarter());
    let voice = Voice {
        number: 1,
        elements: vec![
            VoiceElement::Note(Box::new(n)),
            VoiceElement::Note(Box::new(main)),
        ],
    };
    let mut measure = Measure::new(1);
    measure.voices.push(voice);

    let mut part = Part::new("P1");
    part.measures.push(measure);

    let mut score = Score::new();
    score.children.push(ScoreChild::Part(part));
    let adapter = IrToLyAdapter::new();
    let ly = adapter.convert(&score).unwrap();
    // A slashed grace with no slur in the IR: `\\acciaccatura` would add one.
    assert!(
        ly.contains("\\slashedGrace"),
        "should emit \\slashedGrace: {}",
        ly
    );
}

#[test]
fn consecutive_graces_are_one_group() {
    let grace = |step| {
        let mut n = Note::new(Pitch::new(step, 5), Duration::new(Ratio::new(1, 16)));
        n.is_grace = true;
        n.grace_slash = true;
        VoiceElement::Note(Box::new(n))
    };
    let main = Note::new(Pitch::new(PitchStep::C, 4), Duration::quarter());
    let mut measure = Measure::new(1);
    measure.voices.push(Voice {
        number: 1,
        elements: vec![
            grace(PitchStep::E),
            grace(PitchStep::F),
            VoiceElement::Note(Box::new(main)),
        ],
    });
    let mut part = Part::new("P1");
    part.measures.push(measure);
    let mut score = Score::new();
    score.children.push(ScoreChild::Part(part));
    let ly = IrToLyAdapter::new().convert(&score).unwrap();
    assert_eq!(ly.matches("\\slashedGrace").count(), 1, "{ly}");
    assert!(ly.contains("\\slashedGrace { e''16 f''16 }"), "{ly}");
}

#[test]
fn test_emit_grace_not_acciaccatura() {
    let mut n = Note::new(
        Pitch::new(PitchStep::E, 5),
        Duration::new(Ratio::new(1, 16)),
    );
    n.is_grace = true;
    n.grace_slash = false;
    let main = Note::new(Pitch::new(PitchStep::C, 4), Duration::quarter());
    let voice = Voice {
        number: 1,
        elements: vec![
            VoiceElement::Note(Box::new(n)),
            VoiceElement::Note(Box::new(main)),
        ],
    };
    let mut measure = Measure::new(1);
    measure.voices.push(voice);

    let mut part = Part::new("P1");
    part.measures.push(measure);

    let mut score = Score::new();
    score.children.push(ScoreChild::Part(part));
    let adapter = IrToLyAdapter::new();
    let ly = adapter.convert(&score).unwrap();
    // Without a slur in the IR, `\\appoggiatura` would add one.
    assert!(ly.contains("\\grace e''16"), "should emit \\grace: {}", ly);
    assert!(!ly.contains("\\appoggiatura"), "{ly}");
    assert!(
        !ly.contains("\\acciaccatura"),
        "should NOT emit \\acciaccatura: {}",
        ly
    );
}

#[test]
fn test_emit_glissando() {
    let mut n = make_note(PitchStep::C, 4, Duration::quarter());
    n.glissando = Some(StartStop::Start);
    let n2 = make_note(PitchStep::E, 4, Duration::quarter());
    let voice = Voice {
        number: 1,
        elements: vec![
            VoiceElement::Note(Box::new(n)),
            VoiceElement::Note(Box::new(n2)),
        ],
    };
    let mut measure = Measure::new(1);
    measure.voices.push(voice);
    let mut part = Part::new("P1");
    part.measures.push(measure);
    let mut score = Score::new();
    score.children.push(ScoreChild::Part(part));
    let adapter = IrToLyAdapter::new();
    let ly = adapter.convert(&score).unwrap();
    assert!(
        ly.contains("\\glissando"),
        "should emit \\glissando: {}",
        ly
    );
}

#[test]
fn test_emit_glissando_dashed_style() {
    let mut n = make_note(PitchStep::C, 4, Duration::quarter());
    n.glissando = Some(StartStop::Start);
    n.glissando_line_type = Some(crate::ir::note::LineType::Dashed);
    let n2 = make_note(PitchStep::E, 4, Duration::quarter());
    let voice = Voice {
        number: 1,
        elements: vec![
            VoiceElement::Note(Box::new(n)),
            VoiceElement::Note(Box::new(n2)),
        ],
    };
    let mut measure = Measure::new(1);
    measure.voices.push(voice);
    let mut part = Part::new("P1");
    part.measures.push(measure);
    let mut score = Score::new();
    score.children.push(ScoreChild::Part(part));
    let adapter = IrToLyAdapter::new();
    let ly = adapter.convert(&score).unwrap();
    assert!(
        ly.contains("Glissando.style = #'dashed-line"),
        "should emit dashed-line override: {}",
        ly
    );
}

#[test]
fn test_emit_slide() {
    let mut n = make_note(PitchStep::C, 4, Duration::quarter());
    n.slide = Some(StartStop::Start);
    let n2 = make_note(PitchStep::E, 4, Duration::quarter());
    let voice = Voice {
        number: 1,
        elements: vec![
            VoiceElement::Note(Box::new(n)),
            VoiceElement::Note(Box::new(n2)),
        ],
    };
    let mut measure = Measure::new(1);
    measure.voices.push(voice);
    let mut part = Part::new("P1");
    part.measures.push(measure);
    let mut score = Score::new();
    score.children.push(ScoreChild::Part(part));
    let adapter = IrToLyAdapter::new();
    let ly = adapter.convert(&score).unwrap();
    assert!(
        ly.contains("\\glissando"),
        "slide should emit \\glissando: {}",
        ly
    );
}

#[test]
fn test_emit_arpeggio() {
    use crate::ir::note::{ArpeggioType, Chord};
    let notes = vec![
        make_note(PitchStep::C, 4, Duration::quarter()),
        make_note(PitchStep::E, 4, Duration::quarter()),
        make_note(PitchStep::G, 4, Duration::quarter()),
    ];
    let mut chord = Chord::new(Duration::quarter(), notes);
    chord.arpeggio = Some(ArpeggioType::Up);
    let voice = Voice {
        number: 1,
        elements: vec![VoiceElement::Chord(chord)],
    };
    let mut measure = Measure::new(1);
    measure.voices.push(voice);
    let mut part = Part::new("P1");
    part.measures.push(measure);
    let mut score = Score::new();
    score.children.push(ScoreChild::Part(part));
    let adapter = IrToLyAdapter::new();
    let ly = adapter.convert(&score).unwrap();
    assert!(
        ly.contains("\\arpeggioArrowUp"),
        "should emit \\arpeggioArrowUp: {}",
        ly
    );
    assert!(ly.contains("\\arpeggio"), "should emit \\arpeggio: {}", ly);
}

#[test]
fn test_emit_non_arpeggio() {
    use crate::ir::note::{ArpeggioType, Chord};
    let notes = vec![
        make_note(PitchStep::C, 4, Duration::quarter()),
        make_note(PitchStep::E, 4, Duration::quarter()),
    ];
    let mut chord = Chord::new(Duration::quarter(), notes);
    chord.arpeggio = Some(ArpeggioType::NonArpeggio);
    let voice = Voice {
        number: 1,
        elements: vec![VoiceElement::Chord(chord)],
    };
    let mut measure = Measure::new(1);
    measure.voices.push(voice);
    let mut part = Part::new("P1");
    part.measures.push(measure);
    let mut score = Score::new();
    score.children.push(ScoreChild::Part(part));
    let adapter = IrToLyAdapter::new();
    let ly = adapter.convert(&score).unwrap();
    assert!(
        ly.contains("\\arpeggioBracket"),
        "should emit \\arpeggioBracket: {}",
        ly
    );
}

#[test]
fn test_emit_after_grace() {
    let main = make_note(PitchStep::C, 5, Duration::quarter());
    let mut n = make_note(PitchStep::D, 5, Duration::sixteenth());
    n.is_grace = true;
    n.after_grace = true;
    let voice = Voice {
        number: 1,
        elements: vec![
            VoiceElement::Note(Box::new(main)),
            VoiceElement::Note(Box::new(n)),
        ],
    };
    let mut measure = Measure::new(1);
    measure.voices.push(voice);
    let mut part = Part::new("P1");
    part.measures.push(measure);
    let mut score = Score::new();
    score.children.push(ScoreChild::Part(part));
    let adapter = IrToLyAdapter::new();
    let ly = adapter.convert(&score).unwrap();
    assert!(
        ly.contains("\\afterGrace c''4 { d''16 }"),
        "should emit valid \\afterGrace <main> {{ <grace> }}: {}",
        ly
    );
}

#[test]
fn test_emit_coda_segno() {
    use crate::ir::direction::Direction;
    let dir = Direction {
        coda: true,
        ..Direction::default()
    };
    let dir2 = Direction {
        segno: true,
        ..Direction::default()
    };
    let mut measure = Measure::new(1);
    measure.directions.push(dir);
    measure.directions.push(dir2);
    measure.voices.push(Voice {
        number: 1,
        elements: vec![],
    });
    let mut part = Part::new("P1");
    part.measures.push(measure);
    let mut score = Score::new();
    score.children.push(ScoreChild::Part(part));
    let adapter = IrToLyAdapter::new();
    let ly = adapter.convert(&score).unwrap();
    assert!(
        ly.contains("scripts.coda"),
        "should emit coda markup: {}",
        ly
    );
    assert!(
        ly.contains("scripts.segno"),
        "should emit segno markup: {}",
        ly
    );
}

#[test]
fn test_emit_da_capo_dal_segno() {
    use crate::ir::direction::Direction;
    let dir = Direction {
        da_capo: Some("D.C.".to_string()),
        ..Direction::default()
    };
    let dir2 = Direction {
        dal_segno: Some("D.S. al Coda".to_string()),
        ..Direction::default()
    };
    let mut measure = Measure::new(1);
    measure.directions.push(dir);
    measure.directions.push(dir2);
    measure.voices.push(Voice {
        number: 1,
        elements: vec![],
    });
    let mut part = Part::new("P1");
    part.measures.push(measure);
    let mut score = Score::new();
    score.children.push(ScoreChild::Part(part));
    let adapter = IrToLyAdapter::new();
    let ly = adapter.convert(&score).unwrap();
    assert!(ly.contains("\\mark \"D.C.\""), "should emit D.C.: {}", ly);
    assert!(
        ly.contains("\\mark \"D.S. al Coda\""),
        "should emit D.S. al Coda: {}",
        ly
    );
}

#[test]
fn test_emit_partial_anacrusis() {
    let voice = Voice {
        number: 1,
        elements: vec![VoiceElement::Note(Box::new(make_note(
            PitchStep::G,
            4,
            Duration::quarter(),
        )))],
    };
    let mut measure = Measure::new(0);
    measure.voices.push(voice);
    let mut part = Part::new("P1");
    part.measures.push(measure);
    let mut score = Score::new();
    score.metadata.partial_duration = Some(Duration::quarter());
    score.children.push(ScoreChild::Part(part));
    let adapter = IrToLyAdapter::new();
    let ly = adapter.convert(&score).unwrap();
    assert!(
        ly.contains("\\partial 4"),
        "should emit \\partial 4: {}",
        ly
    );
}

#[test]
fn test_emit_paper_block() {
    use crate::ir::score::PageLayout;
    let mut score = make_simple_score();
    score.page_layout = Some(PageLayout {
        page_height: Some(29.7),
        page_width: Some(21.0),
        left_margin: Some(1.5),
        right_margin: None,
        top_margin: None,
        bottom_margin: None,
        system_distance: None,
        top_system_distance: None,
        staff_size: Some(20.0),
    });
    let adapter = IrToLyAdapter::new();
    let ly = adapter.convert(&score).unwrap();
    assert!(
        ly.contains("#(set-global-staff-size 20.0)"),
        "should emit staff size: {}",
        ly
    );
    assert!(ly.contains("\\paper {"), "should emit paper block: {}", ly);
    assert!(
        ly.contains("paper-height = 29.70\\cm"),
        "should emit paper height: {}",
        ly
    );
    assert!(
        ly.contains("paper-width = 21.00\\cm"),
        "should emit paper width: {}",
        ly
    );
    assert!(
        ly.contains("left-margin = 1.50\\cm"),
        "should emit left margin: {}",
        ly
    );
}

#[test]
fn test_emit_harmony_chordnames() {
    use crate::ir::harmony::{ChordPitch, Harmony};
    let mut measure = Measure::new(1);
    measure.attributes = Some(MeasureAttributes {
        time: Some(TimeSignature::default()),
        ..Default::default()
    });
    measure.harmonies.push(Harmony {
        root: ChordPitch {
            step: crate::ir::pitch::PitchStep::C,
            alter: 0.0,
        },
        kind: ChordKind::Major,
        bass: None,
        degrees: vec![],
        offset: Frac::from_integer(0),
        function: None,
    });
    measure.voices.push(Voice {
        number: 1,
        elements: vec![VoiceElement::Note(Box::new(make_note(
            PitchStep::C,
            4,
            Duration::whole(),
        )))],
    });
    let mut part = Part::new("P1");
    part.measures.push(measure);
    let mut score = Score::new();
    score.children.push(ScoreChild::Part(part));
    let adapter = IrToLyAdapter::new();
    let ly = adapter.convert(&score).unwrap();
    assert!(ly.contains("\\chordmode"), "should emit chordmode: {}", ly);
    assert!(
        ly.contains("ChordNames"),
        "should emit ChordNames context: {}",
        ly
    );
    // Written, not played.
    assert!(
        ly.contains(r#"\ChordNames \remove "Note_performer""#),
        "{ly}"
    );
}

#[test]
fn test_emit_harmony_minor_with_bass() {
    use crate::ir::harmony::{ChordPitch, Harmony};
    let mut measure = Measure::new(1);
    measure.attributes = Some(MeasureAttributes {
        time: Some(TimeSignature::default()),
        ..Default::default()
    });
    measure.harmonies.push(Harmony {
        root: ChordPitch {
            step: crate::ir::pitch::PitchStep::D,
            alter: 0.0,
        },
        kind: ChordKind::Minor,
        bass: Some(ChordPitch {
            step: crate::ir::pitch::PitchStep::F,
            alter: 0.0,
        }),
        degrees: vec![],
        offset: Frac::from_integer(0),
        function: None,
    });
    measure.voices.push(Voice {
        number: 1,
        elements: vec![VoiceElement::Note(Box::new(make_note(
            PitchStep::D,
            4,
            Duration::whole(),
        )))],
    });
    let mut part = Part::new("P1");
    part.measures.push(measure);
    let mut score = Score::new();
    score.children.push(ScoreChild::Part(part));
    let adapter = IrToLyAdapter::new();
    let ly = adapter.convert(&score).unwrap();
    assert!(ly.contains("d1:m/f"), "should emit d1:m/f for Dm/F: {}", ly);
}

#[test]
fn test_emit_figured_bass() {
    use crate::ir::harmony::{Figure, FiguredBass};
    let mut measure = Measure::new(1);
    measure.attributes = Some(MeasureAttributes {
        time: Some(TimeSignature::default()),
        ..Default::default()
    });
    measure.figured_bass.push(FiguredBass {
        figures: vec![
            Figure {
                number: Some(6),
                prefix: None,
                suffix: None,
            },
            Figure {
                number: Some(4),
                prefix: None,
                suffix: None,
            },
        ],
        duration: Duration::whole(),
        parentheses: false,
        offset: Frac::from_integer(0),
    });
    measure.voices.push(Voice {
        number: 1,
        elements: vec![VoiceElement::Note(Box::new(make_note(
            PitchStep::C,
            3,
            Duration::whole(),
        )))],
    });
    let mut part = Part::new("P1");
    part.measures.push(measure);
    let mut score = Score::new();
    score.children.push(ScoreChild::Part(part));
    let adapter = IrToLyAdapter::new();
    let ly = adapter.convert(&score).unwrap();
    assert!(
        ly.contains("\\figuremode"),
        "should emit figuremode: {}",
        ly
    );
    assert!(
        ly.contains("FiguredBass"),
        "should emit FiguredBass context: {}",
        ly
    );
    assert!(ly.contains("<6 4>"), "should emit <6 4> figures: {}", ly);
}

#[test]
fn test_emit_harmony_at_its_beat() {
    use crate::ir::harmony::{ChordDegree, ChordPitch, Harmony};
    let chord = |step: PitchStep, kind: ChordKind, degrees, offset| Harmony {
        root: ChordPitch { step, alter: 0.0 },
        kind,
        bass: None,
        degrees,
        offset,
        function: None,
    };
    let mut measure = Measure::new(1);
    measure.attributes = Some(MeasureAttributes {
        time: Some(TimeSignature {
            beats: "3".to_string(),
            beat_type: 4,
            symbol: None,
        }),
        ..Default::default()
    });
    // G7(b9) on beat 2, no chord on beat 3.
    let flat_nine = ChordDegree {
        value: 9,
        alter: -1.0,
        degree_type: DegreeType::Add,
    };
    measure.harmonies.push(chord(
        PitchStep::G,
        ChordKind::Dominant,
        vec![flat_nine],
        Frac::new(1, 4),
    ));
    measure.harmonies.push(chord(
        PitchStep::C,
        ChordKind::NoChord,
        vec![],
        Frac::new(1, 2),
    ));
    measure.voices.push(Voice {
        number: 1,
        elements: vec![VoiceElement::Note(Box::new(make_note(
            PitchStep::G,
            4,
            Duration::dotted(Ratio::new(1, 2), 1),
        )))],
    });
    let mut part = Part::new("P1");
    part.measures.push(measure);
    let mut score = Score::new();
    score.children.push(ScoreChild::Part(part));
    let ly = IrToLyAdapter::new().convert(&score).unwrap();
    assert!(ly.contains("s4 g4:7.9- r4"), "{ly}");
}

#[test]
fn test_helper_figure_to_ly() {
    use crate::ir::harmony::Figure;
    assert_eq!(
        figure_to_ly(&Figure {
            number: Some(6),
            prefix: None,
            suffix: None
        }),
        "6"
    );
    assert_eq!(
        figure_to_ly(&Figure {
            number: Some(6),
            prefix: None,
            suffix: Some(FigureAccidental::Sharp)
        }),
        "6+"
    );
    assert_eq!(
        figure_to_ly(&Figure {
            number: None,
            prefix: None,
            suffix: None
        }),
        "_"
    );
}

/// Tuplet starting on a rest should emit `\tuplet` wrapper (regression).
#[test]
fn test_tuplet_starting_on_rest() {
    use crate::ir::articulation::TupletDisplay;
    // Build a 6/4 sextuplet: rest + 5 notes
    let mut rest = Rest::new(Duration::new(Ratio::new(1, 16)));
    rest.duration.tuplet_actual = 6;
    rest.duration.tuplet_normal = 4;
    rest.tuplet = Some(TupletDisplay {
        tuplet_type: StartStop::Start,
        bracket: true,
        show_number: Some(ShowNumber::Actual),
    });

    let mut elements: Vec<VoiceElement> = vec![VoiceElement::Rest(rest)];
    for i in 0..5u8 {
        let step = match i {
            0 => PitchStep::A,
            1 => PitchStep::B,
            2 => PitchStep::C,
            3 => PitchStep::D,
            _ => PitchStep::E,
        };
        let mut n = Note::new(
            Pitch::new(step, 4 + (i / 3) as i32),
            Duration::new(Ratio::new(1, 16)),
        );
        n.duration.tuplet_actual = 6;
        n.duration.tuplet_normal = 4;
        if i == 4 {
            n.tuplet = Some(TupletDisplay {
                tuplet_type: StartStop::Stop,
                bracket: true,
                show_number: None,
            });
        }
        elements.push(VoiceElement::Note(Box::new(n)));
    }

    let voice = Voice {
        number: 1,
        elements,
    };
    let mut measure = Measure::new(1);
    measure.voices.push(voice);

    let mut part = Part::new("P1");
    part.measures.push(measure);

    let mut score = Score::new();
    score.children.push(ScoreChild::Part(part));
    let adapter = IrToLyAdapter::new();
    let ly = adapter.convert(&score).unwrap();
    assert!(
        ly.contains("\\tuplet 6/4"),
        "tuplet starting on rest should emit \\tuplet 6/4: {}",
        ly
    );
}

/// Wedge directions should attach to the correct note based on offset,
/// not all to the first note (regression).
#[test]
fn test_wedge_position_aware_attachment() {
    use crate::ir::articulation::{DynamicMark, Wedge};
    use crate::ir::direction::Direction;

    // Build 4 quarter-note chords in 4/4 at divisions=4
    let mut elements: Vec<VoiceElement> = Vec::new();
    for _ in 0..4 {
        let n = Note::new(Pitch::new(PitchStep::C, 4), Duration::quarter());
        elements.push(VoiceElement::Note(Box::new(n)));
    }

    let voice = Voice {
        number: 1,
        elements,
    };
    let mut measure = Measure::new(1);
    measure.attributes = Some(MeasureAttributes {
        divisions: 4,
        time: Some(TimeSignature::default()),
        key: Some(KeySignature::default()),
        clefs: std::collections::HashMap::new(),
        staves: None,
        staff_lines: None,
        transpose: None,
    });
    measure.voices.push(voice);

    // Dynamic \p at offset 0 (before note 1)
    measure.directions.push(Direction {
        offset: Frac::from_integer(0),
        dynamic: Some(DynamicMark {
            sign: DynamicType::P,
            placement: Placement::Below,
        }),
        ..Direction::default()
    });
    // Crescendo start at offset 4 (before note 2)
    measure.directions.push(Direction {
        offset: Frac::new(1, 4),
        wedge: Some(Wedge {
            wedge_type: WedgeType::Crescendo,
            placement: Placement::Below,
        }),
        ..Direction::default()
    });
    // Wedge stop at offset 12 (before note 4)
    measure.directions.push(Direction {
        offset: Frac::new(3, 4),
        wedge: Some(Wedge {
            wedge_type: WedgeType::Stop,
            placement: Placement::Below,
        }),
        ..Direction::default()
    });

    let mut part = Part::new("P1");
    part.measures.push(measure);

    let mut score = Score::new();
    score.children.push(ScoreChild::Part(part));
    let adapter = IrToLyAdapter::new();
    let ly = adapter.convert(&score).unwrap();

    // \p should be on first note only, not together with \< or \!
    assert!(
        ly.contains("c'4\\p"),
        "dynamic should be on first note: {}",
        ly
    );
    assert!(
        ly.contains("c'4\\<"),
        "crescendo should be on second note: {}",
        ly
    );
    assert!(
        ly.contains("c'4\\!"),
        "wedge stop should be on fourth note: {}",
        ly
    );
    // Must NOT have all directions on first note
    assert!(
        !ly.contains("\\p\\<"),
        "dynamics and wedge should not all be on same note: {}",
        ly
    );
}

#[test]
fn test_lyrics_emission() {
    // Build a score with lyrics on notes
    let mut n1 = make_note(PitchStep::C, 4, Duration::quarter());
    n1.lyrics.push(LyricSyllable {
        text: "Hel".to_string(),
        syllabic: SyllabicType::Begin,
        number: 1,
        extend: false,
        elision: false,
        name: None,
    });
    let mut n2 = make_note(PitchStep::D, 4, Duration::quarter());
    n2.lyrics.push(LyricSyllable {
        text: "lo".to_string(),
        syllabic: SyllabicType::End,
        number: 1,
        extend: false,
        elision: false,
        name: None,
    });
    let mut n3 = make_note(PitchStep::E, 4, Duration::quarter());
    n3.lyrics.push(LyricSyllable {
        text: "world".to_string(),
        syllabic: SyllabicType::Single,
        number: 1,
        extend: false,
        elision: false,
        name: None,
    });
    let n4 = make_note(PitchStep::F, 4, Duration::quarter());

    let voice = Voice {
        number: 1,
        elements: vec![
            VoiceElement::Note(Box::new(n1)),
            VoiceElement::Note(Box::new(n2)),
            VoiceElement::Note(Box::new(n3)),
            VoiceElement::Note(Box::new(n4)),
        ],
    };
    let mut measure = Measure::new(1);
    measure.attributes = Some(MeasureAttributes {
        time: Some(TimeSignature::default()),
        clefs: {
            let mut m = HashMap::new();
            m.insert(1, Clef::default());
            m
        },
        ..Default::default()
    });
    measure.voices.push(voice);

    let mut part = Part::new("P1");
    part.name = "Soprano".to_string();
    part.measures.push(measure);

    let mut score = Score::new();
    score.children.push(ScoreChild::Part(part));

    let adapter = IrToLyAdapter::new();
    let ly = adapter.convert(&score).unwrap();

    // Should have a lyrics variable with lyricmode
    assert!(
        ly.contains("\\lyricmode"),
        "should contain \\lyricmode: {ly}"
    );
    // Should have syllable with hyphens
    assert!(ly.contains("Hel --"), "should contain 'Hel --': {ly}");
    assert!(ly.contains("lo"), "should contain 'lo': {ly}");
    assert!(ly.contains("world"), "should contain 'world': {ly}");
    // Should have \lyricsto reference
    assert!(ly.contains("\\lyricsto"), "should contain \\lyricsto: {ly}");
    // Should have named Voice
    assert!(
        ly.contains("\\new Voice ="),
        "should contain named Voice: {ly}"
    );
}

#[test]
fn test_cross_staff_voice_not_duplicated() {
    // A single voice whose notes span both staves of a piano part was emitted
    // into *every* staff it touched, doubling every note. Each pitch must
    // appear exactly once.
    let mut hi = make_note(PitchStep::C, 5, Duration::half());
    hi.staff = 1;
    let mut lo = make_note(PitchStep::C, 3, Duration::half());
    lo.staff = 2;

    let mut voice = Voice::new(1);
    voice.elements = vec![
        VoiceElement::Note(Box::new(hi)),
        VoiceElement::Note(Box::new(lo)),
    ];

    let mut measure = Measure::new(1);
    measure.attributes = Some(MeasureAttributes {
        time: Some(TimeSignature::default()),
        clefs: {
            let mut m = HashMap::new();
            m.insert(1, Clef::default());
            m
        },
        staves: Some(2),
        ..Default::default()
    });
    measure.voices.push(voice);

    let mut part = Part::new("P1");
    part.name = "Piano".to_string();
    part.staves = 2;
    part.measures.push(measure);

    let mut score = Score::new();
    score.children.push(ScoreChild::Part(part));

    let ly = IrToLyAdapter::new().convert(&score).unwrap();
    let body = ly.split("\\score").next().unwrap_or(&ly);
    // c''2 (C5) and c2 (C3) must each appear exactly once in the part variables.
    assert_eq!(
        body.matches("c''2").count(),
        1,
        "C5 duplicated across staves:\n{ly}"
    );
    assert_eq!(
        body.matches("c2").count(),
        1,
        "C3 duplicated across staves:\n{ly}"
    );
}

#[test]
fn test_multi_staff_lyrics_are_referenced() {
    // A 2-staff (piano) part with lyrics on staff 1. The lyrics variable was
    // emitted but never referenced in the \score, producing a dead variable
    // and dropped lyrics on compile.
    let mut n1 = make_note(PitchStep::C, 5, Duration::quarter());
    n1.staff = 1;
    n1.lyrics.push(LyricSyllable {
        text: "sing".to_string(),
        syllabic: SyllabicType::Single,
        number: 1,
        extend: false,
        elision: false,
        name: None,
    });
    let mut n2 = make_note(PitchStep::D, 5, Duration::quarter());
    n2.staff = 1;
    n2.lyrics.push(LyricSyllable {
        text: "song".to_string(),
        syllabic: SyllabicType::Single,
        number: 1,
        extend: false,
        elision: false,
        name: None,
    });
    let mut bass = make_note(PitchStep::C, 3, Duration::half());
    bass.staff = 2;

    let mut v1 = Voice::new(1);
    v1.elements = vec![
        VoiceElement::Note(Box::new(n1)),
        VoiceElement::Note(Box::new(n2)),
    ];
    let mut v2 = Voice::new(2);
    v2.elements = vec![VoiceElement::Note(Box::new(bass))];

    let mut measure = Measure::new(1);
    measure.attributes = Some(MeasureAttributes {
        time: Some(TimeSignature::default()),
        clefs: {
            let mut m = HashMap::new();
            m.insert(1, Clef::default());
            m
        },
        staves: Some(2),
        ..Default::default()
    });
    measure.voices.push(v1);
    measure.voices.push(v2);

    let mut part = Part::new("P1");
    part.name = "Piano".to_string();
    part.staves = 2;
    part.measures.push(measure);

    let mut score = Score::new();
    score.children.push(ScoreChild::Part(part));

    let ly = IrToLyAdapter::new().convert(&score).unwrap();
    assert!(ly.contains("\\lyricmode"), "lyrics variable missing:\n{ly}");
    assert!(
        ly.contains("\\lyricsto"),
        "multi-staff lyrics never referenced in \\score:\n{ly}"
    );
    assert!(
        ly.contains("\\new Voice ="),
        "lyric staff voice not named for \\lyricsto:\n{ly}"
    );
}

#[test]
fn test_melisma_emission() {
    // Build a score with melisma notes
    let mut n1 = make_note(PitchStep::C, 4, Duration::quarter());
    n1.lyrics.push(LyricSyllable {
        text: "word".to_string(),
        syllabic: SyllabicType::Single,
        number: 1,
        extend: false,
        elision: false,
        name: None,
    });
    let mut n2 = make_note(PitchStep::D, 4, Duration::quarter());
    n2.in_melisma = true; // melisma
    let mut n3 = make_note(PitchStep::E, 4, Duration::quarter());
    n3.in_melisma = true; // still melisma
    let mut n4 = make_note(PitchStep::F, 4, Duration::quarter());
    n4.lyrics.push(LyricSyllable {
        text: "next".to_string(),
        syllabic: SyllabicType::Single,
        number: 1,
        extend: false,
        elision: false,
        name: None,
    });

    let voice = Voice {
        number: 1,
        elements: vec![
            VoiceElement::Note(Box::new(n1)),
            VoiceElement::Note(Box::new(n2)),
            VoiceElement::Note(Box::new(n3)),
            VoiceElement::Note(Box::new(n4)),
        ],
    };
    let mut measure = Measure::new(1);
    measure.attributes = Some(MeasureAttributes {
        time: Some(TimeSignature::default()),
        clefs: {
            let mut m = HashMap::new();
            m.insert(1, Clef::default());
            m
        },
        ..Default::default()
    });
    measure.voices.push(voice);

    let mut part = Part::new("P1");
    part.measures.push(measure);

    let mut score = Score::new();
    score.children.push(ScoreChild::Part(part));

    let adapter = IrToLyAdapter::new();
    let ly = adapter.convert(&score).unwrap();

    // Should emit \melisma and \melismaEnd
    assert!(ly.contains("\\melisma"), "should contain \\melisma: {ly}");
    assert!(
        ly.contains("\\melismaEnd"),
        "should contain \\melismaEnd: {ly}"
    );
    // Lyrics should only have "word" and "next" (no skips for melisma notes)
    assert!(ly.contains("word"), "should contain 'word': {ly}");
    assert!(ly.contains("next"), "should contain 'next': {ly}");
}

#[test]
fn test_auto_beam_off_emission() {
    // Build a score with no_auto_beam notes
    let mut n1 = make_note(PitchStep::C, 4, Duration::eighth());
    n1.no_auto_beam = true;
    let mut n2 = make_note(PitchStep::D, 4, Duration::eighth());
    n2.no_auto_beam = true;
    let n3 = make_note(PitchStep::E, 4, Duration::eighth()); // autoBeamOn
    let n4 = make_note(PitchStep::F, 4, Duration::eighth());

    let voice = Voice {
        number: 1,
        elements: vec![
            VoiceElement::Note(Box::new(n1)),
            VoiceElement::Note(Box::new(n2)),
            VoiceElement::Note(Box::new(n3)),
            VoiceElement::Note(Box::new(n4)),
        ],
    };
    let mut measure = Measure::new(1);
    measure.attributes = Some(MeasureAttributes {
        time: Some(TimeSignature::default()),
        clefs: {
            let mut m = HashMap::new();
            m.insert(1, Clef::default());
            m
        },
        ..Default::default()
    });
    measure.voices.push(voice);

    let mut part = Part::new("P1");
    part.measures.push(measure);

    let mut score = Score::new();
    score.children.push(ScoreChild::Part(part));

    let adapter = IrToLyAdapter::new();
    let ly = adapter.convert(&score).unwrap();

    // Should emit \autoBeamOff before first no_auto_beam note
    assert!(
        ly.contains("\\autoBeamOff"),
        "should contain \\autoBeamOff: {ly}"
    );
    // Should emit \autoBeamOn when reverting
    assert!(
        ly.contains("\\autoBeamOn"),
        "should contain \\autoBeamOn: {ly}"
    );
}

#[test]
fn test_accidental_display_emission() {
    let mut n1 = make_note(PitchStep::C, 4, Duration::quarter());
    n1.pitch.alter = crate::ir::pitch::Alter::from_integer(1); // C#
    n1.pitch.accidental = crate::ir::pitch::AccidentalDisplay::Forced;
    let mut n2 = make_note(PitchStep::D, 4, Duration::quarter());
    n2.pitch.accidental = crate::ir::pitch::AccidentalDisplay::Cautionary;
    let n3 = make_note(PitchStep::E, 4, Duration::quarter());

    let voice = Voice {
        number: 1,
        elements: vec![
            VoiceElement::Note(Box::new(n1)),
            VoiceElement::Note(Box::new(n2)),
            VoiceElement::Note(Box::new(n3)),
        ],
    };
    let mut measure = Measure::new(1);
    measure.attributes = Some(MeasureAttributes {
        time: Some(TimeSignature::default()),
        clefs: {
            let mut m = HashMap::new();
            m.insert(1, Clef::default());
            m
        },
        ..Default::default()
    });
    measure.voices.push(voice);

    let mut part = Part::new("P1");
    part.measures.push(measure);

    let mut score = Score::new();
    score.children.push(ScoreChild::Part(part));

    let adapter = IrToLyAdapter::new();
    let ly = adapter.convert(&score).unwrap();

    // Default output language is Nederlands, so C# = "cis"
    assert!(
        ly.contains("cis'!"),
        "should emit forced accidental '!' after cis': {ly}"
    );
    assert!(
        ly.contains("d'?"),
        "should emit cautionary accidental '?' after d': {ly}"
    );
}

#[test]
fn test_layout_break_emission() {
    use crate::ir::direction::{Direction, LayoutBreakType};

    let n1 = make_note(PitchStep::C, 4, Duration::whole());
    let voice = Voice {
        number: 1,
        elements: vec![VoiceElement::Note(Box::new(n1))],
    };
    let mut measure = Measure::new(1);
    measure.attributes = Some(MeasureAttributes {
        time: Some(TimeSignature::default()),
        clefs: {
            let mut m = HashMap::new();
            m.insert(1, Clef::default());
            m
        },
        ..Default::default()
    });
    measure.voices.push(voice);
    measure.directions.push(Direction {
        layout_break: Some(LayoutBreakType::System),
        ..Default::default()
    });

    let mut part = Part::new("P1");
    part.measures.push(measure);

    let mut score = Score::new();
    score.children.push(ScoreChild::Part(part));

    let adapter = IrToLyAdapter::new();
    let ly = adapter.convert(&score).unwrap();

    assert!(ly.contains("\\break"), "should emit \\break: {ly}");
}

#[test]
fn test_pedal_emission() {
    use crate::ir::direction::{Direction, PedalEvent};

    let n1 = make_note(PitchStep::C, 4, Duration::quarter());
    let n2 = make_note(PitchStep::D, 4, Duration::quarter());
    let voice = Voice {
        number: 1,
        elements: vec![
            VoiceElement::Note(Box::new(n1)),
            VoiceElement::Note(Box::new(n2)),
        ],
    };
    let mut measure = Measure::new(1);
    measure.attributes = Some(MeasureAttributes {
        time: Some(TimeSignature::default()),
        clefs: {
            let mut m = HashMap::new();
            m.insert(1, Clef::default());
            m
        },
        ..Default::default()
    });
    measure.voices.push(voice);
    measure.directions.push(Direction {
        pedal: Some(PedalEvent {
            pedal_type: PedalType::Start,
            line: false,
        }),
        ..Default::default()
    });
    measure.directions.push(Direction {
        offset: Frac::new(1, 4),
        pedal: Some(PedalEvent {
            pedal_type: PedalType::Stop,
            line: false,
        }),
        ..Default::default()
    });

    let mut part = Part::new("P1");
    part.measures.push(measure);

    let mut score = Score::new();
    score.children.push(ScoreChild::Part(part));

    let adapter = IrToLyAdapter::new();
    let ly = adapter.convert(&score).unwrap();

    assert!(ly.contains("\\sustainOn"), "should emit \\sustainOn: {ly}");
    assert!(
        ly.contains("\\sustainOff"),
        "should emit \\sustainOff: {ly}"
    );
}

#[test]
fn test_ottava_emission() {
    // An 8va starting on c''' with a dynamic and ending before d''': each
    // `\ottava` goes before its note, never glued to a post-event (Guile
    // read `\ottava #1\pp` as the number `1\pp`, PDMX).
    use crate::ir::articulation::DynamicMark;
    use crate::ir::direction::{Direction, OctaveShift};

    let voice = Voice {
        number: 1,
        elements: vec![
            VoiceElement::Note(Box::new(make_note(PitchStep::C, 6, Duration::quarter()))),
            VoiceElement::Note(Box::new(make_note(PitchStep::D, 6, Duration::quarter()))),
        ],
    };
    let mut measure = Measure::new(1);
    measure.attributes = Some(MeasureAttributes {
        time: Some(TimeSignature::default()),
        clefs: {
            let mut m = HashMap::new();
            m.insert(1, Clef::default());
            m
        },
        ..Default::default()
    });
    measure.voices.push(voice);
    measure.directions.push(Direction {
        octave_shift: Some(OctaveShift {
            shift_type: OctaveShiftType::Up,
            size: 8,
        }),
        dynamic: Some(DynamicMark {
            sign: DynamicType::Pp,
            placement: Placement::Below,
        }),
        ..Default::default()
    });
    measure.directions.push(Direction {
        offset: Frac::new(1, 4),
        octave_shift: Some(OctaveShift {
            shift_type: OctaveShiftType::Stop,
            size: 8,
        }),
        ..Default::default()
    });

    let mut part = Part::new("P1");
    part.measures.push(measure);

    let mut score = Score::new();
    score.children.push(ScoreChild::Part(part));

    let adapter = IrToLyAdapter::new();
    let ly = adapter.convert(&score).unwrap();

    assert!(
        ly.contains("\\ottava #1 c'''4\\pp \\ottava #0 d'''4"),
        "{ly}"
    );
    assert!(
        crate::adapters::ly_to_ir::check(&ly, false).is_empty(),
        "{ly}"
    );
}

#[test]
fn test_tremolo_emission() {
    let mut n1 = make_note(PitchStep::C, 4, Duration::quarter());
    n1.tremolo_marks = 3;
    n1.ornaments.push(crate::ir::articulation::Ornament {
        name: OrnamentType::Tremolo,
        placement: Default::default(),
    });

    let voice = Voice {
        number: 1,
        elements: vec![VoiceElement::Note(Box::new(n1))],
    };
    let mut measure = Measure::new(1);
    measure.attributes = Some(MeasureAttributes {
        time: Some(TimeSignature::default()),
        clefs: {
            let mut m = HashMap::new();
            m.insert(1, Clef::default());
            m
        },
        ..Default::default()
    });
    measure.voices.push(voice);

    let mut part = Part::new("P1");
    part.measures.push(measure);

    let mut score = Score::new();
    score.children.push(ScoreChild::Part(part));

    let adapter = IrToLyAdapter::new();
    let ly = adapter.convert(&score).unwrap();

    assert!(
        ly.contains(":32"),
        "should emit :32 for 3 tremolo marks on quarter note: {ly}"
    );
}

/// Regression (review R1): `\repeat volta … \alternative` must survive the
/// Score round-trip. Previously the backward repeat landed on an extra empty
/// measure and the emitter left `\alternative {` unbalanced — the re-parsed
/// score silently lost almost all content (repeats.ly: 2030 → 0 notes).
#[cfg(test)]
mod repeat_alternative_roundtrip {
    use crate::adapters::ly_to_ir::LyToIrAdapter;
    use crate::adapters::{FromIrAdapter, ToIrAdapter};
    use crate::ir::direction::RepeatDirection;
    use crate::ir::note::VoiceElement;
    use crate::ir::Score;

    const SRC: &str = r#"\score { \new Staff {
        \repeat volta 2 { c'1 d'1 } \alternative { { e'1 } { f'1 } } g'1
    } }"#;

    fn note_count(score: &Score) -> usize {
        score
            .parts()
            .iter()
            .flat_map(|p| &p.measures)
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter(|e| matches!(e, VoiceElement::Note(_)))
            .count()
    }

    #[test]
    fn backward_repeat_sits_on_first_alternative_not_on_extra_measure() {
        let score = LyToIrAdapter::new().convert_str(SRC).unwrap();
        let measures = &score.parts()[0].measures;
        // c d | e(alt1) | f(alt2) | g — no extra empty measure
        assert_eq!(measures.len(), 5, "no empty backward-repeat measure");
        let alt1 = &measures[2];
        let bl = alt1.right_barline.as_ref().expect("alt1 right barline");
        assert_eq!(bl.ending_number, Some(1));
        assert_eq!(
            bl.repeat_direction,
            Some(RepeatDirection::Backward),
            "backward repeat belongs at the end of ending 1"
        );
        let alt2 = &measures[3];
        let bl2 = alt2.right_barline.as_ref().expect("alt2 right barline");
        assert!(
            bl2.repeat_direction.is_none(),
            "no backward repeat on the last ending"
        );
    }

    #[test]
    fn score_emit_reparse_preserves_notes() {
        let score = LyToIrAdapter::new().convert_str(SRC).unwrap();
        let ly = super::IrToLyAdapter::new().convert(&score).unwrap();
        assert_eq!(
            ly.matches("\\repeat volta").count(),
            1,
            "exactly one repeat opener in:\n{ly}"
        );
        assert_eq!(
            ly.matches('{').count(),
            ly.matches('}').count(),
            "unbalanced braces in:\n{ly}"
        );
        let re = LyToIrAdapter::new().convert_str(&ly).unwrap();
        assert_eq!(note_count(&re), note_count(&score), "notes lost in:\n{ly}");
        // Between the alternatives anything — a bar check, a break, a key —
        // would be one more (LilyPond junks the extra ones).
        let src = r#"\score { \new Staff {
            \repeat volta 2 { c'1 d'1 } \alternative { { e'1 } { \break \key g \major f'1 } } g'1
        } }"#;
        let with_break = super::IrToLyAdapter::new()
            .convert(&LyToIrAdapter::new().convert_str(src).unwrap())
            .unwrap();
        assert!(with_break.contains("\\break"), "{with_break}");
        for ly in [ly, with_break] {
            let alts = &ly[ly.find("\\alternative {").unwrap() + 14..];
            let mut depth = 1;
            for line in alts.lines().map(str::trim).filter(|l| !l.is_empty()) {
                assert!(
                    depth != 1 || line.starts_with(['{', '}']),
                    "{line} between alternatives:\n{ly}"
                );
                depth += line.matches('{').count() as i32 - line.matches('}').count() as i32;
                if depth == 0 {
                    break;
                }
            }
        }
    }

    /// Foreign MusicXML shape (acid test 45b): the repeat starts at score
    /// start with no forward barline; ending 1 carries the backward repeat.
    #[test]
    fn repeat_from_score_start_emits_balanced_ly() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/xml/45b-RepeatWithAlternatives.xml"
        );
        let score = crate::adapters::mxml_to_ir::MxmlToIrAdapter::new()
            .convert_file(std::path::Path::new(path))
            .unwrap();
        let ly = super::IrToLyAdapter::new().convert(&score).unwrap();
        let re = LyToIrAdapter::new().convert_str(&ly).unwrap();
        assert_eq!(note_count(&re), note_count(&score), "notes lost in:\n{ly}");
    }
}

/// Regression (review R7): a `<words>` text containing quotes previously
/// emitted an unterminated LilyPond string, silently emptying the score on
/// re-parse (acid test 31a lost 57/57 notes).
#[test]
fn direction_text_quotes_are_escaped() {
    use crate::adapters::ly_to_ir::LyToIrAdapter;
    use crate::adapters::{FromIrAdapter, ToIrAdapter};
    use crate::ir::direction::{Direction, TextDirection};

    let mut score = LyToIrAdapter::new()
        .convert_str(r#"\score { \new Staff { c'1 d'1 } }"#)
        .unwrap();
    score.parts_mut()[0].measures[0].directions.push(Direction {
        text: Some(TextDirection {
            text: "say \"words\"".to_string(),
            placement: crate::ir::articulation::Placement::Above,
            font_style: None,
            font_weight: None,
        }),
        ..Direction::default()
    });
    let ly = IrToLyAdapter::new().convert(&score).unwrap();
    let re = LyToIrAdapter::new().convert_str(&ly).unwrap();
    let notes: usize = re
        .parts()
        .iter()
        .flat_map(|p| &p.measures)
        .flat_map(|m| &m.voices)
        .map(|v| v.elements.len())
        .sum();
    assert_eq!(notes, 2, "quoted words must not truncate the score:\n{ly}");
}

#[test]
fn fingerings_that_are_no_number_are_written_with_finger() {
    // PDMX's fingerings: after a bare `-`, LilyPond read `+3` as `-+` and a
    // 3, `R` as a rest, `1/2` as a fraction, `#1` as Scheme, `3 5` as a
    // fingering and a duration; an empty one left a lone `-`.
    use crate::adapters::mxml_to_ir::MxmlToIrAdapter;
    let fingerings = ["3", "+3", "1/2", "R", "#1", "", "3 5", "L.H"];
    let notes: String = fingerings
        .iter()
        .map(|f| {
            format!(
                "<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration>\
                 <type>quarter</type><notations><technical><fingering>{f}</fingering>\
                 </technical></notations></note>"
            )
        })
        .collect();
    let xml = format!(
        "<score-partwise version=\"3.1\"><part-list><score-part id=\"P1\">\
         <part-name>P</part-name></score-part></part-list><part id=\"P1\">\
         <measure number=\"1\"><attributes><divisions>1</divisions><time><beats>8</beats>\
         <beat-type>4</beat-type></time></attributes>{notes}</measure></part></score-partwise>"
    );
    let score = MxmlToIrAdapter::new()
        .convert_bytes(xml.as_bytes())
        .expect("reads");
    let ly = IrToLyAdapter::new().convert(&score).unwrap();
    for written in [
        "c'4-3 ",
        r#"c'4-\finger "+3""#,
        r#"c'4-\finger "1/2""#,
        r#"c'4-\finger "R""#,
        r##"c'4-\finger "#1""##,
        r#"c'4-\finger "3 5""#,
        r#"c'4-\finger "L.H""#,
    ] {
        assert!(ly.contains(written), "{written}: {ly}");
    }
    assert!(!ly.contains("c'4- "), "{ly}");
    assert!(
        crate::adapters::ly_to_ir::check(&ly, false).is_empty(),
        "{ly}"
    );
}

#[test]
fn lyrics_starting_with_a_dot_or_holding_a_backquote_are_quoted() {
    // LilyPond 2.26 rejects a word starting with `.`; lytk's parser one with
    // a backquote (PDMX's `` ` ter`` and ``vend` ``), and one starting with
    // `(` after the verse's `##t`.
    use super::lyrics::escape_lyric_text;
    for (text, written) in [
        (".", "\".\""),
        ("...", "\"...\""),
        (".a", "\".a\""),
        ("`", "\"`\""),
        ("vend`", "\"vend`\""),
        ("(Tag)", "\"(Tag)\""),
        ("We(She)", "\"We(She)\""),
        ("simplifiés)", "\"simplifiés)\""),
        ("a.", "a."),
        ("Sün", "Sün"),
    ] {
        assert_eq!(escape_lyric_text(text), written);
    }
}

#[test]
fn lyrics_lilypond_would_misread_are_quoted() {
    use crate::adapters::ly_to_ir::LyToIrAdapter;
    use crate::adapters::ToIrAdapter;
    let src = r#"\score { << \new Voice = "v" { c'4 d' e' f' } \new Lyrics \lyricsto "v" { \set stanza = "1." "0/0/1" "2nd" "{x}" la } >> }"#;
    let sung = |ly: &str| -> Vec<String> {
        let score = LyToIrAdapter::new().convert_str(ly).unwrap();
        score.parts()[0].measures[0].voices[0]
            .elements
            .iter()
            .filter_map(|e| match e {
                VoiceElement::Note(n) => n.lyrics.first().map(|l| l.text.clone()),
                _ => None,
            })
            .collect()
    };
    let want = ["0/0/1", "2nd", "{x}", "la"];
    assert_eq!(sung(src), want);
    let ly = IrToLyAdapter::new()
        .convert(&LyToIrAdapter::new().convert_str(src).unwrap())
        .unwrap();
    assert!(ly.contains(r#""0/0/1" "2nd" "{x}" la"#), "{ly}");
    assert_eq!(sung(&ly), want);
}

#[test]
fn graces_ending_a_bar_lead_into_the_next() {
    // 24a: bar 2 ends with a grace e'' and bar 3 opens with another before
    // its chord. A bar check between two grace groups aborts LilyPond.
    use crate::adapters::mxml_to_ir::MxmlToIrAdapter;
    use crate::adapters::ToIrAdapter;
    let xml = std::fs::read_to_string("tests/fixtures/xml/24a-GraceNotes.xml").unwrap();
    let score = MxmlToIrAdapter::new().convert_str(&xml).unwrap();
    let ly = IrToLyAdapter::new().convert(&score).unwrap();
    assert!(
        ly.contains("| % 2\n  \\grace { e''16 e''16 } <f' c''>4"),
        "{ly}"
    );
}

#[test]
fn a_one_element_tuplet_closes_before_the_next_note() {
    use crate::adapters::ly_to_ir::LyToIrAdapter;
    use crate::adapters::ToIrAdapter;
    let score = LyToIrAdapter::new()
        .convert_str(r"{ \time 3/4 \tuplet 4/2 { r1 } a'4 }")
        .unwrap();
    let ly = IrToLyAdapter::new().convert(&score).unwrap();
    assert!(ly.contains(r"\tuplet 4/2 { r1 } a'4"), "{ly}");
}

#[test]
fn marks_from_a_dynamics_staff_land_on_their_notes() {
    // Read from LilyPond, a mark knows its place only exactly (offset_frac):
    // a hairpin from beat 1 to beat 3 was written `\<\!` on beat 1.
    use crate::adapters::ly_to_ir::LyToIrAdapter;
    use crate::adapters::ToIrAdapter;
    let src = r"\score { << \new Staff { c'4 d'4 e'4 f'4 } \new Dynamics { s4\< s4 s4\! s4 } >> }";
    let ly = IrToLyAdapter::new()
        .convert(&LyToIrAdapter::new().convert_str(src).unwrap())
        .unwrap();
    let body: String = ly.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(body.contains(r"c'4\<"), "{ly}");
    assert!(body.contains(r"e'4\!"), "{ly}");
    assert!(!body.contains(r"\<\!"), "{ly}");
}

/// A part in 4/4 of bars, each bar its voices: (voice, staff, the notes'
/// lengths in quarters).
fn part_of_bars(bars: &[&[(u8, u8, &[i64])]]) -> Part {
    let mut part = Part::new("P1");
    for (i, voices) in bars.iter().enumerate() {
        let mut measure = Measure::new(i as u32 + 1);
        if i == 0 {
            measure.attributes = Some(MeasureAttributes {
                time: Some(TimeSignature::default()), // 4/4
                ..Default::default()
            });
        }
        for &(number, staff, lengths) in *voices {
            let elements = lengths
                .iter()
                .map(|&q| {
                    let mut note = make_note(PitchStep::C, 4, Duration::new(Frac::new(q, 4)));
                    note.voice = number;
                    note.staff = staff;
                    VoiceElement::Note(Box::new(note))
                })
                .collect();
            measure.voices.push(Voice { number, elements });
        }
        part.measures.push(measure);
    }
    part
}

/// The LilyPond of a part, as one line of single-spaced words.
fn ly_words(part: Part) -> String {
    let mut score = Score::new();
    score.children.push(ScoreChild::Part(part));
    let ly = IrToLyAdapter::new().convert(&score).unwrap();
    ly.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn a_bar_that_is_not_as_long_as_its_meter_says_how_long_it_is() {
    // An unmarked pickup, a bar split around a repeat, MuseScore's bars of
    // their own length: written with the bar check alone, the check failed
    // (in 47% of a sample of PDMX's scores) and, after a pickup, every bar
    // line came out of place. A full bar says nothing.
    let ly = ly_words(part_of_bars(&[
        &[(1, 1, &[1])],
        &[(1, 1, &[4])],
        &[(1, 1, &[2, 1])],
        &[(1, 1, &[1])],
        &[(1, 1, &[4, 1])],
    ]));
    assert!(
        ly.contains(
            "\\time 4/4 \\partial 4 c'4 | % 1 c'1 | % 2 \\partial 2. c'2 c'4 | % 3 \
             \\partial 4 c'4 | % 4 \\partial 4*5 c'1 c'4 | % 5"
        ),
        "{ly}"
    );

    // Without a time signature the meter is LilyPond's own 4/4.
    let mut part = part_of_bars(&[&[(1, 1, &[4])], &[(1, 1, &[2])]]);
    part.measures[0].attributes = None;
    let ly = ly_words(part);
    assert!(ly.contains("c'1 | % 1 \\partial 2 c'2 | % 2"), "{ly}");
}

#[test]
fn the_opening_pickup_is_written_once() {
    let mut score = Score::new();
    score.metadata.partial_duration = Some(Duration::quarter());
    score.children.push(ScoreChild::Part(part_of_bars(&[
        &[(1, 1, &[1])],
        &[(1, 1, &[4])],
    ])));
    let ly = IrToLyAdapter::new().convert(&score).unwrap();
    assert_eq!(ly.matches("\\partial").count(), 1, "{ly}");
}

#[test]
fn a_staff_silent_in_a_bar_skips_it() {
    // A piano's left hand with nothing in a bar (no voice of its staff), or
    // with a voice that stops early: its next bar came that much early.
    let mut part = part_of_bars(&[
        &[(1, 1, &[4]), (5, 2, &[4])],
        &[(1, 1, &[4])],
        &[(1, 1, &[4]), (5, 2, &[2])],
        &[(1, 1, &[4]), (5, 2, &[4])],
    ]);
    part.staves = 2;
    let ly = ly_words(part);
    let lower = &ly[ly.find("StaffII = {").expect("a second staff")..];
    assert!(
        lower.contains("c'1 | % 1 s1 | % 2 c'2 s2 | % 3 c'1 | % 4"),
        "{lower}"
    );
}

#[test]
fn the_meter_is_the_scores() {
    // LilyPond keeps time for the whole score: a `\time` in one part is
    // the meter of the parts that have none (MuseScore may write it in the
    // first part only), and their bars of that length say nothing.
    let mut upper = part_of_bars(&[&[(1, 1, &[3])], &[(1, 1, &[3])]]);
    let time = upper.measures[0].attributes.as_mut().unwrap();
    time.time = Some(TimeSignature {
        beats: "3".to_string(),
        ..Default::default()
    });
    let mut lower = part_of_bars(&[&[(1, 1, &[3])], &[(1, 1, &[2])]]);
    lower.part_id = "P2".to_string();
    lower.measures[0].attributes = None;
    let mut score = Score::new();
    score.children.push(ScoreChild::Part(upper));
    score.children.push(ScoreChild::Part(lower));
    let ly = IrToLyAdapter::new().convert(&score).unwrap();
    let ly = ly.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        ly.contains("\\time 3/4 c'1*3/4 | % 1 c'1*3/4 | % 2 }"),
        "{ly}"
    );
    assert!(
        ly.contains("{ c'1*3/4 | % 1 \\partial 2 c'2 | % 2 }"),
        "{ly}"
    );
}

#[test]
fn a_voice_crossing_staves_stays_on_its_own() {
    // This writer writes no `\change Staff`: a voice that spends most of a
    // bar on the other staff is written on its own, where LilyPond plays its
    // dynamics, not moved there for the bar.
    let src = r#"\score { \new PianoStaff <<
        \new Staff = "upper" { e''1 | \change Staff = "lower" c4 d e \change Staff = "upper" f''4 | }
        \new Staff = "lower" { \clef bass g,1 | a,1 | } >> }"#;
    use crate::adapters::ToIrAdapter;
    let score = crate::adapters::ly_to_ir::LyToIrAdapter::new()
        .convert_str(src)
        .expect("reads");
    let ly = IrToLyAdapter::new().convert(&score).unwrap();
    let lower = &ly[ly.find("StaffII = {").expect("a second staff")..];
    let upper = &ly[..ly.find("StaffII = {").unwrap()];
    assert!(upper.contains("c4 d4 e4 f''4"), "{ly}");
    assert!(!lower.contains("c4"), "{ly}");
}

#[test]
fn a_tie_over_a_staff_change_is_written_on_one_staff() {
    // LilyPond ties no note to another staff's: the bar stays where the tie
    // began, whatever staff the rest of it is on.
    let src = r#"\score { \new PianoStaff <<
        \new Staff = "upper" { e''1 | e''1 | e''1 | }
        \new Staff = "lower" { \clef bass a1 ~ | a4 \change Staff = "upper" c'2. | d'1 | } >> }"#;
    use crate::adapters::ToIrAdapter;
    let score = crate::adapters::ly_to_ir::LyToIrAdapter::new()
        .convert_str(src)
        .expect("reads");
    let ly = IrToLyAdapter::new().convert(&score).unwrap();
    let (upper, lower) = ly.split_at(ly.find("StaffII = {").expect("a second staff"));
    assert!(lower.contains("a1~") && lower.contains("a4 c'2."), "{ly}");
    assert!(upper.contains("d'1") && !upper.contains("a4"), "{ly}");
}
