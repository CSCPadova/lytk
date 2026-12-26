//! Utility functions for LilyPond emission.

use crate::ir::Part;

/// Escape a string for embedding in a LilyPond double-quoted string
/// (header fields, instrument names, …).
pub(super) fn escape_ly_string(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

/// The `\header { … }` block of `meta`, if it has a field: the fields the IR
/// names, then the others sorted by key, each value quoted.
pub(super) fn header_block(meta: &crate::ir::score::ScoreMetadata) -> Vec<String> {
    let named = [
        ("title", &meta.title),
        ("subtitle", &meta.subtitle),
        ("composer", &meta.composer),
        ("arranger", &meta.arranger),
        ("poet", &meta.lyricist),
    ];
    let mut extra: Vec<(&String, &String)> = meta.extra.iter().collect();
    extra.sort();
    let fields: Vec<(&str, &str)> = named
        .iter()
        .filter_map(|(k, v)| Some((*k, v.as_deref()?)))
        .chain(extra.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .collect();
    if fields.is_empty() {
        return Vec::new();
    }
    let mut lines = vec!["\\header {".to_string()];
    for (key, value) in fields {
        // A key that is no LilyPond identifier (letters, with `-` or `_`
        // between them) is written quoted, as LilyPond allows.
        let plain = key
            .split(['-', '_'])
            .all(|w| !w.is_empty() && w.chars().all(|c| c.is_ascii_alphabetic()));
        let key = if plain {
            key.to_string()
        } else {
            format!("\"{}\"", escape_ly_string(key))
        };
        lines.push(format!("  {key} = \"{}\"", escape_ly_string(value)));
    }
    lines.push("}".to_string());
    lines.push(String::new());
    lines
}

/// Pack space-separated `tokens` into lines no longer than ~72 characters, each
/// prefixed with `pad`, appending the lines to `lines`. Empty input is a no-op.
pub(super) fn push_wrapped(tokens: &[String], pad: &str, lines: &mut Vec<String>) {
    let mut line: Vec<&str> = Vec::new();
    let mut len = 0usize;
    for token in tokens {
        len += token.len() + 1;
        line.push(token);
        if len > 72 {
            lines.push(format!("{pad}{}", line.join(" ")));
            line.clear();
            len = 0;
        }
    }
    if !line.is_empty() {
        lines.push(format!("{pad}{}", line.join(" ")));
    }
}

/// Render an octave displacement as LilyPond tick marks: `'` per octave up,
/// `,` per octave down, empty for none.
pub(super) fn octave_marks(diff: i32) -> String {
    match diff.cmp(&0) {
        std::cmp::Ordering::Greater => "'".repeat(diff as usize),
        std::cmp::Ordering::Less => ",".repeat((-diff) as usize),
        std::cmp::Ordering::Equal => String::new(),
    }
}

/// Sanitise a part id/name into a valid LilyPond variable name.
pub(super) fn part_var_name(part: &Part) -> String {
    let raw = if !part.part_id.is_empty() {
        &part.part_id
    } else if !part.name.is_empty() {
        &part.name
    } else {
        "part"
    };

    // LilyPond variable names must be all-letter (no digits) so the
    // tree-sitter grammar produces an `assignment_lhs` node. Convert any
    // trailing numeric index to an alphabetic suffix.
    let alpha: String = raw.chars().filter(|c| c.is_alphabetic()).collect();
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();

    let base = if alpha.is_empty() {
        "part".to_string()
    } else {
        alpha
    };
    let mut name = camel_to_lower(&base);

    if !digits.is_empty() {
        if let Ok(n) = digits.parse::<usize>() {
            // n + 1 keeps the suffix bijective for 0-based ids: P0 and P1
            // previously both mapped to "pA" and one part shadowed the other.
            name.push_str(&index_to_alpha(n + 1));
        }
    }

    name
}

/// Convert a 1-based index to alphabetic suffix: 1->A, 2->B, 26->Z, 27->AA
pub(super) fn index_to_alpha(n: usize) -> String {
    if n == 0 {
        return "A".to_string();
    }
    let mut result = String::new();
    let mut val = n;
    while val > 0 {
        val -= 1;
        result.insert(0, (b'A' + (val % 26) as u8) as char);
        val /= 26;
    }
    result
}

/// Lowercase the first character of single-word names (e.g. "P" -> "p").
pub(super) fn camel_to_lower(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_lowercase().to_string() + chars.as_str(),
        None => String::new(),
    }
}

/// Roman numeral (or unique alphabetic suffix for >10 staves) for staff variable names.
pub(super) fn roman(n: u8) -> String {
    match n {
        1 => "I".into(),
        2 => "II".into(),
        3 => "III".into(),
        4 => "IV".into(),
        5 => "V".into(),
        6 => "VI".into(),
        7 => "VII".into(),
        8 => "VIII".into(),
        9 => "IX".into(),
        10 => "X".into(),
        _ => index_to_alpha(n as usize),
    }
}

/// A rehearsal mark: `\\mark \\default` where LilyPond's next default mark
/// (after `count` of them) prints its text, else the text.
pub(super) fn rehearsal_to_ly(text: &str, count: &mut u32) -> String {
    if text == crate::ir::direction::RehearsalMark::lilypond_default(*count + 1) {
        *count += 1;
        "\\mark \\default".to_string()
    } else {
        format!("\\mark \"{}\"", escape_ly_string(text))
    }
}
