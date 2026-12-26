//! Objective metrics (EFT3), modeled on `muspy.metrics`.
//!
//! These summarise a piece for ML evaluation. All operate on a [`NoteArray`]
//! (the timed note list, in time steps with `resolution` steps per quarter
//! note). Following muspy, "no notes" cases return `NaN` for ratio/entropy
//! metrics. Drum handling is out of scope (the note-array has no drum flag).

use super::note_array::NoteArray;
use super::piano_roll::PITCH_COUNT;

/// Upper bound on the per-beat / per-measure scratch buffers the beat/groove
/// metrics allocate. Bounds memory against adversarial length/resolution from a
/// user-supplied note array; beyond this the metric returns `NaN` rather than
/// risking a multi-gigabyte allocation.
const MAX_METRIC_SLOTS: usize = 64_000_000;

/// Number of unique MIDI pitches used.
pub fn n_pitches_used(arr: &NoteArray) -> usize {
    let mut seen = [false; PITCH_COUNT];
    let mut count = 0;
    for n in &arr.notes {
        let p = n.pitch as usize;
        if p < PITCH_COUNT && !seen[p] {
            seen[p] = true;
            count += 1;
        }
    }
    count
}

/// Number of unique pitch classes (0–11) used.
pub fn n_pitch_classes_used(arr: &NoteArray) -> usize {
    let mut seen = [false; 12];
    let mut count = 0;
    for n in &arr.notes {
        let pc = (n.pitch % 12) as usize;
        if !seen[pc] {
            seen[pc] = true;
            count += 1;
        }
    }
    count
}

/// Pitch range (highest − lowest MIDI pitch); 0 when there are no notes.
pub fn pitch_range(arr: &NoteArray) -> u8 {
    let mut lowest = 127u8;
    let mut highest = 0u8;
    let mut any = false;
    for n in &arr.notes {
        any = true;
        highest = highest.max(n.pitch);
        lowest = lowest.min(n.pitch);
    }
    if !any {
        return 0;
    }
    highest - lowest
}

/// Normalised pitch-class histogram (12 bins summing to 1); all zeros when
/// there are no notes.
pub fn pitch_class_histogram(arr: &NoteArray) -> [f64; 12] {
    let mut counter = [0.0f64; 12];
    for n in &arr.notes {
        counter[(n.pitch % 12) as usize] += 1.0;
    }
    let total: f64 = counter.iter().sum();
    if total > 0.0 {
        for c in &mut counter {
            *c /= total;
        }
    }
    counter
}

/// Shannon entropy (base 2) of a probability vector, ignoring zero entries.
fn entropy(probs: &[f64]) -> f64 {
    let mut h = 0.0;
    for &p in probs {
        if p > 0.0 {
            h -= p * p.log2();
        }
    }
    h
}

/// Shannon entropy of the normalised pitch histogram (`NaN` if no notes).
pub fn pitch_entropy(arr: &NoteArray) -> f64 {
    let mut counter = [0.0f64; PITCH_COUNT];
    for n in &arr.notes {
        if (n.pitch as usize) < PITCH_COUNT {
            counter[n.pitch as usize] += 1.0;
        }
    }
    let total: f64 = counter.iter().sum();
    if total < 1.0 {
        return f64::NAN;
    }
    let probs: Vec<f64> = counter.iter().map(|&c| c / total).collect();
    entropy(&probs)
}

/// Shannon entropy of the normalised pitch-class histogram (`NaN` if no notes).
pub fn pitch_class_entropy(arr: &NoteArray) -> f64 {
    let mut counter = [0.0f64; 12];
    for n in &arr.notes {
        counter[(n.pitch % 12) as usize] += 1.0;
    }
    let total: f64 = counter.iter().sum();
    if total < 1.0 {
        return f64::NAN;
    }
    let probs: Vec<f64> = counter.iter().map(|&c| c / total).collect();
    entropy(&probs)
}

