//! Note transcription for pitched stems, with Spotify's Basic Pitch model
//! (run in pure Rust by basic-pitch-rs), then cleaned up for the instrument
//! that will read it.

use crate::instruments::{Instrument, Note};
use basic_pitch::{BasicPitch, NoteParams};
use std::sync::OnceLock;

static MODEL: OnceLock<Result<BasicPitch, String>> = OnceLock::new();

fn model() -> Result<&'static BasicPitch, String> {
    MODEL
        .get_or_init(|| {
            let threads = std::thread::available_parallelism()
                .map(|n| n.get().clamp(1, 8))
                .unwrap_or(2);
            BasicPitch::new()
                .map(|m| m.with_threads(std::num::NonZeroUsize::new(threads).unwrap()))
                .map_err(|e| e.to_string())
        })
        .as_ref()
        .map_err(|e| e.clone())
}

/// Transcribe mono audio at any sample rate.
pub fn transcribe(x: &[f32], sr: f32, inst: Instrument) -> Result<Vec<Note>, String> {
    let audio = super::resample(x, sr, 22050.0);
    let (lo, hi) = inst.range();
    let params = NoteParams {
        onset_threshold: if inst.is_fretted() { 0.5 } else { 0.55 },
        frame_threshold: 0.3,
        minimum_note_length_ms: if matches!(inst, Instrument::Bass4 | Instrument::Bass5) {
            90.0
        } else {
            70.0
        },
        bend_offset: -1,
        ..NoteParams::default()
    };
    let t = model()?
        .transcribe_with(&audio, &params)
        .map_err(|e| e.to_string())?;
    let mut notes: Vec<Note> = t
        .sorted_notes()
        .into_iter()
        .map(|n| Note {
            start: n.start_s,
            end: n.end_s,
            pitch: n.pitch,
            velocity: (20.0 + 107.0 * n.amplitude.clamp(0.0, 1.0)).round() as u8,
        })
        .collect();
    // outside the instrument's range by more than an octave: almost always a
    // harmonic or bleed from another stem
    notes.retain(|n| n.pitch + 12 >= lo && n.pitch <= hi + 12);
    // for one-note-at-a-time parts an octave above a sounding note is an overtone;
    // in chords it may well be a real doubled note
    let mono_part = matches!(
        inst,
        Instrument::Bass4 | Instrument::Bass5 | Instrument::Vocals
    ) || inst.is_horn();
    fix_octaves(&audio, 22050.0, &mut notes, mono_part);
    Ok(clean(notes))
}

/// Energy of one frequency over a stretch of audio (Goertzel).
fn goertzel(x: &[f32], sr: f32, f: f32) -> f32 {
    let w = std::f32::consts::TAU * f / sr;
    let c = 2.0 * w.cos();
    let (mut s1, mut s2) = (0.0f32, 0.0f32);
    for (i, &v) in x.iter().enumerate() {
        // Hann window
        let h = 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / x.len() as f32).cos();
        let s0 = v * h + c * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    (s1 * s1 + s2 * s2 - c * s1 * s2).max(0.0)
}

/// The model sometimes hears the second harmonic of a low note as the note.
/// If the audio has clearly more energy an octave below (and no note is
/// already sounding there), move the note down.
pub fn fix_octaves(x: &[f32], sr: f32, notes: &mut Vec<Note>, drop_overtones: bool) {
    let snapshot: Vec<Note> = notes.to_vec();
    let mut drop = vec![false; notes.len()];
    for (i, n) in notes.iter_mut().enumerate() {
        if n.pitch < 33 {
            continue;
        }
        let a = ((n.start + 0.02) * sr as f64) as usize;
        let b = (((n.start + 0.02 + (n.end - n.start).min(0.3)) * sr as f64) as usize).min(x.len());
        if b <= a + 512 {
            continue;
        }
        let seg = &x[a..b];
        let f = 440.0 * 2f32.powf((n.pitch as f32 - 69.0) / 12.0);
        let here = goertzel(seg, sr, f);
        let below = goertzel(seg, sr, f / 2.0);
        if below > 1.5 * here {
            let lower_exists = snapshot
                .iter()
                .any(|m| m.pitch + 12 == n.pitch && m.start < n.end && m.end > n.start);
            if lower_exists {
                // it's the lower note's overtone
                drop[i] = drop_overtones;
            } else {
                n.pitch -= 12;
            }
        }
    }
    let mut i = 0;
    notes.retain(|_| {
        i += 1;
        !drop[i - 1]
    });
}

/// Fit a transcription to the instrument that will play it: into its range,
/// and one note at a time for bass, voice and horns.
pub fn for_instrument(raw: &[Note], inst: Instrument) -> Vec<Note> {
    let mut notes = raw.to_vec();
    for n in &mut notes {
        n.pitch = inst.fold(n.pitch);
    }
    let mono = matches!(
        inst,
        Instrument::Bass4 | Instrument::Bass5 | Instrument::Vocals
    ) || inst.is_horn();
    if mono {
        notes = monophonic(notes, matches!(inst, Instrument::Bass4 | Instrument::Bass5));
    }
    clean(notes)
}

/// One note at a time: when notes overlap keep the lowest (bass) or the
/// loudest (lead lines), and cut the one before short.
pub fn monophonic(mut notes: Vec<Note>, prefer_low: bool) -> Vec<Note> {
    notes.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut out: Vec<Note> = Vec::new();
    for n in notes {
        if let Some(last) = out.last_mut() {
            if n.start < last.start + 0.035 {
                // same onset: choose
                let better = if prefer_low {
                    n.pitch < last.pitch
                } else {
                    n.velocity > last.velocity
                };
                if better {
                    *last = n;
                }
                continue;
            }
            if n.start < last.end {
                last.end = n.start;
            }
        }
        out.push(n);
    }
    out
}

/// Drop blips and join a note split in two by a tiny gap.
pub fn clean(mut notes: Vec<Note>) -> Vec<Note> {
    notes.retain(|n| n.end - n.start >= 0.05 && n.velocity >= 28);
    notes.sort_by(|a, b| a.pitch.cmp(&b.pitch).then(a.start.total_cmp(&b.start)));
    let mut out: Vec<Note> = Vec::new();
    for n in notes {
        if let Some(last) = out.last_mut() {
            // a split note (tiny gap), or a re-detection of a note that is
            // dying away (short gap and quieter) rather than a new attack
            let split = n.start - last.end < 0.02 && n.velocity < last.velocity + 10;
            let echo = n.start - last.end < 0.15 && n.velocity + 5 < last.velocity;
            if last.pitch == n.pitch && (split || echo) {
                last.end = last.end.max(n.end);
                continue;
            }
        }
        out.push(n);
    }
    out.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcribes_a_bass_line() {
        let sr = 22050.0;
        let line = [40u8, 43, 45, 47];
        let mut x = Vec::new();
        for &p in &line {
            let f = 440.0 * 2f32.powf((p as f32 - 69.0) / 12.0);
            for i in 0..(sr * 0.5) as usize {
                let t = i as f32 / sr;
                let env = (-t * 3.0).exp() * (1.0 - (-t * 200.0).exp());
                x.push(
                    0.5 * env
                        * (1..5)
                            .map(|h| (std::f32::consts::TAU * f * h as f32 * t).sin() / h as f32)
                            .sum::<f32>(),
                );
            }
        }
        let notes = for_instrument(
            &transcribe(&x, sr, Instrument::Bass4).unwrap(),
            Instrument::Bass4,
        );
        let ps: Vec<u8> = notes.iter().map(|n| n.pitch).collect();
        assert_eq!(ps, line.to_vec(), "{notes:?}");
    }
}
