#[cfg(test)]
#[allow(clippy::module_inception)]
mod tests {
    use num::rational::Ratio;

    use crate::adapters::ly_to_ir::LyToIrAdapter;
    use crate::adapters::ToIrAdapter;
    use crate::ir::articulation::{StartStop, SyllabicType};
    use crate::ir::direction::BarlineType;
    use crate::ir::duration::Frac;
    use crate::ir::language::{PitchLanguage, PitchMode};
    use crate::ir::measure::ClefSign;
    use crate::ir::note::{ArpeggioType, Chord, Note, VoiceElement};
    use crate::ir::pitch::PitchStep;

    #[test]
    fn variable_used_inside_relative_is_relative() {
        // LilyPond makes a variable's pitches relative where it is used:
        // `\relative c'' { \motif }` with `motif = { c4 e g c }` sounds
        // C5 E5 G5 C6 (chopin_n's cadenza is written this way).
        let src = "motif = { c4 e g c }\n\\relative c'' { \\motif d }";
        let score = LyToIrAdapter::new().convert_str(src).unwrap();
        let midis: Vec<i32> = score.parts()[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(n.pitch.midi_number()),
                _ => None,
            })
            .collect();
        assert_eq!(midis, vec![72, 76, 79, 84, 86]);
    }

    #[test]
    fn chord_tie_ties_every_note() {
        // `<d' fis'>2~ <d' fis'>2`: LilyPond ties both notes, not just the first.
        let score = LyToIrAdapter::new()
            .convert_str(r#"{ <d' fis'>2~ <d' fis'>2 }"#)
            .unwrap();
        let chords: Vec<&crate::ir::note::Chord> = score.parts()[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Chord(c) => Some(c),
                _ => None,
            })
            .collect();
        assert_eq!(chords.len(), 2);
        let tied = |c: &crate::ir::note::Chord, t: StartStop| {
            c.notes
                .iter()
                .all(|n| n.ties.iter().any(|x| x.tie_type == t))
        };
        assert!(tied(chords[0], StartStop::Start), "{:?}", chords[0]);
        assert!(tied(chords[1], StartStop::Stop), "{:?}", chords[1]);
    }

    #[test]
    fn test_parse_simple_melody() {
        let adapter = LyToIrAdapter::new();
        let score = adapter.convert_str(r#"{ c'4 d' e' f' }"#).unwrap();

        let parts = score.parts();
        assert!(!parts.is_empty());
        let part = &parts[0];
        assert!(!part.measures.is_empty());

        // Should have 4 notes
        let notes: Vec<&Note> = part
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(n.as_ref()),
                _ => None,
            })
            .collect();
        assert_eq!(notes.len(), 4);
        assert_eq!(notes[0].pitch.step, PitchStep::C);
        assert_eq!(notes[0].pitch.octave, 4);
        assert_eq!(notes[1].pitch.step, PitchStep::D);
        assert_eq!(notes[2].pitch.step, PitchStep::E);
        assert_eq!(notes[3].pitch.step, PitchStep::F);
    }

    #[test]
    fn test_parse_with_key_time_clef() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(
                r#"\score {
  \new Staff {
    \key g \major
    \time 3/4
    \clef treble
    c'4 d' e' |
  }
}"#,
            )
            .unwrap();

        let parts = score.parts();
        assert!(!parts.is_empty());
        let part = &parts[0];
        let measure = &part.measures[0];

        // Check attributes
        let attrs = measure.attributes.as_ref().unwrap();
        assert_eq!(attrs.key.as_ref().unwrap().fifths, 1); // G major = 1 sharp
        assert_eq!(attrs.time.as_ref().unwrap().beats, "3");
        assert_eq!(attrs.time.as_ref().unwrap().beat_type, 4);
        assert!(attrs.clefs.contains_key(&1));
        assert_eq!(attrs.clefs[&1].sign, ClefSign::G);
    }

    #[test]
    fn test_parse_relative_pitch() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(
                r#"\score {
  \new Staff \relative c' {
    c4 d e f |
    g a b c |
  }
}"#,
            )
            .unwrap();

        let parts = score.parts();
        let part = &parts[0];
        let notes: Vec<&Note> = part
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(n.as_ref()),
                _ => None,
            })
            .collect();

        // In relative mode starting from c': c d e f g a b c
        // c=4, d=4, e=4, f=4, g=4, a=4, b=4, c=5
        assert!(notes.len() >= 8, "Expected 8 notes, got {}", notes.len());
        assert_eq!(notes[0].pitch.step, PitchStep::C);
        assert_eq!(notes[0].pitch.octave, 4);
        assert_eq!(notes[4].pitch.step, PitchStep::G);
        assert_eq!(notes[4].pitch.octave, 4);
        assert_eq!(notes[7].pitch.step, PitchStep::C);
        assert_eq!(notes[7].pitch.octave, 5);
    }

    #[test]
    fn test_parse_rests_and_spacers() {
        let adapter = LyToIrAdapter::new();
        let score = adapter.convert_str(r#"{ r4 R1 s2 }"#).unwrap();

        let parts = score.parts();
        let part = &parts[0];
        let elems: Vec<&VoiceElement> = part
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .collect();

        assert_eq!(elems.len(), 3);
        match &elems[0] {
            VoiceElement::Rest(r) => {
                assert!(!r.is_measure_rest);
                assert!(!r.is_spacer);
            }
            _ => panic!("expected Rest"),
        }
        match &elems[1] {
            VoiceElement::Rest(r) => assert!(r.is_measure_rest),
            _ => panic!("expected measure Rest"),
        }
        match &elems[2] {
            VoiceElement::Rest(r) => assert!(r.is_spacer),
            _ => panic!("expected spacer Rest"),
        }
    }

    #[test]
    fn test_parse_chord() {
        let adapter = LyToIrAdapter::new();
        let score = adapter.convert_str(r#"{ <c' e' g'>4 }"#).unwrap();

        let parts = score.parts();
        let part = &parts[0];
        let elems: Vec<&VoiceElement> = part
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .collect();

        assert_eq!(elems.len(), 1);
        match &elems[0] {
            VoiceElement::Chord(c) => {
                assert_eq!(c.notes.len(), 3);
                assert_eq!(c.notes[0].pitch.step, PitchStep::C);
                assert_eq!(c.notes[1].pitch.step, PitchStep::E);
                assert_eq!(c.notes[2].pitch.step, PitchStep::G);
            }
            _ => panic!("expected Chord"),
        }
    }

    #[test]
    fn test_parse_header() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(
                r#"\header {
  title = "My Piece"
  composer = "J. S. Bach"
}
{ c'4 }"#,
            )
            .unwrap();

        assert_eq!(score.metadata.title.as_deref(), Some("My Piece"));
        assert_eq!(score.metadata.composer.as_deref(), Some("J. S. Bach"));
    }

    #[test]
    fn test_parse_dynamics_and_ties() {
        let adapter = LyToIrAdapter::new();
        let mut score = adapter.convert_str(r#"{ c'4\f~ c' d'\< e'\! }"#).unwrap();
        // Each note's marks back on it.
        crate::ir::marks::sink(&mut score);

        let parts = score.parts();
        let notes: Vec<&Note> = parts[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(n.as_ref()),
                _ => None,
            })
            .collect();

        assert_eq!(notes.len(), 4);
        // c' has \f dynamic
        assert!(!notes[0].dynamics.is_empty());
        assert_eq!(notes[0].dynamics[0].sign.as_str(), "f");
        // c' has tie
        assert!(!notes[0].ties.is_empty());
        // e' has \! (wedge stop)
        assert!(!notes[3].wedges.is_empty());
        assert_eq!(notes[3].wedges[0].wedge_type.as_str(), "stop");
    }

    #[test]
    fn test_parse_language_english() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(
                r#"\language "english"
{ cs'4 ef' fs' bf' }"#,
            )
            .unwrap();

        let notes: Vec<&Note> = score.parts()[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(n.as_ref()),
                _ => None,
            })
            .collect();

        assert_eq!(notes.len(), 4);
        // cs = C#
        assert_eq!(notes[0].pitch.step, PitchStep::C);
        assert_eq!(notes[0].pitch.alter, Ratio::new(1, 1));
        // ef = Eb
        assert_eq!(notes[1].pitch.step, PitchStep::E);
        assert_eq!(notes[1].pitch.alter, Ratio::new(-1, 1));
    }

    #[test]
    fn test_parse_grace_note() {
        let adapter = LyToIrAdapter::new();
        let score = adapter.convert_str(r#"{ \grace { e'16 } c'4 }"#).unwrap();

        let elems: Vec<&VoiceElement> = score.parts()[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .collect();

        assert!(elems.len() >= 2);
        match &elems[0] {
            VoiceElement::Note(n) => {
                assert!(n.is_grace);
                assert_eq!(n.pitch.step, PitchStep::E);
            }
            _ => panic!("expected grace Note"),
        }
        match &elems[1] {
            VoiceElement::Note(n) => {
                assert!(!n.is_grace);
                assert_eq!(n.pitch.step, PitchStep::C);
            }
            _ => panic!("expected non-grace Note"),
        }
    }

    #[test]
    fn test_parse_fixture_file() {
        let path = std::path::Path::new("tests/fixtures/ly/rest-dynamic.ly");
        if !path.exists() {
            return;
        }
        let adapter = LyToIrAdapter::new();
        let score = adapter.convert_file(path).unwrap();

        let parts = score.parts();
        assert!(!parts.is_empty());
        let part = &parts[0];
        assert!(!part.measures.is_empty());
    }

    #[test]
    fn test_parse_bar_checks_create_measures() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(r#"{ c'4 d' e' f' | g' a' b' c'' | }"#)
            .unwrap();

        let part = &score.parts()[0];
        // Should have at least 2 measures from bar checks
        assert!(
            part.measures.len() >= 2,
            "Expected >= 2 measures, got {}",
            part.measures.len()
        );
    }

    #[test]
    fn test_parse_variable_definition_and_reference() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(
                r#"
melody = { c'4 d' e' f' }

\score {
  \new Staff \melody
}
"#,
            )
            .unwrap();

        let parts = score.parts();
        assert!(!parts.is_empty(), "Should have at least one part");
        let part = &parts[0];

        let notes: Vec<&Note> = part
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(n.as_ref()),
                _ => None,
            })
            .collect();
        assert_eq!(
            notes.len(),
            4,
            "Variable \\melody should resolve to 4 notes"
        );
        assert_eq!(notes[0].pitch.step, PitchStep::C);
        assert_eq!(notes[3].pitch.step, PitchStep::F);
    }

    #[test]
    fn test_parse_multiple_variable_references() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(
                r#"
partA = { c'4 d' e' f' }
partB = { g'4 a' b' c'' }

\score {
  <<
    \new Staff \partA
    \new Staff \partB
  >>
}
"#,
            )
            .unwrap();

        let parts = score.parts();
        assert_eq!(parts.len(), 2, "Should have two parts from two \\new Staff");

        let notes_a: Vec<&Note> = parts[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(n.as_ref()),
                _ => None,
            })
            .collect();
        assert_eq!(notes_a.len(), 4);
        assert_eq!(notes_a[0].pitch.step, PitchStep::C);

        let notes_b: Vec<&Note> = parts[1]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(n.as_ref()),
                _ => None,
            })
            .collect();
        assert_eq!(notes_b.len(), 4);
        assert_eq!(notes_b[0].pitch.step, PitchStep::G);
    }

    #[test]
    fn test_pitch_mode_preserved_in_metadata() {
        let adapter = LyToIrAdapter::new();
        let score = adapter.convert_str(r#"\relative c' { c4 d e f }"#).unwrap();

        assert_eq!(
            score.metadata.pitch_mode,
            PitchMode::Relative,
            "PitchMode should be Relative when \\relative is used"
        );
    }

    #[test]
    fn test_pitch_language_preserved_in_metadata() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(r#"\language "english" { cs'4 df' ef' fs' }"#)
            .unwrap();

        assert_eq!(
            score.metadata.pitch_language,
            Some(PitchLanguage::English),
            "PitchLanguage should be English"
        );
    }

    #[test]
    fn test_parse_alphabetic_var_names() {
        let input = r#"pA = { c'4 d' e' f' }
pB = { g4 a b c' }
\score {
  <<
    \new Staff \pA
    \new Staff \pB
  >>
  \layout {}
}
"#;
        let adapter = LyToIrAdapter::new();
        let score = adapter.convert_str(input).unwrap();
        assert_eq!(
            score.parts().len(),
            2,
            "Expected 2 parts from 2 variable references in score block"
        );
    }

    #[test]
    fn test_parse_acciaccatura() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(r#"{ \acciaccatura { e'16 } c'4 }"#)
            .unwrap();

        let elems: Vec<&VoiceElement> = score.parts()[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .collect();

        assert!(elems.len() >= 2);
        match &elems[0] {
            VoiceElement::Note(n) => {
                assert!(n.is_grace);
                assert!(n.grace_slash, "acciaccatura should set grace_slash=true");
            }
            _ => panic!("expected grace Note"),
        }
    }

    #[test]
    fn test_parse_grace_not_slash() {
        let adapter = LyToIrAdapter::new();
        let score = adapter.convert_str(r#"{ \grace { d'16 } c'4 }"#).unwrap();

        let elems: Vec<&VoiceElement> = score.parts()[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .collect();

        match &elems[0] {
            VoiceElement::Note(n) => {
                assert!(n.is_grace);
                assert!(!n.grace_slash, "\\grace should set grace_slash=false");
            }
            _ => panic!("expected grace Note"),
        }
    }

    #[test]
    fn test_parse_tuplet() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(r#"{ \tuplet 3/2 { c'4 d' e' } }"#)
            .unwrap();

        let elems: Vec<&VoiceElement> = score.parts()[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .collect();

        assert_eq!(elems.len(), 3, "tuplet should produce 3 elements");
        for elem in &elems {
            match elem {
                VoiceElement::Note(n) => {
                    assert_eq!(n.duration.tuplet_actual, 3);
                    assert_eq!(n.duration.tuplet_normal, 2);
                }
                _ => panic!("expected Note in tuplet"),
            }
        }
        // First element should have TupletDisplay::Start
        if let VoiceElement::Note(n) = &elems[0] {
            let td = n
                .tuplet
                .as_ref()
                .expect("first note should have tuplet display");
            assert_eq!(td.tuplet_type, StartStop::Start);
        }
        // Last element should have TupletDisplay::Stop
        if let VoiceElement::Note(n) = &elems[2] {
            let td = n
                .tuplet
                .as_ref()
                .expect("last note should have tuplet display");
            assert_eq!(td.tuplet_type, StartStop::Stop);
        }
    }

    #[test]
    fn test_parse_tuplet_with_group_duration_arg() {
        // `\tuplet 3/2 4 { … }` — the `4` is the optional group-duration argument
        // (tells LilyPond each triplet group spans a quarter for beaming). It must
        // be skipped so the ratio still applies to the music block. Regression:
        // chopin_n.ly's left-hand Agitato wraps ~40 bars in one such tuplet; without
        // this the notes parsed at full duration (3/2× too long), desyncing the staves.
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(r#"{ \tuplet 3/2 4 { c'8 d' e' f' g' a' } }"#)
            .unwrap();

        let elems: Vec<&VoiceElement> = score.parts()[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .collect();

        assert_eq!(elems.len(), 6, "tuplet should produce 6 elements");
        for elem in &elems {
            match elem {
                VoiceElement::Note(n) => {
                    assert_eq!(n.duration.tuplet_actual, 3, "ratio must be applied");
                    assert_eq!(n.duration.tuplet_normal, 2);
                }
                _ => panic!("expected Note in tuplet"),
            }
        }
    }

    #[test]
    fn test_parse_times_old_syntax() {
        let adapter = LyToIrAdapter::new();
        // \times has reversed fraction: normal/actual
        let score = adapter
            .convert_str(r#"{ \times 2/3 { c'4 d' e' } }"#)
            .unwrap();

        let elems: Vec<&VoiceElement> = score.parts()[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .collect();

        assert_eq!(elems.len(), 3);
        match &elems[0] {
            VoiceElement::Note(n) => {
                // \times 2/3 means normal=2, actual=3 -> reversed to actual=3, normal=2
                assert_eq!(n.duration.tuplet_actual, 3);
                assert_eq!(n.duration.tuplet_normal, 2);
            }
            _ => panic!("expected Note"),
        }
    }

    #[test]
    fn test_sextuplet_6_4() {
        // \tuplet 6/4 { r16 a'16 b'16 cis''16 d''16 e''16 } = 6 16ths in time of 4 16ths = 1 quarter
        let adapter = LyToIrAdapter::new();
        let src = r#"{ \time 4/4 c'4 r4 r4 \tuplet 6/4 { r16 a'16 b'16 cis''16 d''16 e''16 } }"#;
        let score = adapter.convert_str(src).unwrap();
        let parts = score.parts();
        let part = &parts[0];
        // Should be exactly 1 measure (3 quarters + sextuplet = 1 quarter = 4/4)
        assert_eq!(
            part.measures.len(),
            1,
            "sextuplet should fit in one measure, got {} measures",
            part.measures.len()
        );

        let elems: Vec<&VoiceElement> = part.measures[0].voices[0].elements.iter().collect();
        // c'4 r4 r4 + 6 tuplet notes = 9 elements
        assert_eq!(elems.len(), 9, "expected 9 elements, got {}", elems.len());

        // Check that the tuplet rest and notes have tuplet_actual=6, tuplet_normal=4
        for elem in &elems[3..9] {
            match elem {
                VoiceElement::Note(n) => {
                    assert_eq!(
                        n.duration.tuplet_actual, 6,
                        "note should have tuplet_actual=6"
                    );
                    assert_eq!(
                        n.duration.tuplet_normal, 4,
                        "note should have tuplet_normal=4"
                    );
                }
                VoiceElement::Rest(r) => {
                    assert_eq!(
                        r.duration.tuplet_actual, 6,
                        "rest should have tuplet_actual=6"
                    );
                    assert_eq!(
                        r.duration.tuplet_normal, 4,
                        "rest should have tuplet_normal=4"
                    );
                }
                _ => panic!("unexpected element in tuplet"),
            }
        }
    }

    // -----------------------------------------------------------------------
    // Section 10: Extended feature parsing tests
    // -----------------------------------------------------------------------

    #[test]
    fn test_parse_partial() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(r#"{ \partial 4 c'4 | d'2 e'2 }"#)
            .unwrap();

        assert!(score.metadata.partial_duration.is_some());
        let partial = score.metadata.partial_duration.as_ref().unwrap();
        assert_eq!(partial.actual_duration(), Ratio::new(1i64, 4));
    }

    #[test]
    fn test_parse_glissando() {
        let adapter = LyToIrAdapter::new();
        let score = adapter.convert_str(r#"{ c'4\glissando d'4 }"#).unwrap();

        let notes: Vec<&Note> = score.parts()[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(n.as_ref()),
                _ => None,
            })
            .collect();

        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].glissando, Some(StartStop::Start));
        assert!(notes[0].slide.is_none());
    }

    #[test]
    fn test_parse_arpeggio_up() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(r#"{ \arpeggioArrowUp <c' e' g'>4\arpeggio }"#)
            .unwrap();

        let chords: Vec<&Chord> = score.parts()[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Chord(c) => Some(c),
                _ => None,
            })
            .collect();

        assert_eq!(chords.len(), 1);
        assert_eq!(chords[0].arpeggio, Some(ArpeggioType::Up));
    }

    #[test]
    fn test_parse_arpeggio_down() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(r#"{ \arpeggioArrowDown <c' e' g'>4\arpeggio }"#)
            .unwrap();

        let chords: Vec<&Chord> = score.parts()[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Chord(c) => Some(c),
                _ => None,
            })
            .collect();

        assert_eq!(chords.len(), 1);
        assert_eq!(chords[0].arpeggio, Some(ArpeggioType::Down));
    }

    #[test]
    fn test_parse_arpeggio_bracket() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(r#"{ \arpeggioBracket <c' e' g'>4\arpeggio }"#)
            .unwrap();

        let chords: Vec<&Chord> = score.parts()[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Chord(c) => Some(c),
                _ => None,
            })
            .collect();

        assert_eq!(chords.len(), 1);
        assert_eq!(chords[0].arpeggio, Some(ArpeggioType::NonArpeggio));
    }

    #[test]
    fn test_parse_after_grace() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(r#"{ \afterGrace c'4 { d'16 } }"#)
            .unwrap();

        let notes: Vec<&Note> = score.parts()[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(n.as_ref()),
                _ => None,
            })
            .collect();

        assert_eq!(notes.len(), 2);
        // First note is normal
        assert!(!notes[0].is_grace);
        // Second note is after-grace
        assert!(notes[1].is_grace);
        assert!(notes[1].after_grace);
        assert_eq!(notes[1].pitch.step, PitchStep::D);
    }

    #[test]
    fn test_parse_mark_da_capo() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(r#"{ c'4 d' e' f' \mark "D.C." }"#)
            .unwrap();

        let dirs: Vec<_> = score.parts()[0]
            .measures
            .iter()
            .flat_map(|m| &m.directions)
            .collect();

        assert!(!dirs.is_empty());
        let dc_dir = dirs
            .iter()
            .find(|d| d.da_capo.is_some())
            .expect("expected D.C. direction");
        assert_eq!(dc_dir.da_capo.as_deref(), Some("D.C."));
    }

    #[test]
    fn test_parse_mark_dal_segno() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(r#"{ c'4 d' e' f' \mark "D.S. al Coda" }"#)
            .unwrap();

        let dirs: Vec<_> = score.parts()[0]
            .measures
            .iter()
            .flat_map(|m| &m.directions)
            .collect();

        assert!(!dirs.is_empty());
        let ds_dir = dirs
            .iter()
            .find(|d| d.dal_segno.is_some())
            .expect("expected D.S. direction");
        assert_eq!(ds_dir.dal_segno.as_deref(), Some("D.S. al Coda"));
    }

    #[test]
    fn test_parse_mark_coda() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(r#"{ c'4 \mark \markup { \musicglyph "scripts.coda" } d'4 }"#)
            .unwrap();

        let dirs: Vec<_> = score.parts()[0]
            .measures
            .iter()
            .flat_map(|m| &m.directions)
            .collect();

        assert!(!dirs.is_empty());
        assert!(dirs.iter().any(|d| d.coda), "expected coda direction");
    }

    #[test]
    fn test_parse_mark_segno() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(r#"{ c'4 \mark \markup { \musicglyph "scripts.segno" } d'4 }"#)
            .unwrap();

        let dirs: Vec<_> = score.parts()[0]
            .measures
            .iter()
            .flat_map(|m| &m.directions)
            .collect();

        assert!(!dirs.is_empty());
        assert!(dirs.iter().any(|d| d.segno), "expected segno direction");
    }

    #[test]
    fn test_parse_paper_block() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(
                r#"\paper {
  paper-height = 29.70\cm
  paper-width = 21.00\cm
  left-margin = 2.00\cm
}
{ c'4 d' e' f' }"#,
            )
            .unwrap();

        let layout = score.page_layout.as_ref().expect("expected page_layout");
        assert!((layout.page_height.unwrap() - 29.70).abs() < 0.01);
        assert!((layout.page_width.unwrap() - 21.00).abs() < 0.01);
        assert!((layout.left_margin.unwrap() - 2.00).abs() < 0.01);
    }

    #[test]
    fn test_parse_arpeggio_default_up() {
        // Without explicit direction, \arpeggio should default to Up
        let adapter = LyToIrAdapter::new();
        let score = adapter.convert_str(r#"{ <c' e' g'>4\arpeggio }"#).unwrap();

        let chords: Vec<&Chord> = score.parts()[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Chord(c) => Some(c),
                _ => None,
            })
            .collect();

        assert_eq!(chords.len(), 1);
        assert_eq!(chords[0].arpeggio, Some(ArpeggioType::Up));
    }

    #[test]
    fn test_single_note_acciaccatura() {
        // \acciaccatura d''8 should produce a grace note without braces
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(r#"{ \acciaccatura d''8 c''4 }"#)
            .unwrap();

        let part = &score.parts()[0];
        let elems = &part.measures[0].voices[0].elements;

        // First element should be the grace note
        match &elems[0] {
            VoiceElement::Note(n) => {
                assert!(n.is_grace, "first note should be a grace note");
                assert!(n.grace_slash, "acciaccatura should have slash");
            }
            other => panic!("expected Note, got {:?}", other),
        }
        // Second element should be the main note
        match &elems[1] {
            VoiceElement::Note(n) => {
                assert!(!n.is_grace, "second note should not be grace");
            }
            other => panic!("expected Note, got {:?}", other),
        }
    }

    #[test]
    fn test_single_note_grace() {
        let adapter = LyToIrAdapter::new();
        let score = adapter.convert_str(r#"{ \grace e'16 c'4 }"#).unwrap();

        let part = &score.parts()[0];
        let elems = &part.measures[0].voices[0].elements;

        match &elems[0] {
            VoiceElement::Note(n) => {
                assert!(n.is_grace, "first note should be grace");
                assert!(!n.grace_slash, "\\grace should not have slash");
            }
            other => panic!("expected Note, got {:?}", other),
        }
    }

    // -----------------------------------------------------------------------
    // Regression tests for example.ly features
    // -----------------------------------------------------------------------

    #[test]
    fn test_staff_variable_with_new_staff() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(
                r#"
staffA = \new Staff {
  \set Staff.instrumentName = "Violin"
  \set Staff.midiInstrument = "violin"
  \key c \major
  \clef treble
  \relative c' { c4 d e f | }
}
staffB = \new Staff {
  \set Staff.instrumentName = "Cello"
  \set Staff.midiInstrument = "cello"
  \key c \major
  \clef bass
  \relative c { c4 d e f | }
}
\score { << \staffA \staffB >> }
"#,
            )
            .unwrap();

        let parts = score.parts();
        assert_eq!(parts.len(), 2, "should have 2 parts from 2 staff variables");
        assert_eq!(parts[0].name, "Violin");
        assert_eq!(parts[0].midi_instrument, "violin");
        assert_eq!(parts[1].name, "Cello");
        assert_eq!(parts[1].midi_instrument, "cello");
        // Check notes exist
        let notes_a: Vec<&Note> = parts[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(n.as_ref()),
                _ => None,
            })
            .collect();
        assert_eq!(notes_a.len(), 4);
    }

    #[test]
    fn test_set_instrument_name() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(
                r#"\new Staff {
  \set Staff.instrumentName = "Trumpet"
  \set Staff.midiInstrument = "trumpet"
  c'4 d' e' f'
}"#,
            )
            .unwrap();
        let part = &score.parts()[0];
        assert_eq!(part.name, "Trumpet");
        assert_eq!(part.midi_instrument, "trumpet");
    }

    #[test]
    fn test_context_voice_named() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(
                r#"\new Staff {
  \context Voice = "melody" { c'4 d' e' f' }
}"#,
            )
            .unwrap();
        let parts = score.parts();
        assert_eq!(
            parts.len(),
            1,
            "should be 1 part, Voice doesn't create a new part"
        );
        let notes: Vec<&Note> = parts[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(n.as_ref()),
                _ => None,
            })
            .collect();
        assert_eq!(notes.len(), 4);
    }

    #[test]
    fn test_lyrics_variable_and_lyricsto() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(
                r#"
verse = \lyricmode { hel -- lo world }
staffSop = \new Staff {
  \context Voice = "sop" { c'4 d' e' }
}
\score {
  <<
    \staffSop
    \context Lyrics = "lsop" \lyricmode { \lyricsto "sop" \verse }
  >>
}
"#,
            )
            .unwrap();
        let parts = score.parts();
        assert_eq!(
            parts.len(),
            1,
            "Lyrics context should not create an extra part"
        );
        // Check that lyrics were attached to notes
        let notes: Vec<&Note> = parts[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(n.as_ref()),
                _ => None,
            })
            .collect();
        assert!(notes.len() >= 3, "should have at least 3 notes");
        // First note should have lyric "hel"
        assert!(
            !notes[0].lyrics.is_empty(),
            "first note should have a lyric"
        );
        assert_eq!(notes[0].lyrics[0].text, "hel");
        assert_eq!(notes[0].lyrics[0].syllabic, SyllabicType::Begin);
    }

    #[test]
    fn test_six_part_score_from_variables() {
        let adapter = LyToIrAdapter::new().with_language(PitchLanguage::Deutsch);
        let source = std::fs::read_to_string("tests/fixtures/ly/example.ly").unwrap();
        let score = adapter.convert_str(&source).unwrap();

        let parts = score.parts();
        assert_eq!(parts.len(), 6, "example.ly should produce 6 parts");
        assert_eq!(parts[0].name, "Corno da Caccia");
        assert_eq!(parts[1].name, "Violino I");
        assert_eq!(parts[2].name, "Violino II");
        assert_eq!(parts[3].name, "Viola");
        assert_eq!(parts[4].name, "Soprano");
        assert_eq!(parts[5].name, "Basso");

        // Check MIDI instruments
        assert_eq!(parts[0].midi_instrument, "french horn");
        assert_eq!(parts[1].midi_instrument, "violin");
        assert_eq!(parts[3].midi_instrument, "viola");
        assert_eq!(parts[5].midi_instrument, "harpsichord");

        // Check that each part has measures
        for (i, part) in parts.iter().enumerate() {
            assert!(
                !part.measures.is_empty(),
                "Part {} ({}) should have measures",
                i,
                part.name
            );
        }

        // Check soprano part has lyrics
        let sop_notes: Vec<&Note> = parts[4]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(n.as_ref()),
                _ => None,
            })
            .collect();
        let notes_with_lyrics = sop_notes.iter().filter(|n| !n.lyrics.is_empty()).count();
        assert!(
            notes_with_lyrics > 0,
            "Soprano part should have notes with lyrics attached"
        );
    }

    #[test]
    fn test_cadenza_and_melisma_dont_crash() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(
                r#"{
  \cadenzaOn c'2 \bar "|" \cadenzaOff
  c'4\melisma d' e'\melismaEnd f'
  \autoBeamOff c'8 d' e' f'
  \dynamicUp c'4\f d'\p
}"#,
            )
            .unwrap();
        let parts = score.parts();
        assert!(!parts.is_empty());
        let notes: Vec<&Note> = parts[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(n.as_ref()),
                _ => None,
            })
            .collect();
        // Should have parsed all notes without crashing
        assert!(
            notes.len() >= 10,
            "should parse notes despite cadenza/melisma commands"
        );
    }

    #[test]
    fn test_ly_to_mxml_roundtrip_example() {
        // Test the full ly -> IR -> MusicXML pipeline doesn't lose parts
        let adapter = LyToIrAdapter::new().with_language(PitchLanguage::Deutsch);
        let source = std::fs::read_to_string("tests/fixtures/ly/example.ly").unwrap();
        let score = adapter.convert_str(&source).unwrap();

        let mxml_adapter = crate::adapters::ir_to_mxml::IrToMxmlAdapter::new();
        let xml = crate::adapters::FromIrAdapter::convert(&mxml_adapter, &score).unwrap();

        // Verify all 6 parts appear in XML
        let part_count = xml.matches("<score-part ").count();
        assert_eq!(
            part_count, 6,
            "MusicXML should have 6 <score-part> elements"
        );

        // Verify part names
        assert!(xml.contains("<part-name>Corno da Caccia</part-name>"));
        assert!(xml.contains("<part-name>Violino I</part-name>"));
        assert!(xml.contains("<part-name>Soprano</part-name>"));
        assert!(xml.contains("<part-name>Basso</part-name>"));

        // Verify MIDI instruments
        assert!(xml.contains("<midi-name>french horn</midi-name>"));
        assert!(xml.contains("<midi-name>violin</midi-name>"));

        // Verify lyrics in soprano part
        assert!(
            xml.contains("<lyric"),
            "Should contain lyrics in MusicXML output"
        );
        assert!(
            xml.contains("<text>Men</text>"),
            "Should contain first lyric syllable"
        );
    }

    #[test]
    fn test_figuremode_basic() {
        let adapter = LyToIrAdapter::new();
        let source = r#"
bc = { c'1 | d'1 }
figs = \figuremode { <6 4>1 | <_+>1 }
\score { \new Staff <<\bc\figs>> }
"#;
        let score = adapter.convert_str(source).unwrap();
        let parts = score.parts();
        assert_eq!(parts.len(), 1);
        // Should have figured bass in the measures
        let total_figs: usize = parts[0].measures.iter().map(|m| m.figured_bass.len()).sum();
        assert!(total_figs > 0, "should have figured bass entries, got 0");

        // First measure should have figure [6, 4]
        let m1_figs = &parts[0].measures[0].figured_bass;
        assert_eq!(m1_figs.len(), 1);
        assert_eq!(m1_figs[0].figures.len(), 2);
        assert_eq!(m1_figs[0].figures[0].number, Some(6));
        assert_eq!(m1_figs[0].figures[1].number, Some(4));

        // Second measure should have figure [_+] (sharp on placeholder)
        if parts[0].measures.len() > 1 {
            let m2_figs = &parts[0].measures[1].figured_bass;
            assert_eq!(m2_figs.len(), 1);
            assert_eq!(m2_figs[0].figures.len(), 1);
            assert_eq!(m2_figs[0].figures[0].number, None);
            assert_eq!(
                m2_figs[0].figures[0].suffix.as_ref().map(|v| v.as_str()),
                Some("sharp")
            );
        }
    }

    #[test]
    fn test_figuremode_accidentals() {
        let adapter = LyToIrAdapter::new();
        let source = r#"
bc = { c'1 }
figs = \figuremode { <6+ 4->1 }
\score { \new Staff <<\bc\figs>> }
"#;
        let score = adapter.convert_str(source).unwrap();
        let parts = score.parts();
        let m1_figs = &parts[0].measures[0].figured_bass;
        assert_eq!(m1_figs.len(), 1);
        assert_eq!(m1_figs[0].figures.len(), 2);
        assert_eq!(m1_figs[0].figures[0].number, Some(6));
        assert_eq!(
            m1_figs[0].figures[0].suffix.as_ref().map(|v| v.as_str()),
            Some("sharp")
        );
        assert_eq!(m1_figs[0].figures[1].number, Some(4));
        assert_eq!(
            m1_figs[0].figures[1].suffix.as_ref().map(|v| v.as_str()),
            Some("flat")
        );
    }

    #[test]
    fn test_figuremode_natural_accidental() {
        // `!` natural is emitted by ir_to_ly (figure_to_ly) but was dropped on import.
        let adapter = LyToIrAdapter::new();
        let source = r#"
bc = { c'1 }
figs = \figuremode { <6! 4>1 }
\score { \new Staff <<\bc\figs>> }
"#;
        let score = adapter.convert_str(source).unwrap();
        let m1_figs = &score.parts()[0].measures[0].figured_bass;
        assert_eq!(m1_figs.len(), 1);
        assert_eq!(m1_figs[0].figures[0].number, Some(6));
        assert_eq!(
            m1_figs[0].figures[0].suffix.as_ref().map(|v| v.as_str()),
            Some("natural"),
            "natural accidental should be parsed"
        );
        assert_eq!(m1_figs[0].figures[1].number, Some(4));
        assert_eq!(m1_figs[0].figures[1].suffix, None);
    }

    #[test]
    fn test_figuremode_double_accidentals() {
        let adapter = LyToIrAdapter::new();
        let source = r#"
bc = { c'1 }
figs = \figuremode { <6++ 4-->1 }
\score { \new Staff <<\bc\figs>> }
"#;
        let score = adapter.convert_str(source).unwrap();
        let m1_figs = &score.parts()[0].measures[0].figured_bass;
        assert_eq!(
            m1_figs[0].figures[0].suffix.as_ref().map(|v| v.as_str()),
            Some("double-sharp")
        );
        // MusicXML's name for it (`double-flat` is none).
        assert_eq!(
            m1_figs[0].figures[1].suffix.as_ref().map(|v| v.as_str()),
            Some("flat-flat")
        );
    }

    #[test]
    fn test_figuremode_distribution_across_measures() {
        let adapter = LyToIrAdapter::new();
        let source = r#"
bc = { c'1 | d'1 | e'1 }
figs = \figuremode { <6>1 s1 <4 3>1 }
forma = { \time 4/4 \key c\major s1*3 }
\score { \new Staff { \clef bass <<\bc\forma\figs>> } }
"#;
        let score = adapter.convert_str(source).unwrap();
        let parts = score.parts();
        assert_eq!(parts.len(), 1);
        assert!(
            parts[0].measures.len() >= 3,
            "should have at least 3 measures"
        );
        // Measure 1: <6>
        assert_eq!(parts[0].measures[0].figured_bass.len(), 1);
        assert_eq!(
            parts[0].measures[0].figured_bass[0].figures[0].number,
            Some(6)
        );
        // Measure 2: skip (no figures)
        assert_eq!(parts[0].measures[1].figured_bass.len(), 0);
        // Measure 3: <4 3>
        assert_eq!(parts[0].measures[2].figured_bass.len(), 1);
        assert_eq!(parts[0].measures[2].figured_bass[0].figures.len(), 2);
    }

    // -----------------------------------------------------------------------
    // Positioned reading + one bar-splitter (Epic H). Each case below was
    // mis-read by the old measure-by-index reader.
    // -----------------------------------------------------------------------

    fn part_notes(score: &crate::ir::score::Score, part: usize) -> Vec<Vec<(PitchStep, u8)>> {
        score.parts()[part]
            .measures
            .iter()
            .map(|m| {
                m.voices
                    .iter()
                    .flat_map(|v| &v.elements)
                    .filter_map(|e| match e {
                        VoiceElement::Note(n) => Some((n.pitch.step, n.staff)),
                        _ => None,
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn test_music_after_multivoice_bar_keeps_its_staff() {
        // The lower staff's second bar used to land in a third bar, on staff 1.
        let src = r#"\new PianoStaff <<
            \new Staff { << { e''2 f'' } \\ { c''4 c'' c'' c'' } >> g''1 }
            \new Staff { \clef bass d1 d1 }
        >>"#;
        let score = LyToIrAdapter::new().convert_str(src).unwrap();
        let bars = part_notes(&score, 0);
        assert_eq!(bars.len(), 2);
        assert!(bars[1].contains(&(PitchStep::G, 1)) && bars[1].contains(&(PitchStep::D, 2)));
    }

    #[test]
    fn test_simultaneous_blocks_in_one_staff_overlay() {
        // `<< { … } { … } >>` without `\\` is simultaneous, whatever the
        // branches' lengths (a short one used to be appended after the long).
        let src = r"\new Staff << { c'1 d'1 e'1 f'1 } { g'1 } >>";
        let score = LyToIrAdapter::new().convert_str(src).unwrap();
        let part = &score.parts()[0];
        assert_eq!(part.measures.len(), 4);
        assert_eq!(part.measures[0].voices.len(), 2);
    }

    #[test]
    fn test_changes_at_a_bar_line_open_the_next_bar() {
        // A full bar is only closed when the next element arrives; a `\key`,
        // `\clef` or `\tempo` written at the bar line belongs to the new bar.
        let src = r"{ c'1 \key g \major \clef bass \tempo 4 = 90 c1 }";
        let score = LyToIrAdapter::new().convert_str(src).unwrap();
        let ms = &score.parts()[0].measures;
        let attrs = ms[1].attributes.as_ref().expect("bar 2 attributes");
        assert_eq!(attrs.key.map(|k| k.fifths), Some(1));
        assert_eq!(attrs.clefs.get(&1).map(|c| c.sign), Some(ClefSign::F));
        assert!(ms[1].directions.iter().any(|d| d.tempo.is_some()));
        assert!(ms[0].directions.iter().all(|d| d.tempo.is_none()));
    }

    #[test]
    fn test_repeat_after_a_full_bar_starts_at_the_next_bar() {
        let src = r"{ c''1 \repeat volta 2 { d''1 } }";
        let score = LyToIrAdapter::new().convert_str(src).unwrap();
        let ms = &score.parts()[0].measures;
        assert!(ms[0].left_barline.is_none());
        let left = ms[1]
            .left_barline
            .as_ref()
            .expect("forward repeat on bar 2");
        assert_eq!(left.style, BarlineType::RepeatForward);
    }

    #[test]
    fn test_line_and_page_breaks_open_the_next_bar() {
        // MusicXML's `<print new-system>` sits on the bar after the break.
        let src = r"{ c''1 | \break c''1 | \pageBreak c''1 }";
        let score = LyToIrAdapter::new().convert_str(src).unwrap();
        let ms = &score.parts()[0].measures;
        let breaks: Vec<bool> = ms
            .iter()
            .map(|m| m.directions.iter().any(|d| d.layout_break.is_some()))
            .collect();
        assert_eq!(breaks, vec![false, true, true]);
    }

    #[test]
    fn test_context_staff_reenters_the_enclosing_staff() {
        let src = r#"\new Staff = "P1" << \context Staff << \context Voice = "v" { c'1 } >> >>"#;
        let score = LyToIrAdapter::new().convert_str(src).unwrap();
        assert_eq!(score.parts().len(), 1);
        assert_eq!(score.parts()[0].name, "P1");
        assert_eq!(score.parts()[0].measures.len(), 1);
    }

    #[test]
    fn test_top_level_addlyrics_is_not_music() {
        // Lyric words that are pitch names ("a", "es") used to become notes.
        let src = r"\new Staff { c'4 d' e' f' } \addlyrics { a es de fa }";
        let score = LyToIrAdapter::new().convert_str(src).unwrap();
        let notes: Vec<&Note> = score.parts()[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(n.as_ref()),
                _ => None,
            })
            .collect();
        assert_eq!(notes.len(), 4);
        assert_eq!(notes[1].lyrics[0].text, "es");
    }

    /// The MusicXML of `src`, from the first `<backup>` on.
    fn mxml_after_backup(src: &str) -> String {
        use crate::adapters::ir_to_mxml::IrToMxmlAdapter;
        use crate::adapters::FromIrAdapter;
        let score = LyToIrAdapter::new().convert_str(src).unwrap();
        let xml = IrToMxmlAdapter::new().convert(&score).unwrap();
        xml[xml.find("<backup>").expect("two voices")..].to_string()
    }

    #[test]
    fn test_spacer_mark_is_written_at_its_start() {
        // `s2\p`: the p is at beat 1, so it comes before the <forward>
        // that skips the half note, not after it at beat 3.
        let xml = mxml_after_backup(r#"{ << { c''4 c'' c'' c'' } \\ { s2\p c'2 } >> }"#);
        let p = xml
            .find("<p/>")
            .or_else(|| xml.find("<p>"))
            .expect("p written");
        let fwd = xml.find("<forward>").expect("spacer written as <forward>");
        assert!(p < fwd, "p after the spacer: {xml}");
    }

    #[test]
    fn test_anchored_spacer_mark_is_written_at_its_start() {
        // A staff of spacers hosting a direction writes them as hidden rests;
        // the spacer's own mark still goes before its rest.
        let src = r#"\new PianoStaff << \new Staff { c''1 | c''1 } \new Staff { \clef bass c1 | s2\p\sustainOn s2\sustainOff } >>"#;
        use crate::adapters::ir_to_mxml::IrToMxmlAdapter;
        use crate::adapters::FromIrAdapter;
        let score = LyToIrAdapter::new().convert_str(src).unwrap();
        let xml = IrToMxmlAdapter::new().convert(&score).unwrap();
        let hidden = xml.find("print-object=\"no\"").expect("hidden rest");
        let p = xml
            .find("<p/>")
            .or_else(|| xml.find("<p>"))
            .expect("p written");
        assert!(p < hidden, "p after its hidden rest: {xml}");
    }

    #[test]
    fn test_marks_on_rests_are_directions() {
        // A rest's post-events are marks like a note's: `r8\f`, `r16-\f`,
        // `r^\p`, a hairpin, and markup, placed where they are written.
        let path = std::path::Path::new("tests/fixtures/ly/marks-on-rests.ly");
        let score = LyToIrAdapter::new().convert_file(path).unwrap();
        let ms = &score.parts()[0].measures;
        let dynamics: Vec<(usize, Frac, String)> = ms
            .iter()
            .enumerate()
            .flat_map(|(i, m)| {
                m.directions.iter().filter_map(move |d| {
                    d.dynamic
                        .as_ref()
                        .map(|dy| (i, d.offset, dy.sign.as_str().to_string()))
                })
            })
            .collect();
        let q = |n: i64, d: i64| Ratio::new(n, d);
        assert_eq!(
            dynamics,
            vec![
                (0, q(0, 1), "f".to_string()),
                (0, q(1, 4), "f".to_string()),
                (1, q(0, 1), "p".to_string()),
            ]
        );
        let p = ms[1]
            .directions
            .iter()
            .find(|d| d.dynamic.is_some())
            .unwrap();
        assert_eq!(p.placement, crate::ir::articulation::Placement::Above);
        let wedges: Vec<(usize, String)> = ms
            .iter()
            .enumerate()
            .flat_map(|(i, m)| {
                m.directions.iter().filter_map(move |d| {
                    d.wedge
                        .as_ref()
                        .map(|w| (i, w.wedge_type.as_str().to_string()))
                })
            })
            .collect();
        assert_eq!(
            wedges,
            vec![(1, "crescendo".to_string()), (2, "stop".to_string())]
        );
        let markup = ms[2]
            .directions
            .iter()
            .find(|d| d.dynamic.is_some() || d.text.is_some());
        assert!(markup.is_some(), "the markup on the rest is lost");
        assert_eq!(markup.unwrap().offset, q(1, 4));
    }

    #[test]
    fn test_rest_text_is_written_at_its_rest() {
        // Voice 1 has no note at beat 2, so a bar-level direction would fall
        // to the end of the bar; the rest's text is written beside its rest.
        use crate::adapters::ir_to_mxml::IrToMxmlAdapter;
        use crate::adapters::FromIrAdapter;
        let src = r#"{ << { c''1 } \\ { c'4 r4^"Tempo primo" c'2 } >> }"#;
        let score = LyToIrAdapter::new().convert_str(src).unwrap();
        let xml = IrToMxmlAdapter::new().convert(&score).unwrap();
        let at = xml.find("Tempo primo").expect("text written");
        let next = &xml[at..][..xml[at..].find("</note>").unwrap()];
        assert!(
            next.contains("<rest") && next.contains("<voice>2</voice>"),
            "the text is not before voice 2's rest: {next}"
        );
    }

    #[test]
    fn test_rest_text_keeps_its_staff() {
        // Text on the lower staff's rest is written for that staff, not the
        // upper one a direction with no <staff> would mean.
        use crate::adapters::ir_to_mxml::IrToMxmlAdapter;
        use crate::adapters::FromIrAdapter;
        let src = r#"\new PianoStaff << \new Staff { c''1 } \new Staff { \clef bass c4 r4_"ad lib." c2 } >>"#;
        let score = LyToIrAdapter::new().convert_str(src).unwrap();
        let xml = IrToMxmlAdapter::new().convert(&score).unwrap();
        let at = xml.find("ad lib.").expect("text written");
        let dir = &xml[at..][..xml[at..].find("</direction>").unwrap()];
        assert!(dir.contains("<staff>2</staff>"), "not on staff 2: {dir}");
    }

    #[test]
    fn test_pitched_rest_keeps_its_marks() {
        let src = r#"{ c''4\rest\p^"dolce" c''4 }"#;
        let score = LyToIrAdapter::new().convert_str(src).unwrap();
        let ds = &score.parts()[0].measures[0].directions;
        assert!(ds.iter().any(|d| d.dynamic.is_some()), "dynamic lost");
        assert!(
            ds.iter()
                .any(|d| d.text.as_ref().is_some_and(|t| t.text == "dolce")),
            "text lost"
        );
    }

    #[test]
    fn test_scaled_spacer_marks_are_read_once() {
        // A spacer reads its marks once, after it is pushed: `s1*7/16\fff`
        // and `s4*1/2*3\<` each make one mark, not one per spacer.
        let src = r#"{ \time 2/4 c''2 | << { c''2 | c''2 } \\ { s16 s1*7/16\fff | s4*1/2*3\< s8\! } >> }"#;
        let score = LyToIrAdapter::new().convert_str(src).unwrap();
        let marks: Vec<String> = score.parts()[0]
            .measures
            .iter()
            .flat_map(|m| &m.directions)
            .filter_map(|d| {
                d.dynamic
                    .as_ref()
                    .map(|dy| dy.sign.as_str().to_string())
                    .or_else(|| d.wedge.as_ref().map(|w| w.wedge_type.as_str().to_string()))
            })
            .collect();
        assert_eq!(marks, vec!["fff", "crescendo", "stop"]);
    }

    #[test]
    fn test_spacer_dynamics_survive() {
        let src =
            r#"\score { << \new Staff { c'4 d' e' f' } \new Dynamics { s4\f s\p s\< s\! } >> }"#;
        let score = LyToIrAdapter::new().convert_str(src).unwrap();
        let signs: Vec<String> = score
            .parts()
            .iter()
            .flat_map(|p| &p.measures)
            .flat_map(|m| &m.directions)
            .filter_map(|d| d.dynamic.as_ref().map(|dy| dy.sign.as_str().to_string()))
            .collect();
        assert_eq!(signs, vec!["f".to_string(), "p".to_string()]);
    }

    #[test]
    fn test_dynamic_after_a_bar_line_is_a_direction_there() {
        let src = r#"{ c'2 r2 \bar "||" \p c'1 }"#;
        let score = LyToIrAdapter::new().convert_str(src).unwrap();
        let ms = &score.parts()[0].measures;
        assert!(ms[1].directions.iter().any(|d| d.dynamic.is_some()));
    }

    #[test]
    fn test_mid_bar_voice_entry_keeps_its_onset() {
        // A second voice entering half-way through a bar starts with a spacer.
        let src = r"{ c'2 << { d'2 } \\ { e'4 f' } >> }";
        let score = LyToIrAdapter::new().convert_str(src).unwrap();
        let ms = &score.parts()[0].measures;
        assert_eq!(ms.len(), 1);
        let v2 = &ms[0].voices[1];
        assert!(matches!(&v2.elements[0], VoiceElement::Rest(r) if r.is_spacer));
        assert_eq!(v2.elements.len(), 3);
    }

    #[test]
    fn test_invisible_bar_line_makes_no_bar() {
        let src = r#"{ \cadenzaOn c'8 d' e' \bar "" f' g' a' \cadenzaOff c'1 }"#;
        let score = LyToIrAdapter::new().convert_str(src).unwrap();
        let ms = &score.parts()[0].measures;
        assert_eq!(ms.len(), 2);
        assert!(ms[0].senza_misura && !ms[1].senza_misura);
    }

    #[test]
    fn test_language_francais() {
        // Was silently read as Nederlands, so French note names failed to parse.
        let adapter = LyToIrAdapter::new();
        let src = "\\language \"français\"\n{ do'4 ré' mib' fad' | solx' re' lab' sibb' }";
        let score = adapter.convert_str(src).unwrap();
        let parts = score.parts();
        let pitches: Vec<(PitchStep, Ratio<i32>)> = parts[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some((n.pitch.step, n.pitch.alter)),
                _ => None,
            })
            .collect();
        let r = |n| Ratio::from_integer(n);
        assert_eq!(
            pitches,
            vec![
                (PitchStep::C, r(0)),
                (PitchStep::D, r(0)),
                (PitchStep::E, r(-1)),
                (PitchStep::F, r(1)),
                (PitchStep::G, r(2)),
                (PitchStep::D, r(0)),
                (PitchStep::A, r(-1)),
                (PitchStep::B, r(-2)),
            ]
        );
    }

    #[test]
    fn test_cautionary_accidental_measure_split() {
        // Cautionary accidental `!` after pitch should not disrupt bar splitting
        let adapter = LyToIrAdapter::new();
        let src = "\\language \"italiano\"\n{ \\time 4/4 mi''8[mi la8. mi16] fad!8 sol16 la fad8. sol16 sol4 r r2 }";
        let score = adapter.convert_str(src).unwrap();
        let parts = score.parts();
        let part = &parts[0];
        assert_eq!(part.measures.len(), 2, "Expected 2 measures");
        // Each measure should sum to exactly 1 whole note
        for m in &part.measures {
            let total: Frac = m
                .voices
                .iter()
                .flat_map(|v| &v.elements)
                .map(VoiceElement::metric_duration)
                .fold(Frac::from_integer(0), |a, b| a + b);
            assert_eq!(
                total,
                Frac::from_integer(1),
                "measure {} should be 1 whole note",
                m.number
            );
        }
    }

    #[test]
    fn test_multi_movement_scores() {
        let adapter = LyToIrAdapter::new();
        let source = r#"
\version "2.24.0"
melA = { c'4 d' e' f' }
melB = { g'4 a' b' c'' }
\score { \new Staff \melA }
\score { \new Staff \melB }
"#;
        let scores = adapter.convert_str_multi(source).unwrap();
        assert_eq!(scores.len(), 2, "should produce 2 scores (movements)");
        // Each score should have 1 part
        assert_eq!(scores[0].parts().len(), 1);
        assert_eq!(scores[1].parts().len(), 1);
        // Each part should have notes
        let notes0: Vec<&Note> = scores[0].parts()[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(n.as_ref()),
                _ => None,
            })
            .collect();
        let notes1: Vec<&Note> = scores[1].parts()[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(n.as_ref()),
                _ => None,
            })
            .collect();
        assert_eq!(notes0.len(), 4);
        assert_eq!(notes1.len(), 4);
    }

    #[test]
    fn test_multi_movement_example2() {
        let adapter = LyToIrAdapter::new().with_language(PitchLanguage::Nederlands);
        let source = std::fs::read_to_string("tests/fixtures/ly/example2.ly").unwrap();
        let scores = adapter.convert_str_multi(&source).unwrap();
        assert_eq!(scores.len(), 2, "example2.ly has two \\score blocks");
        // Movement 1: 4 parts, G major (1 sharp)
        assert_eq!(scores[0].parts().len(), 4);
        // Movement 2: 4 parts, F major (1 flat)
        assert_eq!(scores[1].parts().len(), 4);
    }

    #[test]
    fn test_explicit_beam_brackets() {
        let adapter = LyToIrAdapter::new();
        let src = "{ c'8[ d' e' f'] }";
        let score = adapter.convert_str(src).unwrap();
        let parts = score.parts();
        let m = &parts[0].measures[0];
        let notes: Vec<&Note> = m.voices[0]
            .elements
            .iter()
            .filter_map(|e| {
                if let VoiceElement::Note(n) = e {
                    Some(n.as_ref())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(notes.len(), 4);
        // First note: beam begin at level 1
        assert!(
            notes[0]
                .beams
                .iter()
                .any(|b| b.beam_type.as_str() == "begin" && b.number == 1),
            "first note should have beam begin: {:?}",
            notes[0].beams
        );
        // Middle notes: beam continue at level 1
        assert!(
            notes[1]
                .beams
                .iter()
                .any(|b| b.beam_type.as_str() == "continue" && b.number == 1),
            "second note should have beam continue: {:?}",
            notes[1].beams
        );
        assert!(
            notes[2]
                .beams
                .iter()
                .any(|b| b.beam_type.as_str() == "continue" && b.number == 1),
            "third note should have beam continue: {:?}",
            notes[2].beams
        );
        // Last note: beam end at level 1
        assert!(
            notes[3]
                .beams
                .iter()
                .any(|b| b.beam_type.as_str() == "end" && b.number == 1),
            "last note should have beam end: {:?}",
            notes[3].beams
        );
    }

    #[test]
    fn test_auto_beam_eighths_in_4_4() {
        let adapter = LyToIrAdapter::new();
        let src = "{ \\time 4/4 c'8 d' e' f' g' a' b' c'' }";
        // Stems and beams are the engraver's: the IR keeps the source's.
        let mut score = adapter.convert_str(src).unwrap();
        crate::ir::beams::engrave(&mut score);
        let parts = score.parts();
        let m = &parts[0].measures[0];
        let notes: Vec<&Note> = m.voices[0]
            .elements
            .iter()
            .filter_map(|e| {
                if let VoiceElement::Note(n) = e {
                    Some(n.as_ref())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(notes.len(), 8, "should have 8 eighth notes");
        assert!(notes[0]
            .beams
            .iter()
            .any(|b| b.beam_type.as_str() == "begin" && b.number == 1));
        assert!(notes[1]
            .beams
            .iter()
            .any(|b| b.beam_type.as_str() == "continue" && b.number == 1));
        assert!(notes[2]
            .beams
            .iter()
            .any(|b| b.beam_type.as_str() == "continue" && b.number == 1));
        assert!(notes[3]
            .beams
            .iter()
            .any(|b| b.beam_type.as_str() == "end" && b.number == 1));
        assert!(notes[4]
            .beams
            .iter()
            .any(|b| b.beam_type.as_str() == "begin" && b.number == 1));
        assert!(notes[5]
            .beams
            .iter()
            .any(|b| b.beam_type.as_str() == "continue" && b.number == 1));
        assert!(notes[6]
            .beams
            .iter()
            .any(|b| b.beam_type.as_str() == "continue" && b.number == 1));
        assert!(notes[7]
            .beams
            .iter()
            .any(|b| b.beam_type.as_str() == "end" && b.number == 1));
    }

    #[test]
    fn test_auto_beam_compound_6_8() {
        let adapter = LyToIrAdapter::new();
        let src = "{ \\time 6/8 c'8 d' e' f' g' a' }";
        // Stems and beams are the engraver's: the IR keeps the source's.
        let mut score = adapter.convert_str(src).unwrap();
        crate::ir::beams::engrave(&mut score);
        let parts = score.parts();
        let m = &parts[0].measures[0];
        let notes: Vec<&Note> = m.voices[0]
            .elements
            .iter()
            .filter_map(|e| {
                if let VoiceElement::Note(n) = e {
                    Some(n.as_ref())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(notes.len(), 6, "should have 6 eighth notes");
        assert!(notes[0]
            .beams
            .iter()
            .any(|b| b.beam_type.as_str() == "begin"));
        assert!(notes[1]
            .beams
            .iter()
            .any(|b| b.beam_type.as_str() == "continue"));
        assert!(notes[2].beams.iter().any(|b| b.beam_type.as_str() == "end"));
        assert!(notes[3]
            .beams
            .iter()
            .any(|b| b.beam_type.as_str() == "begin"));
        assert!(notes[4]
            .beams
            .iter()
            .any(|b| b.beam_type.as_str() == "continue"));
        assert!(notes[5].beams.iter().any(|b| b.beam_type.as_str() == "end"));
    }

    #[test]
    #[allow(clippy::vec_init_then_push)]
    fn test_stem_direction_commands() {
        let adapter = LyToIrAdapter::new();
        let src = "{ \\stemUp c'8 d' \\stemDown e' f' \\stemNeutral g' a' b' c'' }";
        // Stems and beams are the engraver's: the IR keeps the source's.
        let mut score = adapter.convert_str(src).unwrap();
        crate::ir::beams::engrave(&mut score);
        let parts = score.parts();
        let m = &parts[0].measures[0];
        let notes: Vec<&Note> = m.voices[0]
            .elements
            .iter()
            .filter_map(|e| {
                if let VoiceElement::Note(n) = e {
                    Some(n.as_ref())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(notes.len(), 8);
        assert_eq!(notes[0].stem_direction.map(|s| s.as_str()), Some("up"));
        assert_eq!(notes[1].stem_direction.map(|s| s.as_str()), Some("up"));
        assert_eq!(notes[2].stem_direction.map(|s| s.as_str()), Some("down"));
        assert_eq!(notes[3].stem_direction.map(|s| s.as_str()), Some("down"));
        assert_eq!(
            notes[4].stem_direction.map(|s| s.as_str()),
            Some("up"),
            "G4 auto-stem should be up"
        );
    }

    #[test]
    fn test_auto_stem_direction() {
        let adapter = LyToIrAdapter::new();
        let src = "{ c'4 b' c'' }";
        // Stems and beams are the engraver's: the IR keeps the source's.
        let mut score = adapter.convert_str(src).unwrap();
        crate::ir::beams::engrave(&mut score);
        let parts = score.parts();
        let m = &parts[0].measures[0];
        let notes: Vec<&Note> = m.voices[0]
            .elements
            .iter()
            .filter_map(|e| {
                if let VoiceElement::Note(n) = e {
                    Some(n.as_ref())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(
            notes[0].stem_direction.map(|s| s.as_str()),
            Some("up"),
            "C4 below middle -> up"
        );
        assert_eq!(
            notes[1].stem_direction.map(|s| s.as_str()),
            Some("down"),
            "B4 on middle line -> down"
        );
        assert_eq!(
            notes[2].stem_direction.map(|s| s.as_str()),
            Some("down"),
            "C5 above middle -> down"
        );
    }

    #[test]
    fn test_acciaccatura_no_measure_duration() {
        let adapter = LyToIrAdapter::new();
        let src = r#"{ \time 4/4 \acciaccatura d''8 c''2 e''8 d'' c'' b' }"#;
        let score = adapter.convert_str(src).unwrap();
        let parts = score.parts();
        let part = &parts[0];
        assert_eq!(
            part.measures.len(),
            1,
            "acciaccatura should not cause extra measure split"
        );
    }

    #[test]
    fn test_auto_beam_16ths_grouped_by_4() {
        let adapter = LyToIrAdapter::new();
        let src = "{ \\time 4/4 c'16 d' e' f' g' a' b' c'' d'' e'' f'' g'' a'' b'' c''' d''' }";
        // Stems and beams are the engraver's: the IR keeps the source's.
        let mut score = adapter.convert_str(src).unwrap();
        crate::ir::beams::engrave(&mut score);
        let parts = score.parts();
        let m = &parts[0].measures[0];
        let notes: Vec<&Note> = m.voices[0]
            .elements
            .iter()
            .filter_map(|e| {
                if let VoiceElement::Note(n) = e {
                    Some(n.as_ref())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(notes.len(), 16);
        assert!(notes[0]
            .beams
            .iter()
            .any(|b| b.beam_type.as_str() == "begin" && b.number == 1));
        assert!(notes[3]
            .beams
            .iter()
            .any(|b| b.beam_type.as_str() == "end" && b.number == 1));
        assert!(notes[4]
            .beams
            .iter()
            .any(|b| b.beam_type.as_str() == "begin" && b.number == 1));
        assert!(notes[7]
            .beams
            .iter()
            .any(|b| b.beam_type.as_str() == "end" && b.number == 1));
        assert!(notes[8]
            .beams
            .iter()
            .any(|b| b.beam_type.as_str() == "begin" && b.number == 1));
        assert!(notes[11]
            .beams
            .iter()
            .any(|b| b.beam_type.as_str() == "end" && b.number == 1));
    }

    #[test]
    fn test_tuplet_beam_isolation() {
        let adapter = LyToIrAdapter::new();
        let src = r#"{ \time 4/4 c'4 \tuplet 3/2 { d'8 e' f' } g'4 }"#;
        // Stems and beams are the engraver's: the IR keeps the source's.
        let mut score = adapter.convert_str(src).unwrap();
        crate::ir::beams::engrave(&mut score);
        let parts = score.parts();
        let m = &parts[0].measures[0];
        let notes: Vec<&Note> = m.voices[0]
            .elements
            .iter()
            .filter_map(|e| {
                if let VoiceElement::Note(n) = e {
                    Some(n.as_ref())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(notes.len(), 5);
        assert!(notes[1]
            .beams
            .iter()
            .any(|b| b.beam_type.as_str() == "begin" && b.number == 1));
        assert!(notes[2]
            .beams
            .iter()
            .any(|b| b.beam_type.as_str() == "continue" && b.number == 1));
        assert!(notes[3]
            .beams
            .iter()
            .any(|b| b.beam_type.as_str() == "end" && b.number == 1));
        assert!(notes[0].beams.is_empty());
        assert!(notes[4].beams.is_empty());
    }

    #[test]
    fn test_alto_clef_auto_stem() {
        let adapter = LyToIrAdapter::new();
        let src = r#"{ \clef "alto" \time 4/4 b4 c' d' e' }"#;
        // Stems and beams are the engraver's: the IR keeps the source's.
        let mut score = adapter.convert_str(src).unwrap();
        crate::ir::beams::engrave(&mut score);
        let parts = score.parts();
        let m = &parts[0].measures[0];
        let notes: Vec<&Note> = m.voices[0]
            .elements
            .iter()
            .filter_map(|e| {
                if let VoiceElement::Note(n) = e {
                    Some(n.as_ref())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(notes.len(), 4);
        assert_eq!(
            notes[0].stem_direction.map(|s| s.as_str()),
            Some("up"),
            "B3 below alto middle -> up"
        );
        assert_eq!(
            notes[1].stem_direction.map(|s| s.as_str()),
            Some("down"),
            "C4 on alto middle -> down"
        );
        assert_eq!(
            notes[2].stem_direction.map(|s| s.as_str()),
            Some("down"),
            "D4 above alto middle -> down"
        );
    }

    #[test]
    fn test_lyric_melisma_skip() {
        let adapter = LyToIrAdapter::new();
        let src = r#"
\score {
  <<
    \new Voice = "melody" { c'4 d' e' f' }
    \new Lyrics \lyricsto "melody" \lyricmode { hello _ world _ }
  >>
}
"#;
        let score = adapter.convert_str(src).unwrap();
        let parts = score.parts();
        let notes: Vec<&Note> = parts[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| {
                if let VoiceElement::Note(n) = e {
                    Some(n.as_ref())
                } else {
                    None
                }
            })
            .collect();
        assert!(notes.len() >= 4);
        assert_eq!(notes[0].lyrics.len(), 1, "note 0 should have a lyric");
        assert_eq!(notes[0].lyrics[0].text, "hello");
        assert!(
            notes[1].lyrics.is_empty(),
            "note 1 should have no lyric (melisma skip)"
        );
        assert_eq!(notes[2].lyrics.len(), 1, "note 2 should have a lyric");
        assert_eq!(notes[2].lyrics[0].text, "world");
        assert!(
            notes[3].lyrics.is_empty(),
            "note 3 should have no lyric (melisma skip)"
        );
    }

    #[test]
    fn test_lyric_single_hyphen_is_a_word() {
        let adapter = LyToIrAdapter::new();
        let src = r#"
\score {
  <<
    \new Voice = "v" { c'4 d' e' f' }
    \new Lyrics \lyricsto "v" \lyricmode { fi - li - ae rest }
  >>
}
"#;
        let score = adapter.convert_str(src).unwrap();
        let parts = score.parts();
        let notes: Vec<&Note> = parts[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| {
                if let VoiceElement::Note(n) = e {
                    Some(n.as_ref())
                } else {
                    None
                }
            })
            .collect();
        // A lone `-` is a word, as LilyPond 2.22 sings it (its MIDI lyrics:
        // fi, -, li, -, ae, rest); only `--` joins syllables.
        let sung: Vec<(&str, SyllabicType)> = notes
            .iter()
            .map(|n| (n.lyrics[0].text.as_str(), n.lyrics[0].syllabic))
            .collect();
        assert_eq!(
            sung,
            [
                ("fi", SyllabicType::Single),
                ("-", SyllabicType::Single),
                ("li", SyllabicType::Single),
                ("-", SyllabicType::Single),
            ]
        );
    }

    #[test]
    fn test_auto_beam_off() {
        let adapter = LyToIrAdapter::new();
        let src = r#"{ \time 4/4 \autoBeamOff c'8 d' e' f' g' a' b' c'' }"#;
        let score = adapter.convert_str(src).unwrap();
        let parts = score.parts();
        let m = &parts[0].measures[0];
        let notes: Vec<&Note> = m.voices[0]
            .elements
            .iter()
            .filter_map(|e| {
                if let VoiceElement::Note(n) = e {
                    Some(n.as_ref())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(notes.len(), 8);
        for (i, note) in notes.iter().enumerate() {
            assert!(
                note.beams.is_empty(),
                "note {} should have no beams with \\autoBeamOff",
                i
            );
        }
    }

    #[test]
    fn test_auto_beam_off_with_explicit_brackets() {
        let adapter = LyToIrAdapter::new();
        let src = r#"{ \time 4/4 \autoBeamOff c'8[ d'] e' f' }"#;
        let score = adapter.convert_str(src).unwrap();
        let parts = score.parts();
        let m = &parts[0].measures[0];
        let notes: Vec<&Note> = m.voices[0]
            .elements
            .iter()
            .filter_map(|e| {
                if let VoiceElement::Note(n) = e {
                    Some(n.as_ref())
                } else {
                    None
                }
            })
            .collect();
        assert!(!notes[0].beams.is_empty(), "note 0 should have beam from [");
        assert!(!notes[1].beams.is_empty(), "note 1 should have beam from ]");
        assert!(notes[2].beams.is_empty(), "note 2 should have no beams");
        assert!(notes[3].beams.is_empty(), "note 3 should have no beams");
    }

    #[test]
    fn test_time_sig_change_measure_duration() {
        let adapter = LyToIrAdapter::new();
        let src = r#"{ \time 4/4 c'4 d' e' f' | \time 3/4 g'4 a' b' | c''2. }"#;
        let score = adapter.convert_str(src).unwrap();
        let parts = score.parts();
        let part = &parts[0];
        assert!(part.measures.len() >= 3, "should have at least 3 measures");
        let m1_dur: Frac = part.measures[0].voices[0]
            .elements
            .iter()
            .map(VoiceElement::metric_duration)
            .sum();
        assert_eq!(m1_dur, Frac::new(1, 1), "m1 should be 1 whole");
        let m2_dur: Frac = part.measures[1].voices[0]
            .elements
            .iter()
            .map(VoiceElement::metric_duration)
            .sum();
        assert_eq!(m2_dur, Frac::new(3, 4), "m2 should be 3/4");
    }

    #[test]
    fn test_melisma_command() {
        let adapter = LyToIrAdapter::new();
        let src = r#"
\score {
  <<
    \new Voice = "v" { \autoBeamOff c'4\melisma d' e'\melismaEnd f' }
    \new Lyrics \lyricsto "v" \lyricmode { word next }
  >>
}
"#;
        let score = adapter.convert_str(src).unwrap();
        let parts = score.parts();
        let notes: Vec<&Note> = parts[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| {
                if let VoiceElement::Note(n) = e {
                    Some(n.as_ref())
                } else {
                    None
                }
            })
            .collect();
        assert!(notes.len() >= 4, "expected 4 notes, got {}", notes.len());
        assert_eq!(notes[0].lyrics.len(), 1, "note 0 should have 'word'");
        assert_eq!(notes[0].lyrics[0].text, "word");
        assert!(
            notes[1].lyrics.is_empty(),
            "note 1 (d') should have no lyric (in melisma)"
        );
        assert!(
            notes[2].lyrics.is_empty(),
            "note 2 (e') should have no lyric (in melisma)"
        );
        assert_eq!(notes[3].lyrics.len(), 1, "note 3 should have 'next'");
        assert_eq!(notes[3].lyrics[0].text, "next");
    }

    #[test]
    fn test_slur_melisma() {
        let adapter = LyToIrAdapter::new();
        let src = r#"
\score {
  <<
    \new Voice = "v" { \autoBeamOff c'4( d' e') f' }
    \new Lyrics \lyricsto "v" \lyricmode { word next }
  >>
}
"#;
        let score = adapter.convert_str(src).unwrap();
        let parts = score.parts();
        let notes: Vec<&Note> = parts[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| {
                if let VoiceElement::Note(n) = e {
                    Some(n.as_ref())
                } else {
                    None
                }
            })
            .collect();
        assert!(notes.len() >= 4, "expected 4 notes, got {}", notes.len());
        assert_eq!(notes[0].lyrics.len(), 1, "note 0 should have 'word'");
        assert_eq!(notes[0].lyrics[0].text, "word");
        assert!(
            notes[1].lyrics.is_empty(),
            "note 1 (d') should have no lyric (slur melisma)"
        );
        assert!(
            notes[2].lyrics.is_empty(),
            "note 2 (e') should have no lyric (slur melisma)"
        );
        assert_eq!(notes[3].lyrics.len(), 1, "note 3 should have 'next'");
        assert_eq!(notes[3].lyrics[0].text, "next");
    }

    #[test]
    fn test_chord_lyric() {
        let adapter = LyToIrAdapter::new();
        let src = r#"
\score {
  <<
    \new Voice = "v" { \autoBeamOff <c' e'>4 f' }
    \new Lyrics \lyricsto "v" \lyricmode { word two }
  >>
}
"#;
        let score = adapter.convert_str(src).unwrap();
        let parts = score.parts();
        let elems: Vec<_> = parts[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .collect();
        let chord = elems.iter().find_map(|e| {
            if let VoiceElement::Chord(c) = e {
                Some(c)
            } else {
                None
            }
        });
        assert!(chord.is_some(), "should have a chord");
        let chord = chord.unwrap();
        assert_eq!(
            chord.notes[0].lyrics.len(),
            1,
            "chord's first note should have 'word'"
        );
        assert_eq!(chord.notes[0].lyrics[0].text, "word");
        let f_note = elems.iter().find_map(|e| {
            if let VoiceElement::Note(n) = e {
                Some(n.as_ref())
            } else {
                None
            }
        });
        assert!(f_note.is_some(), "should have a note after chord");
        let f_note = f_note.unwrap();
        assert_eq!(f_note.lyrics.len(), 1, "f' should have 'two'");
        assert_eq!(f_note.lyrics[0].text, "two");
    }

    #[test]
    fn test_sustain_pedal_parsing() {
        let adapter = LyToIrAdapter::new();
        let src = r#"{ c'4\sustainOn d' e'\sustainOff f' }"#;
        let score = adapter.convert_str(src).unwrap();
        let parts = score.parts();
        let dirs: Vec<_> = parts[0]
            .measures
            .iter()
            .flat_map(|m| &m.directions)
            .filter_map(|d| d.pedal.as_ref())
            .collect();
        assert_eq!(dirs.len(), 2, "should have 2 pedal events");
        assert_eq!(dirs[0].pedal_type.as_str(), "start");
        assert_eq!(dirs[1].pedal_type.as_str(), "stop");
    }

    #[test]
    fn test_ottava_parsing() {
        let adapter = LyToIrAdapter::new();
        let src = r#"{ \ottava #1 c''4 d'' \ottava #0 e' f' }"#;
        let score = adapter.convert_str(src).unwrap();
        let parts = score.parts();
        let shifts: Vec<_> = parts[0]
            .measures
            .iter()
            .flat_map(|m| &m.directions)
            .filter_map(|d| d.octave_shift.as_ref())
            .collect();
        assert_eq!(shifts.len(), 2, "should have 2 octave shifts");
        assert_eq!(shifts[0].shift_type.as_str(), "up");
        assert_eq!(shifts[0].size, 8);
        assert_eq!(shifts[1].shift_type.as_str(), "stop");
        assert_eq!(shifts[1].size, 0);
    }

    #[test]
    fn test_ottava_sizes_are_musicxml_intervals() {
        // `\ottava #2` is a 15ma (MusicXML size 15, not 16); past three
        // octaves the value is clamped (`#2147483647` overflowed `n * 8`).
        let adapter = LyToIrAdapter::new();
        for (n, kind, size) in [
            ("2", "up", 15),
            ("-2", "down", 15),
            ("3", "up", 22),
            ("2147483647", "up", 22),
            ("-2147483648", "down", 22),
        ] {
            let score = adapter
                .convert_str(&format!("{{ \\ottava #{n} c''4 }}"))
                .unwrap();
            let shift = score.parts()[0].measures[0]
                .directions
                .iter()
                .find_map(|d| d.octave_shift.clone())
                .unwrap();
            assert_eq!(
                (shift.shift_type.as_str(), shift.size),
                (kind, size),
                "#{n}"
            );
        }
        // Written back, the octaves come out the same.
        for n in ["2", "-2", "-1"] {
            let score = adapter
                .convert_str(&format!("{{ \\ottava #{n} c''4 }}"))
                .unwrap();
            let ly = crate::adapters::FromIrAdapter::convert(
                &crate::adapters::ir_to_ly::IrToLyAdapter::new(),
                &score,
            )
            .unwrap();
            assert!(ly.contains(&format!("\\ottava #{n}")), "{n}: {ly}");
        }
    }

    #[test]
    fn test_layout_break_parsing() {
        let adapter = LyToIrAdapter::new();
        let src = r#"{ c'4 d' e' f' \break g' a' b' c'' \pageBreak d'' e'' f'' g'' }"#;
        let score = adapter.convert_str(src).unwrap();
        let parts = score.parts();
        let breaks: Vec<_> = parts[0]
            .measures
            .iter()
            .flat_map(|m| &m.directions)
            .filter_map(|d| d.layout_break.as_ref())
            .collect();
        assert_eq!(breaks.len(), 2, "should have 2 layout breaks");
        assert_eq!(*breaks[0], crate::ir::direction::LayoutBreakType::System);
        assert_eq!(*breaks[1], crate::ir::direction::LayoutBreakType::Page);
    }

    #[test]
    fn test_accidental_display_forced() {
        let adapter = LyToIrAdapter::new();
        let src = r#"\language "english"
{ cs'!4 d'?4 e'4 }"#;
        let score = adapter.convert_str(src).unwrap();
        let parts = score.parts();
        let notes: Vec<_> = parts[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| {
                if let VoiceElement::Note(n) = e {
                    Some(n.as_ref())
                } else {
                    None
                }
            })
            .collect();
        assert!(notes.len() >= 3, "should have at least 3 notes");
        assert_eq!(
            notes[0].pitch.accidental,
            crate::ir::pitch::AccidentalDisplay::Forced
        );
        assert_eq!(
            notes[1].pitch.accidental,
            crate::ir::pitch::AccidentalDisplay::Cautionary
        );
        assert_eq!(
            notes[2].pitch.accidental,
            crate::ir::pitch::AccidentalDisplay::None
        );
    }

    #[test]
    fn test_transpose_simple() {
        let adapter = LyToIrAdapter::new();
        let src = r#"{ \transpose c d { c'4 d' e' } }"#;
        let score = adapter.convert_str(src).unwrap();
        let parts = score.parts();
        let notes: Vec<_> = parts[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| {
                if let VoiceElement::Note(n) = e {
                    Some(n.as_ref())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(notes.len(), 3, "should have 3 notes");
        assert_eq!(notes[0].pitch.step, PitchStep::D);
        assert_eq!(notes[0].pitch.octave, 4);
        assert_eq!(notes[1].pitch.step, PitchStep::E);
        assert_eq!(notes[1].pitch.octave, 4);
        assert_eq!(notes[2].pitch.step, PitchStep::F);
        assert_eq!(*notes[2].pitch.alter.numer(), 1, "F# should have alter=1");
    }

    /// `\transpose` takes any music, as `\relative` does: before a `<< … >>`,
    /// a context or one note it looked on for a block, and the music was lost
    /// (41 scores on Mutopia; Arne's "Uxbridge").
    #[test]
    fn transpose_takes_simultaneous_music_contexts_and_notes() {
        for (src, expected) in [
            (r"{ \transpose c d << { c'1 } \\ { e1 } >> }", [62, 54]),
            (r"{ \transpose c d c'2 fis2 }", [62, 54]),
            (
                r"\score { \transpose c d \new ChoirStaff << \new Staff { c'1 } \new Staff { e1 } >> \layout { } }",
                [62, 54],
            ),
        ] {
            let score = LyToIrAdapter::new().convert_str(src).unwrap();
            let pitches: Vec<i32> = score
                .parts()
                .iter()
                .flat_map(|p| &p.measures)
                .flat_map(|m| &m.voices)
                .flat_map(|v| &v.elements)
                .flat_map(VoiceElement::notes)
                .map(|n| n.pitch.midi_number())
                .collect();
            assert_eq!(pitches, expected, "{src}");
        }
    }

    #[test]
    fn test_transpose_with_relative() {
        let adapter = LyToIrAdapter::new();
        let src = r#"{ \transpose c d \relative c' { c4 d e } }"#;
        let score = adapter.convert_str(src).unwrap();
        let parts = score.parts();
        let notes: Vec<_> = parts[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| {
                if let VoiceElement::Note(n) = e {
                    Some(n.as_ref())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(notes.len(), 3, "should have 3 notes");
        assert_eq!(notes[0].pitch.step, PitchStep::D);
        assert_eq!(notes[1].pitch.step, PitchStep::E);
        assert_eq!(notes[2].pitch.step, PitchStep::F);
    }

    #[test]
    fn test_tremolo_parsing() {
        let adapter = LyToIrAdapter::new();
        let src = r#"{ c'4:32 d'8:16 e'2:32 }"#;
        let score = adapter.convert_str(src).unwrap();
        let parts = score.parts();
        let notes: Vec<_> = parts[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| {
                if let VoiceElement::Note(n) = e {
                    Some(n.as_ref())
                } else {
                    None
                }
            })
            .collect();
        assert!(notes.len() >= 3, "should have at least 3 notes");
        assert_eq!(
            notes[0].tremolo_marks, 3,
            "c'4:32 should have 3 tremolo marks"
        );
        assert!(notes[0]
            .ornaments
            .iter()
            .any(|o| o.name.as_str() == "tremolo"));
        assert_eq!(
            notes[1].tremolo_marks, 1,
            "d'8:16 should have 1 tremolo mark"
        );
        assert_eq!(
            notes[2].tremolo_marks, 4,
            "e'2:32 should have 4 tremolo marks"
        );
    }

    #[test]
    fn test_repeat_volta_with_alternative() {
        let adapter = LyToIrAdapter::new();
        let src = r#"\language "english"
{
    \time 3/4
    \repeat volta 2 {
        c'4 d' e' |
        f' g' a' |
    }
    \alternative {
        { b'4 a' g' | }
        { c''4 b' a' | }
    }
}"#;
        let score = adapter.convert_str(src).unwrap();
        let parts = score.parts();
        let measures = &parts[0].measures;
        assert!(
            measures.len() >= 4,
            "should have at least 4 measures, got {}",
            measures.len()
        );
        assert!(measures[0].left_barline.is_some());
        let lb = measures[0].left_barline.as_ref().unwrap();
        assert_eq!(lb.style, BarlineType::RepeatForward);
        let alt1_start = measures.iter().position(|m| {
            m.left_barline
                .as_ref()
                .is_some_and(|bl| bl.ending_number == Some(1))
        });
        assert!(alt1_start.is_some(), "should find ending 1 start");
        let alt2_start = measures.iter().position(|m| {
            m.left_barline
                .as_ref()
                .is_some_and(|bl| bl.ending_number == Some(2))
        });
        assert!(alt2_start.is_some(), "should find ending 2 start");
    }

    #[test]
    fn test_repeat_volta_no_alternative() {
        let adapter = LyToIrAdapter::new();
        let src = r#"{
    \time 3/4
    \repeat volta 2 {
        c'4 d' e' |
        f' g' a' |
    }
}"#;
        let score = adapter.convert_str(src).unwrap();
        let parts = score.parts();
        let measures = &parts[0].measures;
        assert!(measures[0].left_barline.is_some());
        assert_eq!(
            measures[0].left_barline.as_ref().unwrap().style,
            BarlineType::RepeatForward
        );
        let has_backward = measures.iter().any(|m| {
            m.right_barline
                .as_ref()
                .is_some_and(|bl| bl.style == BarlineType::RepeatBackward)
        });
        assert!(has_backward, "should have backward repeat barline");
    }

    #[test]
    fn test_repeat_barlines_survive_variable_chain() {
        let adapter = LyToIrAdapter::new();
        let src = r#"partA = \relative d' {
    \repeat volta 2 {
        d4 e f |
        g a b |
    }
    \alternative {
        { c4 b a | }
        { d4 c b | }
    }
}
scoreRH = {
    \new Staff = "rh" {
        <<
            \partA
        >>
    }
}
scoreAll = {
    \new PianoStaff {
        <<
            \scoreRH
        >>
    }
}
\score {
    \scoreAll
    \layout { }
}"#;
        let score = adapter.convert_str(src).unwrap();
        let parts = score.parts();
        let fwd = parts
            .iter()
            .flat_map(|p| &p.measures)
            .filter(|m| {
                m.left_barline
                    .as_ref()
                    .is_some_and(|bl| bl.style == BarlineType::RepeatForward)
            })
            .count();
        assert!(fwd > 0, "should have forward repeat barlines");
        let endings = parts
            .iter()
            .flat_map(|p| &p.measures)
            .filter(|m| {
                m.left_barline
                    .as_ref()
                    .is_some_and(|bl| bl.ending_number.is_some())
            })
            .count();
        assert!(endings > 0, "should have ending markers");
    }

    #[test]
    fn test_fixture_repeats_ly() {
        let src = std::fs::read_to_string("tests/fixtures/ly/repeats.ly").unwrap();
        let adapter = LyToIrAdapter::new();
        let scores = adapter.convert_str_multi(&src).unwrap();
        assert_eq!(
            scores.len(),
            1,
            "should produce exactly 1 score (MIDI-only block skipped), got {}",
            scores.len()
        );
        assert_eq!(
            scores[0].parts().len(),
            1,
            "should have 1 part (PianoStaff merged), got {}",
            scores[0].parts().len()
        );
        assert!(
            scores[0].parts()[0].staves >= 2,
            "piano part should have multiple staves, got {}",
            scores[0].parts()[0].staves
        );
        let total_measures: usize = scores[0].parts().iter().map(|p| p.measures.len()).sum();
        assert!(
            total_measures > 50,
            "should produce many measures, got {total_measures}"
        );
    }

    #[test]
    fn test_fixture_pedal_ly() {
        let src = std::fs::read_to_string("tests/fixtures/ly/pedal.ly").unwrap();
        let adapter = LyToIrAdapter::new();
        let scores = adapter.convert_str_multi(&src).unwrap();
        assert_eq!(
            scores.len(),
            1,
            "should produce exactly 1 score, got {}",
            scores.len()
        );
        let score = &scores[0];
        assert_eq!(
            score.parts().len(),
            1,
            "should have 1 part (PianoStaff with 2 staves), got {}",
            score.parts().len()
        );
        assert_eq!(
            score.parts()[0].staves,
            2,
            "piano part should have 2 staves"
        );
        let pedal_count: usize = score
            .parts()
            .iter()
            .flat_map(|p| &p.measures)
            .flat_map(|m| &m.directions)
            .filter(|d| d.pedal.is_some())
            .count();
        assert!(pedal_count > 0, "should have pedal events, got 0");
    }

    #[test]
    fn test_fixture_chopin_n_ly() {
        let src = std::fs::read_to_string("tests/fixtures/ly/chopin_n.ly").unwrap();
        let adapter = LyToIrAdapter::new();
        let scores = adapter.convert_str_multi(&src).unwrap();
        assert_eq!(
            scores.len(),
            1,
            "should produce exactly 1 score, got {}",
            scores.len()
        );
        assert_eq!(
            scores[0].parts().len(),
            1,
            "should have 1 part (PianoStaff with 2 staves), got {}",
            scores[0].parts().len()
        );
        assert_eq!(
            scores[0].parts()[0].staves,
            2,
            "piano part should have 2 staves"
        );
        let total_measures: usize = scores[0].parts().iter().map(|p| p.measures.len()).sum();
        assert!(
            total_measures > 50,
            "should produce many measures, got {total_measures}"
        );
    }

    // -----------------------------------------------------------------------
    // Music tree (Layer 1) round-trip tests
    // -----------------------------------------------------------------------

    #[test]
    fn test_ly_to_music_simple() {
        use crate::adapters::ToMusicAdapter;
        use crate::ir::music::Music;

        let adapter = LyToIrAdapter::new();
        let doc = adapter.convert_str_to_music(r#"{ c'4 d' e' f' }"#).unwrap();

        // The Music tree should contain note events
        fn count_notes(m: &Music) -> usize {
            match m {
                Music::Note { .. } => 1,
                Music::Sequential(v) | Music::Simultaneous(v) => v.iter().map(count_notes).sum(),
                Music::Context { content, .. }
                | Music::Grace { content, .. }
                | Music::Tuplet { content, .. }
                | Music::Variable { content, .. }
                | Music::Repeat { body: content, .. } => count_notes(content),
                _ => 0,
            }
        }

        assert!(count_notes(&doc.music) >= 4, "should have at least 4 notes");
    }

    #[test]
    fn test_ly_to_music_round_trip() {
        use crate::adapters::ir_to_ly::IrToLyAdapter;
        use crate::adapters::{FromMusicAdapter, ToMusicAdapter};

        let adapter = LyToIrAdapter::new();
        let doc = adapter.convert_str_to_music(r#"{ c'4 d' e' f' }"#).unwrap();

        // Convert Music tree back to LilyPond
        let emitter = IrToLyAdapter::new();
        let ly_output = emitter.convert_music(&doc).unwrap();

        // Should contain the note names
        assert!(
            ly_output.contains("c'"),
            "output should contain c': {}",
            ly_output
        );
        assert!(
            ly_output.contains("d'"),
            "output should contain d': {}",
            ly_output
        );
    }

    #[test]
    fn test_ly_to_music_with_time_sig() {
        use crate::adapters::ToMusicAdapter;
        use crate::ir::music::Music;

        let adapter = LyToIrAdapter::new();
        let doc = adapter
            .convert_str_to_music(r#"{ \time 3/4 c'4 d' e' }"#)
            .unwrap();

        // Should contain a TimeSignature event
        fn has_time_sig(m: &Music) -> bool {
            match m {
                Music::TimeSignature(_) => true,
                Music::Sequential(v) | Music::Simultaneous(v) => v.iter().any(has_time_sig),
                Music::Context { content, .. } => has_time_sig(content),
                _ => false,
            }
        }

        assert!(has_time_sig(&doc.music), "should contain a TimeSignature");
    }

    // -----------------------------------------------------------------------
    // E3T3: Extended unit tests for ly_to_ir parsing
    // -----------------------------------------------------------------------

    #[test]
    fn test_multi_measure_rest_expansion() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(r#"{ \time 4/4 c'4 d' e' f' | R1*3 | g'4 a' b' c'' }"#)
            .unwrap();
        let parts = score.parts();
        let part = &parts[0];
        // Should have 5 measures: 1 notes + 3 multi-measure rests + 1 notes
        assert!(
            part.measures.len() >= 5,
            "R1*3 should expand to 3 rest measures; got {}",
            part.measures.len()
        );
    }

    #[test]
    fn test_bar_type_final() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(r#"{ c'4 d' e' f' \bar "|." }"#)
            .unwrap();
        let parts = score.parts();
        let m = &parts[0].measures[0];
        assert!(m.right_barline.is_some(), "should have a final barline");
        assert_eq!(m.right_barline.as_ref().unwrap().style, BarlineType::Final);
    }

    #[test]
    fn test_bar_type_double() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(r#"{ c'4 d' e' f' \bar "||" g' a' b' c'' }"#)
            .unwrap();
        let parts = score.parts();
        let m = &parts[0].measures[0];
        assert!(m.right_barline.is_some(), "should have a double barline");
        assert_eq!(m.right_barline.as_ref().unwrap().style, BarlineType::Double);
    }

    #[test]
    fn test_tempo_parsing() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(r#"{ \tempo 4 = 120 c'4 d' e' f' }"#)
            .unwrap();
        let parts = score.parts();
        let dirs = &parts[0].measures[0].directions;
        let has_tempo = dirs.iter().any(|d| d.tempo.is_some());
        assert!(has_tempo, "should have tempo direction: {dirs:?}");
        if let Some(t) = dirs.iter().find_map(|d| d.tempo.as_ref()) {
            assert!(
                (t.per_minute.unwrap_or(0.0) - 120.0).abs() < 0.1,
                "tempo should be 120 BPM"
            );
        }
    }

    #[test]
    fn test_tempo_with_text() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(r#"{ \tempo "Allegro" 4 = 144 c'4 d' e' f' }"#)
            .unwrap();
        let parts = score.parts();
        let dirs = &parts[0].measures[0].directions;
        let has_tempo = dirs.iter().any(|d| d.tempo.is_some());
        assert!(has_tempo, "should have tempo with text: {dirs:?}");
    }

    #[test]
    fn test_multi_voice_backslash_separator() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(r#"\new Staff { << { c'4 d' e' f' } \\ { a4 b c' d' } >> }"#)
            .unwrap();
        let parts = score.parts();
        assert!(!parts.is_empty(), "should have at least 1 part");
        let m = &parts[0].measures[0];
        assert!(
            m.voices.len() >= 2,
            "should have 2+ voices from \\\\; got {}",
            m.voices.len()
        );
    }

    #[test]
    fn test_shorthand_articulation_staccato() {
        let adapter = LyToIrAdapter::new();
        let score = adapter.convert_str(r#"{ c'4-. d'-> e'-^ f'-! }"#).unwrap();
        let parts = score.parts();
        let elems = &parts[0].measures[0].voices[0].elements;

        fn note_arts(e: &VoiceElement) -> Vec<String> {
            if let VoiceElement::Note(n) = e {
                n.articulations.iter().map(|a| a.name.to_string()).collect()
            } else {
                vec![]
            }
        }

        let a0 = note_arts(&elems[0]);
        assert!(
            a0.iter().any(|a| a.contains("staccato")),
            "-. should be staccato: {a0:?}"
        );
        let a1 = note_arts(&elems[1]);
        assert!(
            a1.iter().any(|a| a.contains("accent")),
            "-> should be accent: {a1:?}"
        );
    }

    #[test]
    fn test_slur_events_on_notes() {
        let adapter = LyToIrAdapter::new();
        let score = adapter.convert_str(r#"{ c'4( d' e') f' }"#).unwrap();
        let parts = score.parts();
        let elems = &parts[0].measures[0].voices[0].elements;

        if let VoiceElement::Note(n) = &elems[0] {
            assert!(
                n.slurs.iter().any(|s| s.slur_type == StartStop::Start),
                "first note should have slur start: {:?}",
                n.slurs
            );
        } else {
            panic!("expected Note");
        }

        // Find closing slur
        if let VoiceElement::Note(n) = &elems[2] {
            assert!(
                n.slurs.iter().any(|s| s.slur_type == StartStop::Stop),
                "third note should have slur stop: {:?}",
                n.slurs
            );
        } else {
            panic!("expected Note");
        }
    }

    #[test]
    fn test_appoggiatura_grace() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(r#"{ \appoggiatura c'8 d'4 e' f' g' }"#)
            .unwrap();
        let parts = score.parts();
        let elems = &parts[0].measures[0].voices[0].elements;
        // First element should be a grace note
        if let VoiceElement::Note(n) = &elems[0] {
            assert!(n.is_grace, "appoggiatura should produce grace note");
            assert!(!n.grace_slash, "appoggiatura should NOT have slash");
        } else {
            panic!("expected grace Note, got {:?}", elems[0]);
        }
    }

    #[test]
    fn test_dynamics_context_merge() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(
                r#"\score {
  <<
    \new Staff { c'4 d' e' f' }
    \new Dynamics { s4\f s\p s\ff s\pp }
  >>
}"#,
            )
            .unwrap();
        let parts = score.parts();
        // Dynamics context should be merged — either 1 enriched part or
        // 2 parts where the dynamics part is folded
        assert!(
            parts.len() <= 2,
            "dynamics should fold or merge: got {} parts",
            parts.len()
        );
    }

    #[test]
    fn test_time_sig_synchronize_across_parts() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(
                r#"\score {
  <<
    \new Staff { \time 3/4 c'4 d' e' }
    \new Staff { g4 a b }
  >>
}"#,
            )
            .unwrap();
        let parts = score.parts();
        assert!(parts.len() >= 2);
        // Both parts should have time sig in measure 1
        for (i, part) in parts.iter().enumerate() {
            let attr = part.measures[0].attributes.as_ref();
            assert!(
                attr.is_some(),
                "part {i} should have attributes in measure 1"
            );
            let time = attr.unwrap().time.as_ref();
            assert!(time.is_some(), "part {i} should have time signature");
        }
    }

    #[test]
    fn test_chained_variable_resolution() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(
                r#"inner = { c'4 d' }
middle = { \inner e' f' }
\score { \new Staff \middle }"#,
            )
            .unwrap();
        let parts = score.parts();
        assert!(!parts.is_empty());
        // Should have at least 4 notes from the chain
        let note_count: usize = parts[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter(|e| matches!(e, VoiceElement::Note(_)))
            .count();
        assert!(
            note_count >= 4,
            "chained variables should resolve to ≥4 notes; got {note_count}"
        );
    }

    #[test]
    fn test_voice_one_two_direction() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(
                r#"\new Staff { << { \voiceOne c'4 d' e' f' } \\ { \voiceTwo a4 b c' d' } >> }"#,
            )
            .unwrap();
        let parts = score.parts();
        assert!(!parts.is_empty());
        // Multi-voice should produce ≥2 voices
        let total_voices: usize = parts[0]
            .measures
            .iter()
            .map(|m| m.voices.len())
            .max()
            .unwrap_or(0);
        assert!(
            total_voices >= 2,
            "should have ≥2 voices: got {total_voices}"
        );
    }

    #[test]
    fn test_once_override_no_crash() {
        let adapter = LyToIrAdapter::new();
        // \once \override is very common; should not crash
        let result =
            adapter.convert_str(r#"{ \once \override NoteHead.color = #red c'4 d' e' f' }"#);
        assert!(
            result.is_ok(),
            "\\once \\override should not crash: {:?}",
            result.err()
        );
    }

    #[test]
    fn test_skip_as_spacer() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(r#"{ \time 4/4 \skip 1 c'4 d' e' f' }"#)
            .unwrap();
        let parts = score.parts();
        // Should have at least 2 measures (1 skip + 1 notes)
        assert!(
            parts[0].measures.len() >= 2,
            "\\skip should create a spacer measure: got {} measures",
            parts[0].measures.len()
        );
    }

    #[test]
    fn test_fermata_on_note() {
        let adapter = LyToIrAdapter::new();
        let score = adapter.convert_str(r#"{ c'4 d' e' f'\fermata }"#).unwrap();
        let parts = score.parts();
        let elems = &parts[0].measures[0].voices[0].elements;
        // Last note should have fermata
        if let VoiceElement::Note(n) = elems.last().unwrap() {
            assert!(n.fermata.is_some(), "should have fermata: {n:?}");
        } else {
            panic!("expected Note");
        }
    }

    #[test]
    fn test_multi_staff_piano_pattern_basic() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(
                r#"\new PianoStaff <<
  \new Staff { c'4 d' e' f' }
  \new Staff { c4 d e f }
>>"#,
            )
            .unwrap();
        let parts = score.parts();
        // PianoStaff should create a single part with 2 staves
        // or 2 parts grouped
        assert!(!parts.is_empty());
    }

    #[test]
    fn test_tied_note_pair() {
        let adapter = LyToIrAdapter::new();
        let score = adapter.convert_str(r#"{ c'4~ c' d' e' }"#).unwrap();
        let parts = score.parts();
        let elems = &parts[0].measures[0].voices[0].elements;
        if let VoiceElement::Note(n) = &elems[0] {
            assert!(
                n.ties.iter().any(|t| t.tie_type == StartStop::Start),
                "first note should have tie start"
            );
        }
    }

    #[test]
    fn test_relative_octave_preservation() {
        // Relative mode should correctly determine octaves
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(r#"\relative c' { c d e f g a b c }"#)
            .unwrap();
        let parts = score.parts();
        let elems = &parts[0].measures[0].voices[0].elements;
        // First note should be C4 (c')
        if let VoiceElement::Note(first) = &elems[0] {
            assert_eq!(first.pitch.octave, 4, "first note c' should be octave 4");
        }
        // Second note should be D4 (step up from C4)
        if let VoiceElement::Note(n) = &elems[1] {
            assert_eq!(n.pitch.step, PitchStep::D);
            assert_eq!(n.pitch.octave, 4, "d should be octave 4");
        }
    }

    #[test]
    fn test_set_midi_instrument_scheme_string() {
        // \set Staff.midiInstrument = #"flute" (scheme string syntax)
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(
                r#"\score {
    \new Staff <<
        \set Staff.midiInstrument = #"flute"
        \relative c'' { c4 d e f }
    >>
}"#,
            )
            .unwrap();
        let part = &score.parts()[0];
        assert_eq!(part.midi_instrument, "flute");
    }

    #[test]
    fn test_breve_longa_durations() {
        // `c\breve` / `d\longa` were silently ignored (escaped_word, not
        // unsigned_integer), so the notes inherited the previous duration.
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(r#"{ c\breve d\longa e\breve. }"#)
            .unwrap();
        let notes: Vec<Frac> = score.parts()[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .map(VoiceElement::metric_duration)
            .collect();
        assert_eq!(
            notes,
            vec![
                Frac::from_integer(2),
                Frac::from_integer(4),
                Frac::from_integer(3)
            ],
            "breve = 2 wholes, longa = 4, dotted breve = 3"
        );
    }

    #[test]
    fn test_compound_time_signature_parse() {
        // `\time 3+2/8` parses as CST nodes `3` `+` `2/8`; only the trailing
        // fraction was read, so the meter was silently mis-set to 2/8.
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(r#"{ \time 3+2/8 c'8 c' c' c' c' d'8 d' d' d' d' }"#)
            .unwrap();
        let part = &score.parts()[0];
        let ts = part.measures[0]
            .attributes
            .as_ref()
            .and_then(|a| a.time.as_ref())
            .expect("time signature");
        assert_eq!(ts.beats, "3+2");
        assert_eq!(ts.beat_type, 8);
        assert_eq!(
            part.measures.len(),
            2,
            "ten eighths under 5/8 must split into exactly 2 measures"
        );
        // LilyPond's own spelling, and back from the writer.
        use crate::adapters::FromIrAdapter;
        let meter = |src: &str| {
            let score = adapter.convert_str(src).unwrap();
            let m = &score.parts()[0].measures;
            let ts = m[0]
                .attributes
                .as_ref()
                .and_then(|a| a.time.clone())
                .unwrap();
            (ts.beats, ts.beat_type, m.len())
        };
        let src = r"{ \compoundMeter #'((3 2 8)) c'8 c' c' c' c' d'8 d' d' d' d' }";
        assert_eq!(meter(src), ("3+2".to_string(), 8, 2));
        let src = r"{ \compoundMeter #'((3 8) (1 4)) c'8 c' c' c' c' d'8 d' d' d' d' }";
        assert_eq!(meter(src), ("3+2".to_string(), 8, 2));
        let ly = crate::adapters::ir_to_ly::IrToLyAdapter::new()
            .convert(&adapter.convert_str(src).unwrap())
            .unwrap();
        assert!(ly.contains(r"\compoundMeter #'((3 2 8))"), "{ly}");
        assert_eq!(meter(&ly), ("3+2".to_string(), 8, 2));
    }

    #[test]
    fn test_addlyrics_inside_parallel_block() {
        // `\addlyrics` inside `<< ... >>` fell through to the music walker, so
        // lyric syllables that are valid pitch names became phantom notes.
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(
                r#"\score { <<
  \new Staff = "S" { c'4 d'4 e'4 f'4 }
  \addlyrics { a e la la }
  \new Staff = "B" { c4 c4 c4 c4 }
>> }"#,
            )
            .unwrap();
        let parts = score.parts();
        assert_eq!(parts.len(), 2);
        let s_notes: Vec<_> = parts[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter(|e| matches!(e, VoiceElement::Note(_)))
            .collect();
        assert_eq!(
            s_notes.len(),
            4,
            "lyric syllables must not become phantom notes"
        );
        let has_lyrics = parts[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .any(|e| matches!(e, VoiceElement::Note(n) if !n.lyrics.is_empty()));
        assert!(has_lyrics, "lyrics must attach to the preceding staff");
    }

    #[test]
    fn test_parallel_context_voice_no_phantom_measure() {
        // `<< { v1 } \context Voice = "1" { v2 } >>` (no \\ separator): the
        // first branch's trailing bar was left pending while the second
        // branch was merged, so it drifted past the block as a phantom extra
        // measure (pedal.ly RH bars 75–94, +3/8 of drift).
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(
                r#"{ \time 3/8 a4 g8 \voiceOne << {f4.~ f4. c'4.} \context Voice="1" { \voiceTwo f,8 f f f8 f f f8 f f } >> \oneVoice a4 g8 }"#,
            )
            .unwrap();
        let part = &score.parts()[0];
        assert_eq!(
            part.measures.len(),
            5,
            "expected 1 + 3 parallel + 1 measures, got {:?}",
            part.measures.len()
        );
        for (mi, measure) in part.measures.iter().enumerate().take(4).skip(1) {
            assert_eq!(
                measure.voices.len(),
                2,
                "parallel measure {} should hold both voices",
                mi + 1
            );
        }
    }

    #[test]
    fn test_override_with_property_path_does_not_swallow_music() {
        // A 3-component property path (`Staff.NoteCollision.merge-differently-dotted`)
        // parses as a single `assignment_lhs` CST node, which consume_override
        // did not recognize; its skip-unknown fallback then advanced until the
        // next symbol/escaped_word, swallowing the entire following
        // `<< { } \\ { } >>` bar (pedal.ly left hand, bars 51/146/…).
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(
                r#"{ \time 3/8
\override Staff.NoteCollision.merge-differently-dotted = ##t
<< {a8 e'8 b'8} \\ {a,4.} >>
<< {r8 e4} \\ {a,4.} >> }"#,
            )
            .unwrap();
        let part = &score.parts()[0];
        let total: Frac = part
            .measures
            .iter()
            .map(|m| {
                m.voices
                    .iter()
                    .map(|v| {
                        v.elements
                            .iter()
                            .map(VoiceElement::metric_duration)
                            .fold(Frac::from_integer(0), |a, d| a + d)
                    })
                    .max()
                    .unwrap_or_else(|| Frac::from_integer(0))
            })
            .fold(Frac::from_integer(0), |a, d| a + d);
        assert_eq!(
            total,
            Frac::new(6, 8),
            "both 3/8 bars must survive an unknown \\override with a property path"
        );
    }

    #[test]
    fn test_duration_scale_carries_forward() {
        // LilyPond remembers the *N/M factor as part of the duration: in
        // `a32*8/7( e a ...)` every following durationless note inherits
        // 1/32 × 8/7 = 1/28, so seven of them plus a half note fill exactly
        // a 3/4 bar (pedal.ly measure 1).
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(r#"{ \time 3/4 a32*8/7 e' a' b' e' a' b' a'2 }"#)
            .unwrap();
        let part = &score.parts()[0];
        let total: Frac = part.measures[0]
            .voices
            .iter()
            .flat_map(|v| &v.elements)
            .map(VoiceElement::metric_duration)
            .fold(Frac::from_integer(0), |a, d| a + d);
        assert_eq!(
            total,
            Frac::new(3, 4),
            "seven septuplet 32nds + half note must fill the 3/4 bar"
        );
        let first = part.measures[0].voices[0].elements.first().unwrap();
        let second = part.measures[0].voices[0].elements.get(1).unwrap();
        assert_eq!(VoiceElement::metric_duration(first), Frac::new(1, 28));
        assert_eq!(
            VoiceElement::metric_duration(second),
            Frac::new(1, 28),
            "the *8/7 factor must carry forward to durationless notes"
        );
    }

    #[test]
    fn rest_takes_its_duration_scale() {
        // `r8*3/2` lasts a dotted eighth, and, as after a note, a
        // durationless rest after it inherits the factor: LilyPond 2.26
        // reads `{ r8*3/2 r }` as two rests of (ly:make-duration 3 0 3/2).
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(r#"{ \time 9/8 r8*3/2 r c'8 d'4. e'4. }"#)
            .unwrap();
        let part = &score.parts()[0];
        assert_eq!(part.measures.len(), 1, "the five fill one 9/8 bar");
        let durations: Vec<Frac> = part.measures[0].voices[0]
            .elements
            .iter()
            .map(VoiceElement::metric_duration)
            .collect();
        assert_eq!(
            durations,
            vec![
                Frac::new(3, 16),
                Frac::new(3, 16),
                Frac::new(1, 8),
                Frac::new(3, 8),
                Frac::new(3, 8),
            ]
        );
    }

    /// So does a skip's: LilyPond plays `s4*2 b'` as a skip and a half note.
    #[test]
    fn a_skip_hands_on_its_duration_scale() {
        let score = LyToIrAdapter::new()
            .convert_str(r"{ \time 6/8 s8 s8*1/3 e' d' c' b a f'4. }")
            .unwrap();
        let measures = &score.parts()[0].measures;
        assert_eq!(measures.len(), 1, "they fill one 6/8 bar");
        assert_eq!(measures[0].voices[0].length(), Frac::new(3, 4));
    }

    /// `r2.*3` is three bars' rest, as `s2.*3` is: one rest that long would
    /// overfill its bar, and every other part wait for it.
    #[test]
    fn a_rest_of_several_bars_fills_them() {
        let score = LyToIrAdapter::new()
            .convert_str(r"{ \time 3/4 r2.*3 c'2. }")
            .unwrap();
        let bars: Vec<Frac> = score.parts()[0]
            .measures
            .iter()
            .map(|m| m.voices[0].length())
            .collect();
        assert_eq!(bars, vec![Frac::new(3, 4); 4]);
    }

    /// `q` repeats the previous chord's pitches with a fresh duration.
    #[test]
    fn test_chord_repeat_q() {
        let adapter = LyToIrAdapter::new();
        let score = adapter.convert_str(r#"{ <c' e'>4 q q q }"#).unwrap();
        let part = &score.parts()[0];
        let chords: Vec<&Chord> = part
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Chord(c) => Some(c),
                _ => None,
            })
            .collect();
        assert_eq!(chords.len(), 4, "1 chord + 3 q-repeats");
        for c in &chords {
            assert_eq!(c.notes.len(), 2, "each q repeats both chord pitches");
            assert_eq!(c.notes[0].pitch.step, PitchStep::C);
            assert_eq!(c.notes[1].pitch.step, PitchStep::E);
            assert_eq!(
                VoiceElement::metric_duration(&VoiceElement::Chord((*c).clone())),
                Frac::new(1, 4)
            );
        }
    }

    /// A chord inside a tuplet must scale its inner notes (not just the wrapper),
    /// so the bar does not overflow.
    #[test]
    fn test_tuplet_chord_scales_inner_notes() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(r#"{ \tuplet 3/2 { <c' e'>8 <d' f'> <e' g'> } }"#)
            .unwrap();
        let part = &score.parts()[0];
        let chord = part
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .find_map(|e| match e {
                VoiceElement::Chord(c) => Some(c),
                _ => None,
            })
            .expect("a tuplet chord");
        for n in &chord.notes {
            assert_eq!(
                n.duration.tuplet_actual, 3,
                "inner note carries tuplet actual"
            );
            assert_eq!(
                n.duration.tuplet_normal, 2,
                "inner note carries tuplet normal"
            );
            // eighth * 2/3 = 1/12
            assert_eq!(n.duration.actual_duration(), Frac::new(1, 12));
        }
    }

    /// `~` now resolves a tie *stop* on the destination note.
    #[test]
    fn test_tie_stop_resolved() {
        let adapter = LyToIrAdapter::new();
        let score = adapter.convert_str(r#"{ c'2~ c'2 }"#).unwrap();
        let part = &score.parts()[0];
        let notes: Vec<&Note> = part
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(n.as_ref()),
                _ => None,
            })
            .collect();
        assert_eq!(notes.len(), 2);
        assert!(
            notes[0].ties.iter().any(|t| t.tie_type == StartStop::Start),
            "first note has tie start"
        );
        assert!(
            notes[1].ties.iter().any(|t| t.tie_type == StartStop::Stop),
            "second (destination) note must get a tie stop"
        );
    }

    /// Concurrent slurs in different voices of one part must get distinct numbers
    /// so a renderer does not cross-pair them (the giant cross-staff slur bug).
    #[test]
    fn test_concurrent_slurs_get_distinct_numbers() {
        let adapter = LyToIrAdapter::new();
        // Two voices, each with an overlapping slur, in one Staff (one part).
        let score = adapter
            .convert_str(r#"\new Staff << { c'4( d' e' f') } \\ { c4( d e f) } >>"#)
            .unwrap();
        let part = &score.parts()[0];
        let start_numbers: Vec<u8> = part
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .flat_map(|e| match e {
                VoiceElement::Note(n) => n.slurs.clone(),
                VoiceElement::Chord(c) => c.notes.iter().flat_map(|n| n.slurs.clone()).collect(),
                VoiceElement::Rest(_) => vec![],
            })
            .filter(|s| s.slur_type == StartStop::Start)
            .map(|s| s.number)
            .collect();
        assert_eq!(start_numbers.len(), 2, "two slur starts");
        assert_ne!(
            start_numbers[0], start_numbers[1],
            "overlapping slurs in different voices must use distinct numbers"
        );
    }

    /// A `\partial` pickup defined inside a variable (and resolved in a staff
    /// whose `\global` sets the time signature, with sibling staves that force a
    /// time-change resplit) must stay a short implicit first measure — not get
    /// absorbed into the first full bar, which would shift every later bar.
    #[test]
    fn test_partial_pickup_in_variable_preserved() {
        let adapter = LyToIrAdapter::new();
        let src = r#"
global = { \time 6/8 }
upper = \relative c'' { \partial 8 c8 | d8 e f g a b | c8 b a g f e }
lower = \relative c { \partial 8 c8 | d8 e f g a b | c8 b a g f e }
\score {
  \new PianoStaff <<
    \new Staff { \global \upper }
    \new Staff { \global \lower }
  >>
  \layout {}
}
"#;
        let score = adapter.convert_str(src).unwrap();
        let part = &score.parts()[0];
        assert!(
            part.measures[0].implicit,
            "first measure must be the implicit pickup"
        );
        let dur0 =
            VoiceElement::metric_duration(part.measures[0].voices[0].elements.first().unwrap());
        assert_eq!(dur0, Frac::new(1, 8), "pickup is one eighth");
        // The first full bar (measure 2) must contain a complete 6/8.
        let bar1: Frac = part.measures[1].voices[0]
            .elements
            .iter()
            .map(VoiceElement::metric_duration)
            .sum();
        assert_eq!(
            bar1,
            Frac::new(6, 8),
            "first full bar must be a complete 6/8"
        );
    }

    /// Inside `\relative`, LilyPond makes the written body relative once and
    /// copies it: the copies of an unfold have the same pitches (lytk used to
    /// read each pass relative to the previous one, climbing an octave step
    /// per pass; LilyPond's page-layout tests reached octave 128 that way).
    #[test]
    fn test_repeat_unfold_in_relative_repeats_the_same_pitches() {
        let score = LyToIrAdapter::new()
            .convert_str(r#"\relative { \repeat unfold 10 { \repeat unfold 4 { c''4 } } d4 }"#)
            .unwrap();
        let octaves: Vec<i32> = score.parts()[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(n.pitch.octave),
                _ => None,
            })
            .collect();
        assert_eq!(octaves.len(), 41);
        assert!(
            octaves[..40].iter().all(|&o| o == octaves[0]),
            "{octaves:?}"
        );
        assert_eq!(octaves[40], octaves[0], "d4 is relative to the last c");
    }

    /// `\repeat unfold N { … }` writes the body out N times (was emitted once,
    /// dropping N−1 copies).
    #[test]
    fn test_repeat_unfold_emits_n_copies() {
        let adapter = LyToIrAdapter::new();
        let score = adapter
            .convert_str(r#"{ \time 2/4 \repeat unfold 3 { c'16 d' e' f' } }"#)
            .unwrap();
        let part = &score.parts()[0];
        let steps: Vec<PitchStep> = part
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(n.pitch.step),
                _ => None,
            })
            .collect();
        assert_eq!(steps.len(), 12, "3 unfolded copies of 4 notes = 12");
        // The C–D–E–F pattern repeats three times.
        for chunk in steps.chunks(4) {
            assert_eq!(
                chunk,
                [PitchStep::C, PitchStep::D, PitchStep::E, PitchStep::F]
            );
        }
    }
}

/// Trust boundary: malformed LilyPond must never panic the parser.
#[cfg(test)]
mod boundary_tests {
    use crate::adapters::ly_to_ir::LyToIrAdapter;
    use crate::adapters::ToIrAdapter;

    #[test]
    fn zero_denominator_duration_scale_does_not_panic() {
        let adapter = LyToIrAdapter::new();
        // *N/0 used to panic in Frac::new (zero denominator)
        let _ = adapter.convert_str("{ c4*1/0 }");
        let _ = adapter.convert_str("{ c4*0/0 }");
    }
}

/// Regression (review R2): parts containing only *real* rests are genuine
/// (resting) instrument parts, not Dynamics lanes — they must not be merged
/// away (acid tests 41b/41f/43g lost 100% of content).
#[cfg(test)]
mod rest_only_parts {
    use crate::adapters::ly_to_ir::LyToIrAdapter;
    use crate::adapters::ToIrAdapter;

    #[test]
    fn all_rest_part_survives_next_to_pitched_part() {
        let score = LyToIrAdapter::new()
            .convert_str(r#"\score { << \new Staff { c'1 c'1 } \new Staff { r1 r1 } >> }"#)
            .unwrap();
        assert_eq!(
            score.parts().len(),
            2,
            "resting part must not be merged away"
        );
    }

    #[test]
    fn score_of_only_rest_parts_survives() {
        let score = LyToIrAdapter::new()
            .convert_str(
                r#"\score { << \new Staff { \time 4/4 r1 } \new Staff { \time 4/4 r1 } \new Staff { \time 4/4 r1 } >> }"#,
            )
            .unwrap();
        assert_eq!(
            score.parts().len(),
            3,
            "all-rest score must keep every part"
        );
    }
}

#[cfg(test)]
mod transposition {
    use crate::adapters::ir_to_ly::IrToLyAdapter;
    use crate::adapters::ly_to_ir::LyToIrAdapter;
    use crate::adapters::{FromIrAdapter, ToIrAdapter};
    use crate::ir::measure::Transpose;

    fn read(src: &str) -> (Option<Transpose>, usize) {
        let score = LyToIrAdapter::new().convert_str(src).unwrap();
        let m = &score.parts()[0].measures;
        let t = m[0].attributes.as_ref().and_then(|a| a.transpose);
        let notes = m
            .iter()
            .flat_map(|m| &m.voices)
            .map(|v| v.elements.len())
            .sum();
        (t, notes)
    }

    #[test]
    fn a_transposing_instrument_is_read_and_written() {
        let t = |diatonic, chromatic, octave_change| Transpose {
            diatonic,
            chromatic,
            octave_change,
        };
        for (pitch, want) in [
            ("bes", t(-1, -2, 0)),
            ("f", t(-4, -7, 0)),
            ("c''", t(0, 0, 1)),
            ("bes,", t(-1, -2, -1)),
        ] {
            let src =
                format!(r"\language nederlands {{ \transposition {pitch} c''4 d'' e'' f'' }}");
            // The pitch is no note.
            assert_eq!(read(&src), (Some(want), 4), "{src}");
            assert_eq!(Transpose::from_sounding_c(&want.sounding_c()), want);
            let ly = IrToLyAdapter::new()
                .convert(&LyToIrAdapter::new().convert_str(&src).unwrap())
                .unwrap();
            assert!(ly.contains(&format!("\\transposition {pitch}\n")), "{ly}");
            assert_eq!(read(&ly), (Some(want), 4), "{ly}");
        }
    }
}

#[test]
fn builtins_are_sorted_for_binary_search() {
    let names = super::builtins::BUILTINS;
    assert!(names.windows(2).all(|w| w[0] < w[1]));
}

/// Epic M, M5: LilyPond constructs that were read wrong without a word.
mod m5 {
    use crate::adapters::ly_to_ir::LyToIrAdapter;
    use crate::adapters::ToIrAdapter;
    use crate::ir::articulation::Placement;
    use crate::ir::duration::Frac;
    use crate::ir::note::VoiceElement;
    use crate::ir::score::Score;

    fn read(src: &str) -> Score {
        LyToIrAdapter::new().convert_str(src).expect("reads")
    }

    /// Every element of the first part as (kind, pitch or "", length, grace).
    fn elements(score: &Score) -> Vec<(String, String, Frac, bool)> {
        score.parts()[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .map(|e| match e {
                VoiceElement::Note(n) => (
                    "note".into(),
                    n.pitch.to_string(),
                    n.duration.actual_duration(),
                    n.is_grace,
                ),
                VoiceElement::Chord(c) => (
                    "chord".into(),
                    c.notes.iter().map(|n| n.pitch.to_string()).collect(),
                    c.duration.actual_duration(),
                    c.notes[0].is_grace,
                ),
                VoiceElement::Rest(r) => (
                    "rest".into(),
                    String::new(),
                    r.duration.actual_duration(),
                    false,
                ),
            })
            .collect()
    }

    fn bar_lengths(score: &Score) -> Vec<Frac> {
        score.parts()[0]
            .measures
            .iter()
            .map(|m| {
                m.voices
                    .iter()
                    .map(|v| {
                        v.elements
                            .iter()
                            .map(VoiceElement::metric_duration)
                            .sum::<Frac>()
                    })
                    .max()
                    .unwrap_or_default()
            })
            .collect()
    }

    #[test]
    fn partial_takes_its_multiplier() {
        let s = read(r"{ \time 3/4 \partial 8*3 c''8 d'' e'' | f''2. | }");
        assert_eq!(bar_lengths(&s), vec![Frac::new(3, 8), Frac::new(3, 4)]);
    }

    #[test]
    fn time_with_a_beat_structure_keeps_its_signature() {
        let s = read(r"{ \time 3,2 5/8 c''8 d'' e'' f'' g'' }");
        let ts = s.parts()[0].measures[0]
            .attributes
            .as_ref()
            .and_then(|a| a.time.clone());
        assert_eq!(
            ts.map(|t| (t.beats, t.beat_type)),
            Some(("5".to_string(), 8))
        );
    }

    #[test]
    fn after_grace_follows_its_main_note() {
        let s = read(r"{ \afterGrace c'2 { d'16 e' } f'4 g'4 }");
        let e = elements(&s);
        assert_eq!(
            (e[0].1.as_str(), e[0].2, e[0].3),
            ("C4", Frac::new(1, 2), false)
        );
        assert!(e[1].3 && e[2].3, "the block's notes are graces: {e:?}");
        assert_eq!(bar_lengths(&s), vec![Frac::from_integer(1)]);
        // With LilyPond's optional fraction too.
        let s = read(r"{ \afterGrace 7/8 c'2 { d'16 } f'2 }");
        assert_eq!(bar_lengths(&s), vec![Frac::from_integer(1)]);
    }

    #[test]
    fn grace_chords_are_chords_that_take_no_time() {
        let s = read(r"{ \grace <d' f'>8 c'4 d'4 e'2 }");
        let e = elements(&s);
        assert_eq!((e[0].0.as_str(), e[0].3), ("chord", true));
        assert_eq!(bar_lengths(&s), vec![Frac::from_integer(1)]);
        let s = read(r"{ \grace { <d' f'>16 e' } c'1 }");
        let e = elements(&s);
        assert_eq!((e[0].0.as_str(), e[1].0.as_str()), ("chord", "note"));
        assert!(e[0].3 && e[1].3);
    }

    #[test]
    fn grace_notes_keep_their_marks() {
        let s = read(r"{ \grace { c''16[( d''] } c''1) }");
        let VoiceElement::Note(n) = &s.parts()[0].measures[0].voices[0].elements[0] else {
            panic!("a grace note");
        };
        assert!(!n.beams.is_empty() && !n.slurs.is_empty());
    }

    #[test]
    fn single_note_tremolo_is_one_note() {
        let s = read(r"{ \repeat tremolo 8 c'32 d'4 \repeat tremolo 4 { e'16 } f'4 }");
        let e = elements(&s);
        let names: Vec<&str> = e.iter().map(|x| x.1.as_str()).collect();
        assert_eq!(names, ["C4", "D4", "E4", "F4"]);
        assert!(e.iter().all(|x| x.2 == Frac::new(1, 4)));
        let VoiceElement::Note(c) = &s.parts()[0].measures[0].voices[0].elements[0] else {
            panic!("a note");
        };
        assert_eq!(c.tremolo_marks, 3);
        assert!(s.parts()[0].measures[0].left_barline.is_none(), "no repeat");
    }

    #[test]
    fn two_note_tremolo_alternates_for_its_length() {
        let s = read(r"{ \repeat tremolo 4 { c'16 e' } d'2 }");
        let e = elements(&s);
        assert_eq!(e.len(), 3);
        assert_eq!((e[0].2, e[1].2), (Frac::new(1, 4), Frac::new(1, 4)));
        let notes: Vec<&crate::ir::note::Note> = s.parts()[0].measures[0].voices[0]
            .elements
            .iter()
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(n.as_ref()),
                _ => None,
            })
            .collect();
        assert!(notes[0].two_note_tremolo && notes[0].tremolo_start);
        assert!(notes[1].two_note_tremolo && !notes[1].tremolo_start);
        assert_eq!(notes[0].tremolo_marks, 2);
        assert_eq!(s.parts()[0].measures.len(), 1, "no repeat signs, one bar");
        assert!(s.parts()[0].measures[0].left_barline.is_none());
    }

    #[test]
    fn text_scripts_are_text_directions() {
        let mut s = read(r#"{ c''4^"dolce" d''_"rit." e''-"x" f'' }"#);
        // Each note's marks back on it.
        crate::ir::marks::sink(&mut s);
        let texts: Vec<(String, Placement)> = s.parts()[0].measures[0].voices[0]
            .elements
            .iter()
            .filter_map(|e| match e {
                VoiceElement::Note(n) => n
                    .text_directions
                    .first()
                    .map(|t| (t.text.clone(), t.placement)),
                _ => None,
            })
            .collect();
        assert_eq!(
            texts,
            vec![
                ("dolce".into(), Placement::Above),
                ("rit.".into(), Placement::Below),
                ("x".into(), Placement::Unspecified)
            ]
        );
    }

    #[test]
    fn directions_place_their_marks() {
        let s = read(r"{ c''4^. d''_> e''_\fermata f''^( g'') }");
        let notes: Vec<&crate::ir::note::Note> = s.parts()[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(n.as_ref()),
                _ => None,
            })
            .collect();
        assert_eq!(notes[0].articulations[0].placement, Placement::Above);
        assert_eq!(notes[1].articulations[0].placement, Placement::Below);
        assert!(notes[2].fermata.as_ref().is_some_and(|f| f.inverted));
        assert_eq!(notes[3].slurs[0].placement, Placement::Above);
    }

    #[test]
    fn once_applies_to_one_note() {
        let s = read(r"{ \once \stemUp c''8 d'' e'' f'' }");
        let stems: Vec<String> = s.parts()[0].measures[0].voices[0]
            .elements
            .iter()
            .filter_map(|e| match e {
                VoiceElement::Note(n) => {
                    Some(n.stem_direction.map_or(String::new(), |s| s.to_string()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(stems[0], "up");
        assert!(stems[1..].iter().all(|d| d != "up"), "{stems:?}");
    }

    #[test]
    fn text_marks_are_rehearsal_marks() {
        let s = read(
            r#"{ \mark "Intro" c''4 \mark \markup { \bold "B" } d'' \textMark "slow" e'' \sectionLabel "Coda" f'' }"#,
        );
        let marks: Vec<String> = s.parts()[0]
            .measures
            .iter()
            .flat_map(|m| &m.directions)
            .filter_map(|d| {
                d.rehearsal
                    .as_ref()
                    .map(|r| r.text.clone())
                    .or_else(|| d.text.as_ref().map(|t| t.text.clone()))
            })
            .collect();
        assert_eq!(marks, ["Intro", "B", "slow", "Coda"]);
    }
}

mod m7 {
    use crate::adapters::ly_to_ir::LyToIrAdapter;
    use crate::adapters::ToIrAdapter;

    #[test]
    fn chordmode_reads_beats_rests_scaled_lengths_and_bass() {
        let src = r#"<< \new ChordNames \chordmode { s4 g4:7.9- r4 c1*3/4:m/ees }
                       \new Staff { \time 3/4 g'2. c'2. } >>"#;
        let score = LyToIrAdapter::new().convert_str(src).expect("reads");
        let chords: Vec<_> = score.parts()[0]
            .measures
            .iter()
            .map(|m| {
                m.harmonies
                    .iter()
                    .map(|h| {
                        let bass = h.bass.as_ref().map(|b| (b.step, b.alter));
                        (h.offset, h.root.step, h.kind, h.degrees.len(), bass)
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        let at = |q| crate::ir::duration::Frac::new(q, 4);
        use crate::ir::harmony::ChordKind;
        use crate::ir::pitch::PitchStep;
        let g7 = (at(1), PitchStep::G, ChordKind::Dominant, 1, None);
        let nc = (at(2), PitchStep::C, ChordKind::NoChord, 0, None);
        let cm = (
            at(0),
            PitchStep::C,
            ChordKind::Minor,
            0,
            Some((PitchStep::E, -1.0)),
        );
        assert_eq!(chords, vec![vec![g7, nc], vec![cm]]);
    }
}

mod m7_notes {
    use crate::adapters::ly_to_ir::LyToIrAdapter;
    use crate::adapters::ToIrAdapter;
    use crate::ir::note::VoiceElement;

    #[test]
    fn chord_names_read_as_notes_are_their_roots_only() {
        let src = r#"\new Voice \chordmode { f4:maj7/e g:m7.5-/+bes a2:sus4 }"#;
        let score = LyToIrAdapter::new().convert_str(src).expect("reads");
        let roots: Vec<String> = score.parts()[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Note(n) => Some(format!("{:?}", n.pitch.step)),
                _ => None,
            })
            .collect();
        assert_eq!(roots, ["F", "G", "A"]);
    }
}

mod m4 {
    use crate::adapters::ly_to_ir::LyToIrAdapter;
    use crate::adapters::ToIrAdapter;

    fn no_auto_beam(src: &str) -> Vec<bool> {
        let score = LyToIrAdapter::new().convert_str(src).expect("reads");
        score.parts()[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| e.notes().first().map(|n| n.no_auto_beam))
            .collect()
    }

    #[test]
    fn no_beam_and_auto_beaming_are_read() {
        assert_eq!(
            no_auto_beam(r"{ c''8 d''\noBeam <e'' g''>8\noBeam f''8 }"),
            [false, true, true, false]
        );
        assert_eq!(
            no_auto_beam(r"{ c''8 \set autoBeaming = ##f d''8 \set autoBeaming = ##t e''8 }"),
            [false, true, false]
        );
    }

    #[test]
    fn the_reader_keeps_only_the_sources_stems_and_beams() {
        let score = LyToIrAdapter::new()
            .convert_str(r"{ c''8 d'' \stemUp e''[ f''] }")
            .expect("reads");
        let notes: Vec<_> = score.parts()[0].measures[0].voices[0]
            .elements
            .iter()
            .map(|e| {
                let n = &e.notes()[0];
                (n.stem_direction.map_or("", |s| s.as_str()), n.beams.len())
            })
            .collect();
        let stems: Vec<&str> = notes.iter().map(|n| n.0).collect();
        let beams: Vec<usize> = notes.iter().map(|n| n.1).collect();
        assert_eq!(stems, ["", "", "up", "up"]);
        assert_eq!(beams, [0, 0, 1, 1]);
    }
}

#[cfg(test)]
/// `\relative` as LilyPond scopes it: its own music only, from its start
/// pitch (without one, the first note is absolute), and an outer
/// `\relative` goes on past a nested one from its own pitch. lytk left
/// relative mode on after the block: on Mutopia, absolute variables defined
/// after a relative one climbed two octaves a note, past octave 127.
mod relative_scope {
    use crate::adapters::ly_to_ir::LyToIrAdapter;
    use crate::adapters::ToIrAdapter;
    use crate::ir::note::VoiceElement;

    /// The MIDI numbers of every note (chords' too), part by part, bar by
    /// bar, voice by voice.
    fn midis(src: &str) -> Vec<i32> {
        let score = LyToIrAdapter::new().convert_str(src).expect("reads");
        score
            .parts()
            .iter()
            .flat_map(|p| &p.measures)
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .flat_map(VoiceElement::notes)
            .map(|n| n.pitch.midi_number())
            .collect()
    }

    #[test]
    fn relative_ends_with_its_music() {
        // e' after the block is absolute: E4, not an E two octaves above c''
        assert_eq!(midis(r"{ \relative c'' { c4 } e'4 }"), [72, 64]);
        assert_eq!(midis(r"\new Staff { \relative c'' { c4 } e'4 }"), [72, 64]);
        assert_eq!(midis(r"<< \relative c'' { c4 } { e'4 } >>"), [72, 64]);
        assert_eq!(
            midis("a = \\relative c'' { c4 }\nb = { e'4 }\n{ \\a \\b }"),
            [72, 64]
        );
        // Mutopia's shape: an absolute variable after a relative one
        assert_eq!(
            midis("a = \\relative c'' { c4 }\nb = { d''4 d''4 d''4 }\n{ \\b }"),
            [74, 74, 74]
        );
    }

    #[test]
    fn relative_without_a_start_pitch_reads_its_first_note_absolute() {
        // LilyPond's `\relative` without a pitch is `\relative f`
        assert_eq!(midis(r"\relative { c''4 g' }"), [72, 79]);
        assert_eq!(midis(r"\relative { b4 c }"), [59, 60]);
        assert_eq!(
            midis("a = \\relative c'' { c4 }\nb = \\relative { e'4 }\n{ \\a \\b }"),
            [72, 64]
        );
    }

    #[test]
    fn nested_relative_passes_the_outer_pitch_through() {
        // d4 follows c4, not the inner g (LilyPond's relative callback of
        // already-relative music returns the pitch it was given)
        assert_eq!(
            midis(r"\relative c' { c4 \relative c''' { g4 } d4 }"),
            [60, 79, 62]
        );
    }

    #[test]
    fn relative_reads_simultaneous_music_contexts_and_variables() {
        // whatever music follows \relative is relative: absolute, these are 48, 52
        assert_eq!(midis(r"\relative c' << { c4 } { e4 } >>"), [60, 64]);
        assert_eq!(midis(r"\relative c' \new Staff { c4 e }"), [60, 64]);
        assert_eq!(midis("m = { c4 e }\n\\relative c' \\m"), [60, 64]);
        // one note or chord is music too; the d after it is absolute
        assert_eq!(midis(r"{ \relative c' e' d }"), [76, 50]);
        assert_eq!(midis(r"{ \relative c' <c e g> d }"), [60, 64, 67, 50]);
    }

    /// `d='` checks the octave: in relative mode the note goes where the
    /// check says (LilyPond warns when it differs) and the music goes on from
    /// there; in absolute mode it changes nothing. The values are what
    /// LilyPond 2.22's `\displayLilyMusic` prints.
    #[test]
    fn an_octave_check_puts_a_relative_note_where_it_says() {
        assert_eq!(midis(r"\relative c'' { c4 g'' d=' e }"), [72, 91, 62, 64]);
        assert_eq!(midis(r"\relative c' { c'!='4 d }"), [60, 62]);
        // in a chord the note moves, and the next note follows the chord's first
        assert_eq!(midis(r"\relative c' { <c e g=''> c }"), [60, 64, 79, 60]);
        assert_eq!(midis(r"{ d'=''4 e }"), [62, 52]);
        // the grammar takes these for assignments: the note was lost
        // (Bach's BWV 829 and 817 on Mutopia)
        assert_eq!(
            midis("\\relative c' { c4 | % bar 2\na='8 b }"),
            [60, 69, 71]
        );
        assert_eq!(midis("\\relative c' { s2. * 2\n | gis=4 a }"), [56, 57]);
    }

    /// `\octaveCheck c''` is no note: in relative mode the music goes on
    /// from its pitch, in absolute mode nothing.
    #[test]
    fn octave_check_command_resets_the_relative_pitch() {
        assert_eq!(
            midis(r"\relative c' { c4 \octaveCheck c'' d e }"),
            [60, 74, 76]
        );
        assert_eq!(midis(r"{ c'4 \octaveCheck c'' d'4 }"), [60, 62]);
    }
}

/// What LilyCorpus's check against LilyPond's own MIDI found on Mutopia's
/// scores (lilycorpus `render`, 2026-11-27): music that was read once, not at
/// all, or at the wrong pitch.
mod mutopia_reading {
    use crate::adapters::ly_to_ir::LyToIrAdapter;
    use crate::adapters::ToIrAdapter;
    use crate::ir::note::VoiceElement;
    use crate::ir::score::Score;

    fn read(src: &str) -> Score {
        LyToIrAdapter::new().convert_str(src).expect("reads")
    }

    /// The MIDI numbers of every note of every part, in reading order.
    fn pitches(src: &str) -> Vec<i32> {
        read(src)
            .parts()
            .iter()
            .flat_map(|p| &p.measures)
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .flat_map(VoiceElement::notes)
            .map(|n| n.pitch.midi_number())
            .collect()
    }

    #[test]
    fn a_repeat_of_a_variable_keeps_its_music() {
        // \repeat volta 2 \theme: the theme was skipped as an unknown word
        let src = "theme = { c'4 d' }\n{ \\repeat volta 2 \\theme e'2 }";
        assert_eq!(pitches(src), [60, 62, 64]);
        let src = "theme = { c'4 d' }\n{ \\repeat unfold 2 \\theme }";
        assert_eq!(pitches(src), [60, 62, 60, 62]);
    }

    #[test]
    fn unfold_repeats_a_single_note_a_chord_or_relative_music() {
        assert_eq!(pitches(r"{ \repeat unfold 4 c'8 }"), [60, 60, 60, 60]);
        assert_eq!(pitches(r"{ \repeat unfold 2 <c' e'>4 }"), [60, 64, 60, 64]);
        assert_eq!(
            pitches(r"{ \repeat unfold 2 \relative c' { c4 d } }"),
            [60, 62, 60, 62]
        );
    }

    #[test]
    fn a_repeat_that_is_the_music_of_a_score_is_read() {
        assert_eq!(
            pitches(r"\score { \repeat unfold 2 { c'4 d' } \layout { } }"),
            [60, 62, 60, 62]
        );
        assert_eq!(pitches(r"\score { \repeat volta 2 { c'4 d' } }"), [60, 62]);
    }

    #[test]
    fn transpose_applies_to_the_music_of_a_variable() {
        let m = "m = { c'4 d' }\n";
        assert_eq!(pitches(&format!(r"{m}{{ \transpose c' c \m }}")), [48, 50]);
        assert_eq!(pitches(&format!(r"{m}{{ \transpose c' f, \m }}")), [41, 43]);
        // A variable that is a whole staff
        let s = "s = \\new Staff { c'4 d' }\n";
        assert_eq!(
            pitches(&format!(r"{s}\score {{ << \transpose c' c \s >> }}")),
            [48, 50]
        );
        // Not twice: the music of a variable read again under \relative
        let r = "r = { c4 d }\n";
        assert_eq!(
            pitches(&format!(r"{r}\relative c' {{ \transpose c c' \r }}")),
            [72, 74]
        );
    }

    #[test]
    fn a_staffs_commands_between_its_simultaneous_music_are_its_own() {
        // Mutopia's shamisen pieces: \new Staff << \time … \transposition c \music >>
        let src = "m = { c''4 d'' e'' f'' }\n\\score { \\new Staff << \\time 2/4 \\transposition c \\m >> }";
        let score = read(src);
        let measures = &score.parts()[0].measures;
        let attributes = measures[0].attributes.as_ref().expect("attributes");
        assert!(attributes.transpose.is_some(), "{attributes:?}");
        let time = attributes.time.as_ref().expect("a time signature");
        assert_eq!((time.beats.as_str(), time.beat_type), ("2", 4));
        assert_eq!(measures.len(), 2, "2/4: four quarters are two bars");
        assert_eq!(pitches(src), [72, 74, 76, 77]); // written pitches; MIDI sounds them an octave down
    }
}

/// `\set Timing.measurePosition`: where the bar in progress stands, which
/// moves the bar lines after it, as `\partial` does.
mod measure_position {
    use crate::adapters::ly_to_ir::LyToIrAdapter;
    use crate::adapters::ToIrAdapter;
    use crate::ir::duration::Frac;
    use crate::ir::note::VoiceElement;
    use crate::ir::score::Score;

    fn read(src: &str) -> Score {
        LyToIrAdapter::new().convert_str(src).expect("reads")
    }

    /// Each bar of the first part: its longest voice's length.
    fn bar_lengths(score: &Score) -> Vec<Frac> {
        score.parts()[0]
            .measures
            .iter()
            .map(|m| {
                m.voices
                    .iter()
                    .map(|v| {
                        v.elements
                            .iter()
                            .map(VoiceElement::metric_duration)
                            .sum::<Frac>()
                    })
                    .max()
                    .unwrap_or_default()
            })
            .collect()
    }

    /// Each bar of the first part: each staff's end, from its longest voice.
    fn staff_ends(score: &Score) -> Vec<Vec<Frac>> {
        let part = &score.parts()[0];
        part.measures
            .iter()
            .map(|m| {
                (1..=part.staves.max(1))
                    .map(|staff| {
                        m.voices
                            .iter()
                            .filter(|v| v.elements.first().is_some_and(|e| e.staff() == staff))
                            .map(|v| {
                                v.elements
                                    .iter()
                                    .map(VoiceElement::metric_duration)
                                    .sum::<Frac>()
                            })
                            .max()
                            .unwrap_or_default()
                    })
                    .collect()
            })
            .collect()
    }

    fn q(n: i64, d: i64) -> Frac {
        Frac::new(n, d)
    }

    #[test]
    fn a_negative_position_leaves_that_much_of_the_bar() {
        // `-1/4` after one beat of 3/4: one beat left, so the bar is two.
        let s = read(
            r"{ \time 3/4 c'4 \set Timing.measurePosition = #(ly:make-moment -1/4) d'4 | e'2. }",
        );
        assert_eq!(bar_lengths(&s), vec![q(1, 2), q(3, 4)]);
        // The same in the two-number form, set in the Score context.
        let s = read(
            r"{ \time 3/4 c'4 \set Score.measurePosition = #(ly:make-moment -1 4) d'4 | e'2. }",
        );
        assert_eq!(bar_lengths(&s), vec![q(1, 2), q(3, 4)]);
    }

    #[test]
    fn a_positive_position_is_how_far_into_the_bar() {
        // `3/4` after one beat of 4/4: the bar has one beat left.
        let s =
            read(r"{ \time 4/4 c'4 \set Score.measurePosition = #(ly:make-moment 3 4) d'4 | e'1 }");
        assert_eq!(bar_lengths(&s), vec![q(1, 2), q(1, 1)]);
    }

    #[test]
    fn a_zero_position_starts_a_bar() {
        let s = read(r"{ \time 3/4 c'4 \set Timing.measurePosition = #(ly:make-moment 0/4) d'2. }");
        assert_eq!(bar_lengths(&s), vec![q(1, 4), q(3, 4)]);
    }

    #[test]
    fn a_position_at_the_start_is_a_pickup() {
        let s =
            read(r"{ \time 3/4 \set Timing.measurePosition = #(ly:make-moment -1/4) c'4 | d'2. }");
        assert_eq!(bar_lengths(&s), vec![q(1, 4), q(3, 4)]);
        assert!(
            s.parts()[0].measures[0].implicit,
            "the pickup is not counted"
        );
    }

    #[test]
    fn a_position_out_of_reach_is_read_without_a_panic() {
        for moment in [
            "1 0",
            "-1/0",
            "4294967295 1",
            "-4294967295 1",
            "1 4294967295",
            "4294967295 4294967291",
            "-4294967295 4294967291",
        ] {
            let src = format!(
                r"{{ \time 3/4 c'4 \set Timing.measurePosition = #(ly:make-moment {moment}) d'4 e'2. f'2. }}"
            );
            let score = read(&src);
            assert!(!score.parts()[0].measures.is_empty(), "{src}");
        }
        // A large denominator in the position and in the music before it:
        // the grid's arithmetic overflowed before the position was bounded.
        let src = r"{ \time 4294967279/4 c'4*1/4294967273 \set Timing.measurePosition = #(ly:make-moment 1 4294967291) d'4 e'2. }";
        let _ = LyToIrAdapter::new().convert_str(src);
    }

    #[test]
    fn a_bar_line_out_of_reach_is_left_out_without_a_panic() {
        // Odd denominators just inside the reader's limits, in the meter, a
        // tuplet, a scaled note and the bar line: the grid's sums passed
        // `i64`, and `\partial` panicked as the position did.
        for bar_line in [
            r"\partial 4*1/16777213",
            r"\set Timing.measurePosition = #(ly:make-moment 1 16777213)",
            r"\set Timing.measurePosition = #(ly:make-moment -1 16777213)",
            r"\set Timing.measurePosition = #(ly:make-moment 16777215 16777216)",
        ] {
            let src = format!(
                r"{{ \time 16777213/4 \tuplet 16777201/4 {{ c'4*1/16777199 }} {bar_line} d'4 {bar_line} e'2. }}"
            );
            let _ = LyToIrAdapter::new().convert_str(&src);
        }
    }

    #[test]
    fn a_second_ending_that_sets_the_position_keeps_the_staves_in_line() {
        // Mutopia's Für Elise (Beethoven, WoO 59, Mutopia-2015/08/18-931),
        // cut down: the second ending runs across a hidden bar line and
        // sets the position so the next section starts on a bar line. The
        // hands were out of line from there on.
        let s = read(
            r#"\new PianoStaff <<
  \new Staff \relative c'' {
    \time 3/8
    \repeat volta 2 { \partial 8 e16 dis | e16 b d c a8 }
    \alternative { { a4 } { a8 \bar "" r16 b \set Timing.measurePosition = #(ly:make-moment -1/8) c16 d } }
    e8. g,16 f' e | d4.
  }
  \new Staff \relative c {
    \clef bass \time 3/8
    \repeat volta 2 { \partial 8 r8 | a16 e' a r r8 }
    \alternative { { a,16 e' a r } { a,16[ e' \bar "" a16] r \set Timing.measurePosition = #(ly:make-moment -1/8) r8 } }
    c,16 g' c r r8 | g,16 g' b r r8
  }
>>"#,
        );
        let ends = staff_ends(&s);
        for (i, bar) in ends.iter().enumerate() {
            assert!(
                bar.windows(2).all(|w| w[0] == w[1]),
                "bar {i}'s staves end at {bar:?}: {ends:?}"
            );
        }
        // The section after the ending starts on a bar line: its two bars
        // are whole.
        let lengths = bar_lengths(&s);
        assert_eq!(lengths[lengths.len() - 2..], [q(3, 8), q(3, 8)]);
    }
}

/// `\parallelMusic`: music written bar by bar for several voices, its bars
/// dealt to the voices it names in turn. Each case's expected music is what
/// LilyPond 2.26 makes of it (`\displayLilyMusic`).
mod parallel_music {
    use crate::adapters::ly_to_ir::LyToIrAdapter;
    use crate::adapters::ToIrAdapter;
    use crate::diagnostics::Diagnostic;
    use crate::ir::duration::Frac;
    use crate::ir::note::{StemDirection, VoiceElement};
    use crate::ir::score::Score;

    fn read(src: &str) -> Score {
        LyToIrAdapter::new().convert_str(src).expect("reads")
    }

    fn notes(src: &str) -> Vec<crate::ir::note::Note> {
        read(src)
            .parts()
            .iter()
            .flat_map(|p| &p.measures)
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .flat_map(VoiceElement::notes)
            .cloned()
            .collect()
    }

    /// The MIDI numbers of every note, in reading order.
    fn pitches(src: &str) -> Vec<i32> {
        notes(src).iter().map(|n| n.pitch.midi_number()).collect()
    }

    fn lengths(src: &str) -> Vec<Frac> {
        notes(src)
            .iter()
            .map(|n| n.duration.actual_duration())
            .collect()
    }

    fn warnings(src: &str) -> Vec<Diagnostic> {
        LyToIrAdapter::new()
            .read_str(src)
            .expect("reads")
            .diagnostics
            .into_iter()
            .filter(|d| d.code == "parallel-music")
            .collect()
    }

    const BARS: &str = "\\parallelMusic #'(vA vB) { c'4 d' | e'4 f' | g'4 a' | b'4 c'' | }\n";

    #[test]
    fn its_bars_go_to_the_voices_in_turn() {
        assert_eq!(pitches(&format!(r"{BARS}{{ \vA }}")), [60, 62, 67, 69]);
        assert_eq!(pitches(&format!(r"{BARS}{{ \vB }}")), [64, 65, 71, 72]);
    }

    #[test]
    fn it_is_no_music_of_its_own() {
        // The block used to be read as a movement: its bars one after the
        // other, in one voice.
        let scores = LyToIrAdapter::new()
            .convert_str_multi(&format!(r"{BARS}{{ \vA }}"))
            .unwrap();
        assert_eq!(scores.len(), 1);
    }

    #[test]
    fn the_voices_may_be_a_symbol_list() {
        let src = "\\parallelMusic vA,vB { c'2 | d' | e'8 | f' | }\n";
        assert_eq!(pitches(&format!(r"{src}{{ \vA }}")), [60, 64]);
        assert_eq!(pitches(&format!(r"{src}{{ \vB }}")), [62, 65]);
    }

    #[test]
    fn a_duration_carries_on_in_the_order_written() {
        // d' is a half note, as the c'2 before it in the text; f' an eighth.
        let src = "\\parallelMusic vA,vB { c'2 | d' | e'8 | f' | }\n";
        assert_eq!(
            lengths(&format!(r"{src}{{ \vB }}")),
            [Frac::new(1, 2), Frac::new(1, 8)]
        );
    }

    #[test]
    fn every_voice_starts_from_the_duration_before_the_block() {
        // The second voice's walk went on from the block's last duration:
        // its e' and f' were half notes.
        let src = "\\parallelMusic #'(vA vB) { c' d' | e' f' | g'2 | a'2 | }\n";
        for voice in ["vA", "vB"] {
            assert_eq!(
                lengths(&format!(r"{src}{{ \{voice} }}")),
                [Frac::new(1, 4), Frac::new(1, 4), Frac::new(1, 2)],
                "{voice}"
            );
        }
    }

    #[test]
    fn a_later_block_defines_the_voices_again() {
        let src = format!("{BARS}\\parallelMusic #'(vA vB) {{ c'4 | d'4 | }}\n{{ \\vA }}");
        assert_eq!(pitches(&src), [60]);
    }

    #[test]
    fn relative_inside_it_goes_on_in_the_order_written() {
        // The pitches are made relative before the bars are dealt: vB's c''
        // follows vA's f', and vA's g follows vB's f'''.
        let src = "\\parallelMusic #'(vA vB) {\n  \\relative c' { c4 d e f | c'' d e f | g a b c | g a b c | }\n}\n";
        assert_eq!(
            pitches(&format!(r"{src}{{ \vA }}")),
            [60, 62, 64, 65, 91, 93, 95, 96]
        );
        assert_eq!(
            pitches(&format!(r"{src}{{ \vB }}")),
            [84, 86, 88, 89, 91, 93, 95, 96]
        );
    }

    #[test]
    fn relative_where_a_voice_is_used_goes_on_from_its_own_bars() {
        let src = "\\parallelMusic #'(vA vB) { c4 e | c'4 e | g4 c | g4 c | }\n";
        // Debussy's Clair de lune assigns each voice under \relative.
        assert_eq!(
            pitches(&format!("{src}x = \\relative c' \\vA\n{{ \\x }}")),
            [60, 64, 67, 72]
        );
        assert_eq!(
            pitches(&format!(r"{src}{{ \relative c'' \vB }}")),
            [84, 88, 91, 96]
        );
    }

    #[test]
    fn a_voice_collected_block_by_block_keeps_every_block() {
        // Clair de lune's pattern: each block's voices appended under
        // \relative to what the blocks before them made.
        let src = "\\parallelMusic #'(vA vB) { c4 d | e4 f | }\n\
                   rh = \\relative c' \\vA\n\
                   \\parallelMusic #'(vA vB) { g4 a | b4 c | }\n\
                   rh = { \\rh \\relative c'' \\vA }\n\
                   { \\rh }";
        assert_eq!(pitches(src), [60, 62, 67, 69]);
    }

    #[test]
    fn it_may_stand_in_music() {
        // Alkan's op. 31 defines its voices inside a music variable, each bar
        // its own \relative.
        let src = "music = {\n  \\parallelMusic #'(vA vB) {\n    \\override Staff.TextScript.padding = #0 \\relative c { c4 } |\n    \\override Staff.TextScript.padding = #0 \\relative c { e4 } |\n  }\n}\n";
        assert_eq!(pitches(&format!(r"{src}{{ \vA }}")), [48]);
        assert_eq!(pitches(&format!(r"{src}{{ \vB }}")), [52]);
    }

    #[test]
    fn a_voices_settings_are_its_own() {
        let src = "\\parallelMusic #'(vA vB) { \\stemUp c'4 | d'4 | e'4 | f'4 | }\n";
        let stems = |var: &str| -> Vec<Option<StemDirection>> {
            notes(&format!("{src}{{ \\{var} }}"))
                .iter()
                .map(|n| n.stem_direction)
                .collect()
        };
        assert_eq!(stems("vA"), [Some(StemDirection::Up); 2]);
        assert_eq!(stems("vB"), [None, None]);
    }

    #[test]
    fn an_assignment_of_a_variable_is_that_variable() {
        // `y = \vA` and `y = \relative c' \vA` define y; neither is a
        // movement of its own.
        let src = format!("{BARS}y = \\vA\nz = \\relative c' \\vB\n{{ \\y \\z }}");
        let scores = LyToIrAdapter::new().convert_str_multi(&src).unwrap();
        assert_eq!(scores.len(), 1);
        // vB's octave marks under \relative climb, as in LilyPond.
        assert_eq!(pitches(&src), [60, 62, 67, 69, 76, 89, 107, 132]);
    }

    #[test]
    fn without_bar_checks_it_defines_nothing() {
        let src = "\\parallelMusic #'(vA vB) { c'4 d' }\n";
        assert_eq!(warnings(src).len(), 1, "{:?}", warnings(src));
        let reading = LyToIrAdapter::new()
            .read_str(&format!(r"{src}{{ \vA }}"))
            .unwrap();
        assert!(
            reading
                .diagnostics
                .iter()
                .any(|d| d.code == "unknown-command"),
            "{:?}",
            reading.diagnostics
        );
    }

    #[test]
    fn more_voices_than_the_reader_takes_define_nothing() {
        let names: Vec<String> = (0..65).map(|i| format!("v{}", "x".repeat(i + 1))).collect();
        let src = format!("\\parallelMusic #'({}) {{ c'4 | }}\n", names.join(" "));
        let reading = LyToIrAdapter::new().read_str(&src).unwrap();
        assert!(
            reading
                .diagnostics
                .iter()
                .any(|d| d.code == "unsupported-value"),
            "{:?}",
            reading.diagnostics
        );
    }

    #[test]
    fn a_block_inside_another_is_not_read() {
        let src =
            "\\parallelMusic #'(vA vB) { \\parallelMusic #'(wA wB) { c'4 | d'4 | } e'4 | f'4 | }\n";
        assert_eq!(warnings(src).len(), 1, "{:?}", warnings(src));
        assert_eq!(pitches(&format!(r"{src}{{ \vA }}")), [64]);
    }

    #[test]
    fn every_voices_walk_counts_against_the_reading_bound() {
        // 64 voices of 10,000 bars: each voice's walk passes every bar
        // check, so the reading stops at its bound rather than walking on.
        let names: Vec<String> = (0..64).map(|i| format!("v{}", "x".repeat(i + 1))).collect();
        let src = format!(
            "\\parallelMusic #'({}) {{ {} }}\n",
            names.join(" "),
            "| ".repeat(10_000)
        );
        let started = std::time::Instant::now();
        assert!(LyToIrAdapter::new().read_str(&src).is_err());
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
    }

    #[test]
    fn bars_of_different_lengths_are_reported() {
        assert_eq!(
            warnings("\\parallelMusic #'(vA vB) { c'4 d' | e'4 | }\n").len(),
            1
        );
        assert!(warnings(BARS).is_empty());
        // The last bars may be short, if all are.
        assert!(warnings("\\parallelMusic #'(vA vB) { c'4 d' | e'4 f' | g'4 | a'4 }\n").is_empty());
    }
}

/// A note or chord standing alone as a branch of `<< >>` is music, as a
/// braced one is. The values are what LilyPond 2.26's `\displayLilyMusic`
/// prints.
mod bare_simultaneous_branches {
    use crate::adapters::ly_to_ir::LyToIrAdapter;
    use crate::adapters::ToIrAdapter;
    use crate::ir::lift::lift_to_music;
    use crate::representations::to_note_array;

    /// Every note as (onset in eighths, MIDI number), sorted.
    fn played(src: &str) -> Vec<(u32, u8)> {
        let score = LyToIrAdapter::new().convert_str(src).expect("reads");
        to_note_array(&lift_to_music(&score), 2)
            .notes
            .iter()
            .map(|n| (n.onset, n.pitch))
            .collect()
    }

    #[test]
    fn a_note_beside_a_block_is_read() {
        // Debussy's Clair de lune on Mutopia, bar 14: the left hand's B♭
        assert_eq!(
            played(r"\relative c' { \time 9/8 << bes2. { s8 <f' bes>4 <f bes>2. } >> c4. }"),
            [(0, 58), (1, 65), (1, 70), (3, 65), (3, 70), (9, 60)]
        );
    }

    #[test]
    fn a_chord_as_a_voice_is_read_and_moves_the_relative_pitch() {
        // Grieg's Hjemkomst on Mutopia, bars 43–44: the b after the block
        // goes on from the chord's d (b,), not from gis (b)
        assert_eq!(
            played(r"\relative c' { << { a2 gis } \\ <d e>1 >> b }"),
            [(0, 50), (0, 52), (0, 57), (4, 56), (8, 47)]
        );
        assert_eq!(
            played(r"\relative c' { << <c e>4 \\ g8 >> a }"),
            [(0, 55), (0, 60), (0, 64), (2, 57)]
        );
    }

    #[test]
    fn a_command_in_a_voice_takes_its_arguments() {
        // `bass` and `unfold` are the commands' words, not notes, nor is a
        // grob's name after `\omit`
        let src = r"{ << \clef bass c4 \\ e4 >> << \repeat unfold 2 c'8 \\ e'4 >> }";
        assert_eq!(played(src), [(0, 48), (0, 52), (2, 60), (2, 64), (3, 60)]);
        for src in [
            src,
            r"<< \temporary \omit DynamicText { c'4 } \\ { e'4 } >>",
        ] {
            let diagnostics = LyToIrAdapter::new()
                .read_str(src)
                .expect("reads")
                .diagnostics;
            assert!(diagnostics.is_empty(), "{diagnostics:?}");
        }
    }

    #[test]
    fn a_variable_named_as_a_command_is_the_variable() {
        // Bach's BWV 1087 canons on Mutopia name their voices so
        let src = "voiceOne = { c'4 d' }\nvoiceTwo = { e'2 }\n{ << \\voiceOne \\\\ \\voiceTwo >> }";
        assert_eq!(played(src), [(0, 60), (0, 64), (2, 62)]);
    }

    #[test]
    fn a_voice_takes_the_duration_written_before_it() {
        // Bach's BWV 928 on Mutopia, bar 6: the chord takes the eighth before
        // it, not the quarter before the block, and so does the music after
        assert_eq!(
            played(r"{ c'4 << { d'8 e' } \\ <g' c''> >> f' g' }"),
            [
                (0, 60),
                (2, 62),
                (2, 67),
                (2, 72),
                (3, 64),
                (4, 65),
                (5, 67)
            ]
        );
        assert_eq!(
            played(r"{ c'4 << { d'8 e' } \\ { g' } >> f' g' }"),
            [(0, 60), (2, 62), (2, 67), (3, 64), (4, 65), (5, 67)]
        );
    }

    #[test]
    fn notes_alone_sound_together_in_the_order_written() {
        // each takes the last duration and goes on from the last pitch
        assert_eq!(
            played(r"\relative c' { << c4 e g >> c }"),
            [(0, 60), (0, 64), (0, 67), (2, 72)]
        );
        assert_eq!(
            played(r"\relative c' { << { c4 } e8 >> g }"),
            [(0, 60), (0, 64), (2, 67)]
        );
    }
}

/// Each side of `\\` is simultaneous music: every element on it starts where
/// the side starts, and the side ends where its longest element does. The
/// values are the onsets of LilyPond 2.26's MIDI.
mod simultaneous_voice_sides {
    use crate::adapters::ly_to_ir::LyToIrAdapter;
    use crate::adapters::ToIrAdapter;
    use crate::ir::lift::lift_to_music;
    use crate::representations::to_note_array;

    /// Every note as (onset in eighths, MIDI number), sorted.
    fn played(src: &str) -> Vec<(u32, u8)> {
        let score = LyToIrAdapter::new().convert_str(src).expect("reads");
        let mut notes: Vec<(u32, u8)> = to_note_array(&lift_to_music(&score), 2)
            .notes
            .iter()
            .map(|n| (n.onset, n.pitch))
            .collect();
        notes.sort_unstable();
        notes
    }

    const TOGETHER: [(u32, u8); 10] = [
        (0, 57),
        (0, 61),
        (0, 64),
        (2, 57),
        (2, 62),
        (2, 66),
        (4, 57),
        (4, 61),
        (4, 64),
        (6, 69),
    ];

    #[test]
    fn blocks_on_a_side_start_together() {
        // Gervasio's mandolin sonatas on Mutopia (gimo-141, gimo-149)
        assert_eq!(
            played(r"{ <<{e'4 fis' e'} {cis' d' cis'} \\ {a a a}>> a'4 }"),
            TOGETHER
        );
    }

    #[test]
    fn variables_on_a_side_start_together() {
        let src = "one = { e'4 fis' e' }\ntwo = { cis' d' cis' }\n{ << \\one \\two \\\\ { a4 a a } >> a'4 }";
        assert_eq!(played(src), TOGETHER);
    }

    #[test]
    fn pitches_go_on_in_the_order_written() {
        assert_eq!(
            played(r"\relative c' { << { e4 fis e } { cis d cis } \\ { a a a } >> a'4 }"),
            TOGETHER
        );
    }

    #[test]
    fn a_voice_after_a_block_starts_with_it() {
        // LilyPond's regression test lyric-combine-nullvoice.ly
        assert_eq!(
            played(r"{ << { c'4 d' } \new Voice { e'4 f' } \\ { g2 } >> a'4 }"),
            [(0, 55), (0, 60), (0, 64), (2, 62), (2, 65), (4, 69)]
        );
    }

    #[test]
    fn a_block_after_a_note_and_a_command_starts_with_them() {
        // the side ends with the block, the longer
        assert_eq!(
            played(r"{ << \clef bass e8 { c4 d } \\ g,2 >> f4 }"),
            [(0, 43), (0, 48), (0, 52), (2, 50), (4, 53)]
        );
    }
}

/// `\change Staff = "name"` moves the voice to the named staff of its
/// PianoStaff until the next `\change`, as LilyPond does: its notes and rests
/// are written on that staff, in the same voice.
mod change_staff {
    use crate::adapters::ir_to_mxml::IrToMxmlAdapter;
    use crate::adapters::ly_to_ir::LyToIrAdapter;
    use crate::adapters::{FromIrAdapter, ToIrAdapter};
    use crate::diagnostics::Diagnostic;
    use crate::ir::note::VoiceElement;
    use crate::ir::Score;

    const CU_CL: &str =
        "cu = { \\change Staff = \"upper\" }\ncl = { \\change Staff = \"lower\" }\n";

    /// A piano score of `upper` and a lower staff holding a low G.
    fn piano(upper: &str) -> String {
        format!(
            "{CU_CL}\\score {{ \\new PianoStaff << \\new Staff = \"upper\" {upper}\n\
             \\new Staff = \"lower\" {{ \\clef bass g,1 }} >> }}"
        )
    }

    fn score(src: &str) -> Score {
        LyToIrAdapter::new().convert_str(src).expect("reads")
    }

    /// Every note as (MIDI number, staff), sorted.
    fn staves(src: &str) -> Vec<(i32, u8)> {
        let score = score(src);
        let mut notes: Vec<(i32, u8)> = score
            .parts()
            .iter()
            .flat_map(|p| &p.measures)
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .flat_map(VoiceElement::notes)
            .map(|n| (n.pitch.midi_number(), n.staff))
            .collect();
        notes.sort_unstable();
        notes
    }

    /// The staff of every written rest, in reading order.
    fn rest_staves(src: &str) -> Vec<u8> {
        score(src)
            .parts()
            .iter()
            .flat_map(|p| &p.measures)
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.elements)
            .filter_map(|e| match e {
                VoiceElement::Rest(r) if !r.is_spacer => Some(r.staff),
                _ => None,
            })
            .collect()
    }

    fn warnings(src: &str) -> Vec<Diagnostic> {
        LyToIrAdapter::new()
            .read_str(src)
            .expect("reads")
            .diagnostics
            .into_iter()
            .filter(|d| d.code == "change-staff")
            .collect()
    }

    #[test]
    fn a_voice_moves_to_the_named_staff() {
        let src = piano(r#"{ c''4 \change Staff = "lower" c4 \change Staff = "upper" d''4 r4 }"#);
        assert_eq!(staves(&src), [(43, 2), (48, 2), (72, 1), (74, 1)]);
    }

    #[test]
    fn through_variables() {
        // Debussy's Clair de lune on Mutopia defines `\cu` and `\cl` so.
        assert_eq!(
            staves(&piano(r"{ c''4 \cl c4 \cu d''4 r4 }")),
            [(43, 2), (48, 2), (72, 1), (74, 1)]
        );
    }

    #[test]
    fn inside_relative() {
        assert_eq!(
            staves(&piano(r"\relative c'' { c4 \cl c,, \cu d'' r }")),
            [(43, 2), (48, 2), (72, 1), (74, 1)]
        );
    }

    #[test]
    fn it_stays_there_until_the_next_change() {
        assert_eq!(
            staves(&piano(r"{ c''4 \cl c4 d4 \cu e''4 }")),
            [(43, 2), (48, 2), (50, 2), (72, 1), (76, 1)]
        );
    }

    #[test]
    fn rests_move_too() {
        assert_eq!(rest_staves(&piano(r"{ c''4 \cl r4 \cu r4 d''4 }")), [2, 1]);
    }

    #[test]
    fn a_variable_used_after_a_change_is_on_that_staff() {
        let src = format!("m = {{ c4 d4 }}\n{}", piano(r"{ c''4 \cl \m \cu e''4 }"));
        assert_eq!(staves(&src), [(43, 2), (48, 2), (50, 2), (72, 1), (76, 1)]);
    }

    #[test]
    fn a_change_inside_a_variable_lasts_after_it() {
        let src = format!(
            "down = {{ \\change Staff = \"lower\" c4 d4 }}\n{}",
            piano(r"{ \down e4 \cu f''4 }")
        );
        assert_eq!(staves(&src), [(43, 2), (48, 2), (50, 2), (52, 2), (77, 1)]);
    }

    #[test]
    fn a_branch_of_a_simultaneous_block_moves_alone() {
        // Each side of `\\` is a Voice of its own: the voice after the block
        // is where it was.
        assert_eq!(
            staves(&piano(r"{ << { c''4 \cl c4 } \\ { e'2 } >> d''2 }")),
            [(43, 2), (48, 2), (64, 1), (72, 1), (74, 1)]
        );
    }

    #[test]
    fn voices_opened_after_a_change_start_on_that_staff() {
        // LilyPond makes them in the staff the voice is on.
        assert_eq!(
            staves(&piano(r"{ c''4 \cl << { c4 } \\ { e,4 } >> d4 \cu e''4 }")),
            [(40, 2), (43, 2), (48, 2), (50, 2), (72, 1), (76, 1)]
        );
    }

    #[test]
    fn music_before_a_change_inside_a_variable_stays_on_the_voices_staff() {
        let src = format!(
            "{CU_CL}m = {{ c''4 \\cl c4 \\cu d''2 }}\n{}",
            piano(r"{ \m }")
        );
        assert_eq!(staves(&src), [(43, 2), (48, 2), (72, 1), (74, 1)]);
    }

    #[test]
    fn a_change_in_parallel_music_is_its_voices_alone() {
        // Debussy's Clair de lune on Mutopia: the upper voice's `\cl … \cu`
        // left the lower voice's bars on the upper staff.
        let src = format!(
            "{CU_CL}\\parallelMusic #'(up down) {{ c''4 \\cl c4 \\cu d''2 | g,1 | }}\n\
             \\score {{ \\new PianoStaff << \\new Staff = \"upper\" \\up\n\
             \\new Staff = \"lower\" {{ \\clef bass \\down }} >> }}"
        );
        assert_eq!(staves(&src), [(43, 2), (48, 2), (72, 1), (74, 1)]);
    }

    #[test]
    fn a_staff_named_after_a_comment_is_found() {
        // The grammar leaves the name out of the `\new` node there.
        let src = format!(
            "{CU_CL}\\score {{ \\new PianoStaff << \\new Staff = \"upper\" {{ c''4 \\cl c4 \\cu d''2 }}\n\
             %% left hand\n\\new Staff = \"lower\" {{ \\clef bass g,1 }} >> }}"
        );
        assert_eq!(staves(&src), [(43, 2), (48, 2), (72, 1), (74, 1)]);
        assert!(warnings(&src).is_empty());
    }

    #[test]
    fn a_voice_name_after_a_comment_is_no_note() {
        // Knjze's study no. VI on Mutopia: `\new Voice = C` was a low C.
        let src = "\\new Staff << \\new Voice = A { e''1 }\n% bass\n\\new Voice = C { a1 } >>";
        assert_eq!(staves(src), [(57, 1), (76, 1)]);
    }

    #[test]
    fn a_staff_named_with_an_instrument_name_is_found() {
        let src = format!(
            "{CU_CL}\\score {{ \\new PianoStaff << \\new Staff = \"upper\" {{ c''4 \\cl c4 \\cu d''2 }}\n\
             \\new Staff = \"lower\" \\with {{ instrumentName = \"Left\" }} {{ \\clef bass g,1 }} >> }}"
        );
        assert_eq!(staves(&src), [(43, 2), (48, 2), (72, 1), (74, 1)]);
    }

    #[test]
    fn an_unnamed_staff_used_in_a_named_one_is_that_staff() {
        // Beethoven's Appassionata on Mutopia (LVB_Sonate_57_2)
        let src = format!(
            "{CU_CL}upper = \\context Staff {{ c''4 \\cl c4 \\cu d''2 }}\n\
             lower = \\context Staff {{ \\clef bass g,1 }}\n\
             \\score {{ \\context PianoStaff <<\n\
             \\context Staff = \"upper\" << \\upper >>\n\
             \\context Staff = \"lower\" << \\lower >> >> }}"
        );
        assert_eq!(staves(&src), [(43, 2), (48, 2), (72, 1), (74, 1)]);
        assert!(warnings(&src).is_empty());
    }

    #[test]
    fn a_staff_of_spacers_takes_the_music_moved_to_it() {
        // LilyPond's regression test beam-cross-staff-auto-knee.ly
        let src = r#"\context PianoStaff <<
            \new Staff = "up" { b'8[ \change Staff = "down" d8] c'8[ \change Staff = "up" c''8] r2 }
            \new Staff = "down" { \clef bass s1 } >>"#;
        assert_eq!(staves(src), [(50, 2), (60, 2), (71, 1), (72, 1)]);
        assert!(warnings(src).is_empty());
        assert_eq!(score(src).parts()[0].staves, 2);
    }

    #[test]
    fn a_change_to_a_staff_the_group_lacks_is_reported() {
        let src = piano(r#"{ c''4 \change Staff = "nowhere" c'4 d''2 }"#);
        assert_eq!(staves(&src), [(43, 2), (60, 1), (72, 1), (74, 1)]);
        assert_eq!(warnings(&src).len(), 1);
    }

    #[test]
    fn a_change_outside_a_staff_group_is_reported() {
        let src = r#"\score { << \new Staff = "a" { c'4 \change Staff = "b" d'4 e'2 }
                      \new Staff = "b" { c1 } >> }"#;
        assert_eq!(staves(src), [(48, 1), (60, 1), (62, 1), (64, 1)]);
        assert_eq!(warnings(src).len(), 1);
    }

    #[test]
    fn music_xml_writes_the_staff_on_each_note() {
        let score = score(&piano(r"{ c''4 \cl c4 \cu d''4 r4 }"));
        let xml = IrToMxmlAdapter::new().convert(&score).expect("writes");
        // (step, octave, staff) of each pitched note, in the order written.
        let notes: Vec<(String, String, String)> = xml
            .split("<note")
            .skip(1)
            .filter(|n| n.contains("<pitch>"))
            .map(|n| {
                let get = |tag: &str| {
                    let open = format!("<{tag}>");
                    let start = n.find(&open).expect(tag) + open.len();
                    let end = start + n[start..].find('<').unwrap();
                    n[start..end].to_string()
                };
                (get("step"), get("octave"), get("staff"))
            })
            .collect();
        let want = [
            ("C", "5", "1"),
            ("C", "3", "2"),
            ("D", "5", "1"),
            ("G", "2", "2"),
        ];
        let want: Vec<(String, String, String)> = want
            .iter()
            .map(|(s, o, st)| (s.to_string(), o.to_string(), st.to_string()))
            .collect();
        assert_eq!(notes, want);
        // The moved note stays in its voice.
        let moved = xml.split("<note").nth(2).unwrap();
        assert!(moved.contains("<voice>1</voice>"), "{moved}");
    }
}