/// Sweep-line over note onset/offset intervals, counting distinct active
/// pitches per step in O(N log N) time and O(N) memory (no piano-roll buffer).
/// Returns `(total_pitch_steps, non_empty_steps, steps_above_threshold, total_steps)`.
fn polyphony_sweep(arr: &NoteArray, threshold: u32) -> (u64, u64, u64, u64) {
    let total_steps = arr.length() as u64;
    if total_steps == 0 {
        return (0, 0, 0, 0);
    }
    let mut events: Vec<(u32, u8, i8)> = Vec::with_capacity(arr.notes.len() * 2);
    for n in &arr.notes {
        if (n.pitch as usize) >= PITCH_COUNT {
            continue;
        }
        let start = n.onset;
        let end = n.onset.saturating_add(n.duration);
        if end > start {
            events.push((start, n.pitch, 1));
            events.push((end, n.pitch, -1));
        }
    }
    events.sort_unstable_by_key(|&(t, _, _)| t);

    let mut counts = [0u32; PITCH_COUNT];
    let mut active = 0u32;
    let mut total_pitch_steps = 0u64;
    let mut non_empty = 0u64;
    let mut above_threshold = 0u64;
    let mut prev_t = 0u32;
    let mut i = 0usize;

    while i < events.len() {
        let t = events[i].0;
        if t > prev_t && active > 0 {
            let dt = (t - prev_t) as u64;
            non_empty += dt;
            total_pitch_steps += dt * active as u64;
            if active > threshold {
                above_threshold += dt;
            }
        }
        while i < events.len() && events[i].0 == t {
            let (_, p, delta) = events[i];
            let slot = &mut counts[p as usize];
            if delta > 0 {
                if *slot == 0 {
                    active += 1;
                }
                *slot += 1;
            } else if *slot > 0 {
                *slot -= 1;
                if *slot == 0 {
                    active -= 1;
                }
            }
            i += 1;
        }
        prev_t = t;
    }

    (total_pitch_steps, non_empty, above_threshold, total_steps)
}

/// Average number of pitches sounding at steps where at least one is on
/// (`NaN` if no notes).
pub fn polyphony(arr: &NoteArray) -> f64 {
    let (total_pitch_steps, non_empty, _, _) = polyphony_sweep(arr, 0);
    if non_empty < 1 {
        return f64::NAN;
    }
    total_pitch_steps as f64 / non_empty as f64
}

/// Ratio of time steps where more than `threshold` pitches sound (`NaN` if the
/// piece has zero length).
pub fn polyphony_rate(arr: &NoteArray, threshold: u32) -> f64 {
    let (_, _, above, total) = polyphony_sweep(arr, threshold);
    if total < 1 {
        return f64::NAN;
    }
    above as f64 / total as f64
}

/// Ratio of empty beats (beat = `resolution` steps); `NaN` if length is zero
/// or exceeds `MAX_METRIC_SLOTS`.
pub fn empty_beat_rate(arr: &NoteArray) -> f64 {
    let length = arr.length();
    if length < 1 {
        return f64::NAN;
    }
    let res = arr.resolution.max(1) as u32;
    let n_beats = (length / res + 1) as usize;
    if n_beats > MAX_METRIC_SLOTS {
        return f64::NAN;
    }
    let mut is_empty = vec![true; n_beats];
    let mut count = 0usize;
    for note in &arr.notes {
        let start = ((note.onset / res) as usize).min(n_beats - 1);
        let end = ((note.onset.saturating_add(note.duration) / res) as usize).min(n_beats - 1);
        for slot in is_empty[start..=end].iter_mut() {
            if *slot {
                *slot = false;
                count += 1;
            }
        }
    }
    1.0 - count as f64 / n_beats as f64
}

/// Scale mask for `root` and `mode` (`true` at pitch classes in the scale).
fn scale_mask(root: u8, major: bool) -> [bool; 12] {
    // C-rooted masks; rolled right by `root`.
    let c_scale: [bool; 12] = if major {
        [
            true, false, true, false, true, true, false, true, false, true, false, true,
        ]
    } else {
        [
            true, false, true, true, false, true, false, true, true, false, true, false,
        ]
    };
    let mut mask = [false; 12];
    for (i, m) in mask.iter_mut().enumerate() {
        // np.roll(c, root): result[i] = c[(i - root) % 12]
        *m = c_scale[((i as i32 - root as i32).rem_euclid(12)) as usize];
    }
    mask
}

