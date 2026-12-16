//! Drum transcription from the isolated drum stem. Each kit piece has its
//! own band of the spectrum; an onset in a band becomes a hit, and the
//! decay and spread of the high band tell closed hi-hat, open hi-hat, ride
//! and crash apart. This is a signal-processing approach, so it gets the
//! groove (kick, snare, hats) right far more often than the fills.

use super::{pick_peaks, Spectrogram};
use crate::instruments::{DrumHit, DrumPiece};

fn norm(mut v: Vec<f32>) -> Vec<f32> {
    let m = v.iter().copied().fold(0.0f32, f32::max).max(1e-9);
    v.iter_mut().for_each(|x| *x /= m);
    v
}

pub fn transcribe(x: &[f32], sr: f32) -> Vec<DrumHit> {
    let spec = Spectrogram::new(x, sr, 1024, 256);
    let fr = sr as f64 / 256.0;
    let gap = (0.05 * fr) as usize; // 50 ms between hits on the same piece

    let kick_f = norm(spec.flux(35.0, 120.0));
    let snare_f = norm(spec.flux(150.0, 350.0));
    let snare_noise = norm(spec.flux(1500.0, 5000.0));
    let tom_f = norm(spec.flux(70.0, 300.0));
    let high_f = norm(spec.flux(6000.0, 16000.0));
    let high_e = spec.band_energy(6000.0, 16000.0);
    let low_e = spec.band_energy(35.0, 120.0);
    let tom_e = spec.band_energy(80.0, 300.0);

    let mut hits = Vec::new();
    let vel = |v: f32| (40.0 + 87.0 * v.clamp(0.0, 1.0)).round() as u8;

    for &i in &pick_peaks(&kick_f, 3, 0.12, gap) {
        hits.push(DrumHit {
            time: spec.frame_time(i),
            piece: DrumPiece::Kick,
            velocity: vel(kick_f[i]),
        });
    }
    // snare: body and wire noise together
    let snare: Vec<f32> = snare_f
        .iter()
        .zip(&snare_noise)
        .map(|(a, b)| a.min(*b) * 0.5 + 0.5 * a * b)
        .collect();
    let snare = norm(snare);
    let snare_peaks = pick_peaks(&snare, 3, 0.15, gap);
    for &i in &snare_peaks {
        hits.push(DrumHit {
            time: spec.frame_time(i),
            piece: DrumPiece::Snare,
            velocity: vel(snare[i]),
        });
    }
    // cymbals: classify by how long the high band rings
    let decay_len = |i: usize| -> f64 {
        let peak = high_e[i..(i + 3).min(high_e.len())]
            .iter()
            .copied()
            .fold(0.0f32, f32::max);
        let mut j = i;
        while j < high_e.len() && high_e[j] > 0.25 * peak && j - i < (2.0 * fr) as usize {
            j += 1;
        }
        (j - i) as f64 / fr
    };
    for &i in &pick_peaks(&high_f, 2, 0.08, gap) {
        let d = decay_len(i);
        let loud = high_f[i];
        let piece = if d > 0.6 && loud > 0.45 {
            DrumPiece::Crash
        } else if d > 0.6 {
            DrumPiece::Ride
        } else if d > 0.18 {
            DrumPiece::HiHatOpen
        } else {
            DrumPiece::HiHatClosed
        };
        hits.push(DrumHit {
            time: spec.frame_time(i),
            piece,
            velocity: vel(loud),
        });
    }
    // toms: strong, tonal low-mid onsets that aren't a kick or snare, and
    // ring longer than either
    for &i in &pick_peaks(&tom_f, 3, 0.3, gap) {
        let t = spec.frame_time(i);
        if hits.iter().any(|h| {
            matches!(h.piece, DrumPiece::Kick | DrumPiece::Snare) && (h.time - t).abs() < 0.03
        }) {
            continue;
        }
        let ring = {
            let peak = tom_e[i];
            let mut j = i;
            while j < tom_e.len() && tom_e[j] > 0.3 * peak && j - i < fr as usize {
                j += 1;
            }
            (j - i) as f64 / fr
        };
        if ring < 0.12 {
            continue;
        }
        // where the energy sits decides high, mid or floor
        let a = spec.bin(80.0);
        let b = spec.bin(300.0);
        let frame = &spec.frames[(i + 2).min(spec.frames.len() - 1)];
        let (k, _) =
            frame[a..b].iter().enumerate().fold(
                (0, 0.0f32),
                |acc, (k, &v)| if v > acc.1 { (k, v) } else { acc },
            );
        let hz = (a + k) as f32 * spec.bin_hz();
        let piece = if hz > 180.0 {
            DrumPiece::TomHigh
        } else if hz > 120.0 {
            DrumPiece::TomMid
        } else {
            DrumPiece::TomFloor
        };
        let _ = &low_e;
        hits.push(DrumHit {
            time: t,
            piece,
            velocity: vel(tom_f[i]),
        });
    }
    hits.sort_by(|a, b| a.time.total_cmp(&b.time));
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kick_and_hats() {
        let sr = 44100.0;
        let mut x = vec![0.0f32; (sr * 4.0) as usize];
        let mut seed = 1u32;
        let mut noise = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
        };
        for k in 0..8 {
            let s = (k as f32 * 0.5 * sr) as usize + 2000;
            if k % 2 == 0 {
                // kick: a falling 60 Hz thump
                for i in 0..6000 {
                    let t = i as f32 / sr;
                    x[s + i] += 0.9
                        * (-t * 25.0).exp()
                        * (std::f32::consts::TAU * (55.0 + 60.0 * (-t * 40.0).exp()) * t).sin();
                }
            }
            // hat on every beat: short high noise, high-passed by differencing
            let mut prev = 0.0;
            for i in 0..1500 {
                let n = noise();
                let hp = n - prev;
                prev = n;
                x[s + i] += 0.3 * (-(i as f32) / 200.0).exp() * hp;
            }
        }
        let hits = transcribe(&x, sr);
        let kicks = hits.iter().filter(|h| h.piece == DrumPiece::Kick).count();
        let hats = hits
            .iter()
            .filter(|h| h.piece == DrumPiece::HiHatClosed)
            .count();
        assert_eq!(kicks, 4, "{hits:?}");
        assert_eq!(hats, 8, "{hits:?}");
    }
}