/// Ratio of notes whose pitch class is in the given scale (`NaN` if no notes).
/// `mode`: `"major"` or `"minor"`.
pub fn pitch_in_scale_rate(arr: &NoteArray, root: u8, mode: &str) -> f64 {
    let major = match mode.to_ascii_lowercase().as_str() {
        "major" => true,
        "minor" => false,
        _ => return f64::NAN,
    };
    let mask = scale_mask(root % 12, major);
    if arr.notes.is_empty() {
        return f64::NAN;
    }
    let in_scale = arr
        .notes
        .iter()
        .filter(|n| mask[(n.pitch % 12) as usize])
        .count();
    in_scale as f64 / arr.notes.len() as f64
}

/// Largest pitch-in-scale rate over all 12 major and 12 minor scales
/// (`NaN` if no notes).
pub fn scale_consistency(arr: &NoteArray) -> f64 {
    if arr.notes.is_empty() {
        return f64::NAN;
    }
    let mut best = 0.0f64;
    for major in [true, false] {
        for root in 0..12u8 {
            let mask = scale_mask(root, major);
            let in_scale = arr
                .notes
                .iter()
                .filter(|n| mask[(n.pitch % 12) as usize])
                .count();
            let rate = in_scale as f64 / arr.notes.len() as f64;
            if rate > best {
                best = rate;
            }
        }
    }
    best
}

/// Groove consistency: `1 − mean Hamming distance between adjacent measures'
/// onset patterns`. `measure_resolution` is the number of steps per measure.
/// `NaN` if there are fewer than two measures.
pub fn groove_consistency(arr: &NoteArray, measure_resolution: u32) -> f64 {
    // A zero measure resolution is undefined (was an `assert!` panic, reachable
    // from the public Rust API); return NaN like the other empty cases.
    if measure_resolution < 1 {
        return f64::NAN;
    }
    let length = arr.length();
    let n_measures = (length / measure_resolution + 1) as usize;
    if n_measures < 2 {
        return f64::NAN;
    }
    let mr = measure_resolution as usize;
    // Bound the `n_measures * mr` allocation against adversarial
    // length/measure_resolution from a user note array.
    if n_measures.saturating_mul(mr) > MAX_METRIC_SLOTS {
        return f64::NAN;
    }
    let mut patterns = vec![false; n_measures * mr];
    for note in &arr.notes {
        let measure = (note.onset / measure_resolution) as usize;
        let position = (note.onset % measure_resolution) as usize;
        if measure < n_measures {
            patterns[measure * mr + position] = true;
        }
    }
    let mut hamming = 0usize;
    for m in 0..n_measures - 1 {
        for p in 0..mr {
            if patterns[m * mr + p] != patterns[(m + 1) * mr + p] {
                hamming += 1;
            }
        }
    }
    1.0 - hamming as f64 / (mr * (n_measures - 1)) as f64
}

#[cfg(test)]
mod tests {
    use super::super::note_array::NoteRow;
    use super::*;

    #[test]
    fn test_groove_consistency_zero_measure_resolution_is_nan_not_panic() {
        // Was an assert! panic in a public fn; now returns NaN.
        let arr = na(480, &[(0, 480, 60), (480, 480, 62)]);
        assert!(groove_consistency(&arr, 0).is_nan());
    }

    #[test]
    fn test_metrics_bounded_on_adversarial_length() {
        // A single note with an enormous duration must not allocate gigabytes;
        // the beat/groove metrics cap their scratch buffers (NaN past the cap).
        let arr = na(1, &[(0, u32::MAX / 2, 60)]);
        let _ = empty_beat_rate(&arr); // must not OOM/panic
        assert!(groove_consistency(&arr, u32::MAX / 2).is_nan());
    }

    /// Build a note-array from `(onset, duration, pitch)` triples (velocity 64).
    fn na(resolution: u16, rows: &[(u32, u32, u8)]) -> NoteArray {
        let mut notes: Vec<NoteRow> = rows
            .iter()
            .map(|&(onset, duration, pitch)| NoteRow {
                onset,
                duration,
                pitch,
                velocity: 64,
            })
            .collect();
        notes.sort_by_key(|n| (n.onset, n.pitch, n.duration, n.velocity));
        NoteArray { resolution, notes }
    }

    fn approx(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-9, "expected {b}, got {a}");
    }

    // A C-major scale: C D E F G A B as sequential quarters at resolution 4.
    fn c_major_scale() -> NoteArray {
        na(
            4,
            &[
                (0, 4, 60),
                (4, 4, 62),
                (8, 4, 64),
                (12, 4, 65),
                (16, 4, 67),
                (20, 4, 69),
                (24, 4, 71),
            ],
        )
    }

    #[test]
    fn test_counts_and_range() {
        let s = c_major_scale();
        assert_eq!(n_pitches_used(&s), 7);
        assert_eq!(n_pitch_classes_used(&s), 7);
        assert_eq!(pitch_range(&s), 11); // 71 - 60
    }

    #[test]
    fn test_pitch_class_histogram_and_entropy() {
        let s = c_major_scale();
        let hist = pitch_class_histogram(&s);
        // 7 classes each 1/7; others 0.
        for pc in [0u8, 2, 4, 5, 7, 9, 11] {
            approx(hist[pc as usize], 1.0 / 7.0);
        }
        approx(hist[1], 0.0);
        let total: f64 = hist.iter().sum();
        approx(total, 1.0);
        // Uniform over 7 classes → entropy log2(7).
        approx(pitch_class_entropy(&s), 7.0f64.log2());
        approx(pitch_entropy(&s), 7.0f64.log2());
    }

    #[test]
    fn test_scale_metrics() {
        let s = c_major_scale();
        approx(pitch_in_scale_rate(&s, 0, "major"), 1.0);
        approx(scale_consistency(&s), 1.0);
        // A note outside C major (C#) drops the C-major rate to 7/8.
        let mut with_sharp = s.clone();
        with_sharp.notes.push(NoteRow {
            onset: 28,
            duration: 4,
            pitch: 61,
            velocity: 64,
        });
        approx(pitch_in_scale_rate(&with_sharp, 0, "major"), 7.0 / 8.0);
    }

    #[test]
    fn test_polyphony() {
        // Sequential single notes → exactly one pitch on at every on-step.
        approx(polyphony(&c_major_scale()), 1.0);
        approx(polyphony_rate(&c_major_scale(), 2), 0.0);

        // A 3-note chord held for 4 steps: polyphony 3, all steps have >2.
        let chord = na(4, &[(0, 4, 60), (0, 4, 64), (0, 4, 67)]);
        approx(polyphony(&chord), 3.0);
        approx(polyphony_rate(&chord, 2), 1.0);
    }

    #[test]
    fn test_empty_beat_rate() {
        // Two quarter notes with a gap: C4 at [0,4), C4 at [16,20), resolution 4.
        // length 20, n_beats = 20/4 + 1 = 6; beats {0,1,4,5} touched → 2 empty.
        let arr = na(4, &[(0, 4, 60), (16, 4, 62)]);
        approx(empty_beat_rate(&arr), 2.0 / 6.0);
    }

    #[test]
    fn test_groove_consistency() {
        // C-major scale, measure_resolution 8 (2 quarters/measure).
        // Measures m0..m3 onset patterns: {0,4},{0,4},{0,4},{0}.
        // Hamming distances: 0,0,1 → groove = 1 - 1/(8*3).
        approx(groove_consistency(&c_major_scale(), 8), 1.0 - 1.0 / 24.0);
    }

    #[test]
    fn test_empty_array_edge_cases() {
        let empty = NoteArray {
            resolution: 4,
            notes: vec![],
        };
        assert_eq!(n_pitches_used(&empty), 0);
        assert_eq!(pitch_range(&empty), 0);
        assert!(pitch_class_histogram(&empty).iter().all(|&x| x == 0.0));
        assert!(pitch_entropy(&empty).is_nan());
        assert!(pitch_class_entropy(&empty).is_nan());
        assert!(polyphony(&empty).is_nan());
        assert!(scale_consistency(&empty).is_nan());
        assert!(empty_beat_rate(&empty).is_nan());
        // Single measure → groove undefined.
        assert!(groove_consistency(&na(4, &[(0, 4, 60)]), 8).is_nan());
    }
}
