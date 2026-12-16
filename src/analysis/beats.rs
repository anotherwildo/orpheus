//! Tempo and beat tracking (Ellis 2007: a tempo estimate from the onset
//! envelope's autocorrelation, then dynamic programming for the beats),
//! and a guess at where the downbeats are.

use super::Spectrogram;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BeatGrid {
    pub bpm: f64,
    /// beat times in seconds
    pub beats: Vec<f64>,
    pub beats_per_bar: u32,
    /// index of the first downbeat in `beats`
    pub first_downbeat: usize,
}

impl BeatGrid {
    /// A steady grid, used when there's nothing to track (or as a fallback).
    pub fn steady(bpm: f64, offset: f64, duration: f64, beats_per_bar: u32) -> Self {
        let step = 60.0 / bpm;
        let mut beats = Vec::new();
        let mut t = offset;
        while t < duration {
            beats.push(t);
            t += step;
        }
        Self {
            bpm,
            beats,
            beats_per_bar,
            first_downbeat: 0,
        }
    }

    /// Fractional beat position of a time (beats before the first are
    /// extrapolated at the opening tempo, after the last at the closing one).
    pub fn beat_at(&self, t: f64) -> f64 {
        let b = &self.beats;
        if b.len() < 2 {
            return t * self.bpm / 60.0;
        }
        if t <= b[0] {
            return (t - b[0]) / (b[1] - b[0]);
        }
        let i = b.partition_point(|&x| x <= t);
        if i >= b.len() {
            let n = b.len();
            return (n - 1) as f64 + (t - b[n - 1]) / (b[n - 1] - b[n - 2]);
        }
        (i - 1) as f64 + (t - b[i - 1]) / (b[i] - b[i - 1])
    }

    /// Time of a fractional beat position (inverse of `beat_at`).
    pub fn time_at(&self, beat: f64) -> f64 {
        let b = &self.beats;
        if b.len() < 2 {
            return beat * 60.0 / self.bpm;
        }
        if beat <= 0.0 {
            return b[0] + beat * (b[1] - b[0]);
        }
        let i = beat.floor() as usize;
        if i + 1 >= b.len() {
            let n = b.len();
            return b[n - 1] + (beat - (n - 1) as f64) * (b[n - 1] - b[n - 2]);
        }
        b[i] + beat.fract() * (b[i + 1] - b[i])
    }

    /// Bar number (0-based, can be negative for pickups) and beat in bar.
    pub fn bar_of(&self, t: f64) -> (i64, f64) {
        let b = self.beat_at(t) - self.first_downbeat as f64;
        let bpb = self.beats_per_bar.max(1) as f64;
        ((b / bpb).floor() as i64, b.rem_euclid(bpb))
    }

    /// Start time of a bar.
    pub fn bar_time(&self, bar: i64) -> f64 {
        self.time_at(self.first_downbeat as f64 + bar as f64 * self.beats_per_bar.max(1) as f64)
    }
}

pub fn onset_envelope(spec: &Spectrogram) -> Vec<f32> {
    let mut f = spec.flux(30.0, 8000.0);
    // remove the slow trend and normalize
    let n = f.len();
    let w = 16;
    let mut out = vec![0.0; n];
    for i in 0..n {
        let lo = i.saturating_sub(w);
        let hi = (i + w + 1).min(n);
        let mean = f[lo..hi].iter().sum::<f32>() / (hi - lo) as f32;
        out[i] = (f[i] - mean).max(0.0);
    }
    let sd = (out.iter().map(|v| v * v).sum::<f32>() / n.max(1) as f32)
        .sqrt()
        .max(1e-9);
    out.iter_mut().for_each(|v| *v /= sd);
    f.clear();
    out
}

pub fn estimate_tempo(env: &[f32], frame_rate: f64) -> f64 {
    // autocorrelation weighted toward 120 BPM, as in librosa
    let min_lag = (frame_rate * 60.0 / 220.0) as usize;
    let max_lag = ((frame_rate * 60.0 / 50.0) as usize).min(env.len().saturating_sub(1));
    let mut best = (0.0f64, 120.0f64);
    let mut score = vec![0.0f64; max_lag + 2];
    for lag in min_lag.max(1)..=max_lag {
        let mut s = 0.0f64;
        for i in lag..env.len() {
            s += env[i] as f64 * env[i - lag] as f64;
        }
        score[lag] = s / (env.len() - lag) as f64;
    }
    for lag in min_lag.max(1)..=max_lag {
        let bpm = 60.0 * frame_rate / lag as f64;
        let prior = (-0.5 * ((bpm / 120.0).log2() / 1.0).powi(2)).exp();
        // reinforce with the half-tempo and double-tempo lags
        let mut s = score[lag];
        if 2 * lag <= max_lag {
            s += 0.5 * score[2 * lag];
        }
        if lag / 2 >= min_lag {
            s += 0.25 * score[lag / 2];
        }
        let s = s * prior;
        if s > best.0 {
            best = (s, bpm);
        }
    }
    // refine by parabolic interpolation around the integer lag
    let lag = 60.0 * frame_rate / best.1;
    let l = lag.round() as usize;
    if l > min_lag && l + 1 <= max_lag {
        let (a, b, c) = (score[l - 1], score[l], score[l + 1]);
        let den = a - 2.0 * b + c;
        if den.abs() > 1e-12 {
            let shift = (0.5 * (a - c) / den).clamp(-0.5, 0.5);
            return 60.0 * frame_rate / (l as f64 + shift);
        }
    }
    best.1
}

/// Dynamic-programming beat tracker.
pub fn track(env: &[f32], frame_rate: f64, bpm: f64, tightness: f64) -> Vec<usize> {
    let n = env.len();
    if n == 0 {
        return Vec::new();
    }
    let period = frame_rate * 60.0 / bpm;
    let mut score = vec![0.0f64; n];
    let mut back = vec![usize::MAX; n];
    let lo = (period / 2.0).round() as usize;
    let hi = (period * 2.0).round() as usize;
    for i in 0..n {
        let mut best = 0.0f64;
        let mut arg = usize::MAX;
        if i >= lo {
            for prev in i.saturating_sub(hi)..=i - lo {
                let d = (i - prev) as f64;
                let pen = -tightness * (d / period).ln().powi(2);
                let s = score[prev] + pen;
                if arg == usize::MAX || s > best {
                    best = s;
                    arg = prev;
                }
            }
        }
        score[i] = env[i] as f64
            + if arg != usize::MAX {
                best.max(0.0)
            } else {
                0.0
            };
        back[i] = if arg != usize::MAX && best > 0.0 {
            arg
        } else {
            usize::MAX
        };
    }
    // end on the best-scoring frame among the last period
    let start = n.saturating_sub(period.ceil() as usize + 1);
    let mut i = (start..n)
        .max_by(|&a, &b| score[a].total_cmp(&score[b]))
        .unwrap_or(n - 1);
    let mut beats = vec![i];
    while back[i] != usize::MAX {
        i = back[i];
        beats.push(i);
    }
    beats.reverse();
    // trim weak beats at the edges (silence before or after the song)
    let mean = beats.iter().map(|&b| env[b]).sum::<f32>() / beats.len() as f32;
    while beats.len() > 2 && env[beats[0]] < 0.15 * mean {
        beats.remove(0);
    }
    while beats.len() > 2 && env[*beats.last().unwrap()] < 0.15 * mean {
        beats.pop();
    }
    beats
}

/// Full analysis from a mono mix.
pub fn analyze(x: &[f32], sr: f32, low_end: Option<&[f32]>) -> BeatGrid {
    let spec = Spectrogram::new(x, sr, 2048, 512);
    let frame_rate = sr as f64 / 512.0;
    let env = onset_envelope(&spec);
    let duration = x.len() as f64 / sr as f64;
    if env.iter().all(|&v| v == 0.0) {
        return BeatGrid::steady(120.0, 0.0, duration, 4);
    }
    let bpm = estimate_tempo(&env, frame_rate);
    let frames = track(&env, frame_rate, bpm, 100.0);
    let beats: Vec<f64> = frames.iter().map(|&f| spec.frame_time(f)).collect();
    // tempo from the tracked beats (median interval) is steadier than the estimate
    let bpm = if beats.len() > 4 {
        let mut iv: Vec<f64> = beats.windows(2).map(|w| w[1] - w[0]).collect();
        iv.sort_by(|a, b| a.total_cmp(b));
        60.0 / iv[iv.len() / 2]
    } else {
        bpm
    };
    // downbeat: the phase (of 4) whose beats carry the most low-end onsets,
    // which is where kick drums and bass notes tend to land
    let mut first_downbeat = 0;
    if beats.len() >= 8 {
        let low = match low_end {
            Some(l) => {
                let s = Spectrogram::new(l, sr, 2048, 512);
                s.flux(30.0, 250.0)
            }
            None => spec.flux(30.0, 150.0),
        };
        let mut best = f32::MIN;
        for phase in 0..4 {
            let s: f32 = frames
                .iter()
                .skip(phase)
                .step_by(4)
                .map(|&f| {
                    let lo = f.saturating_sub(2);
                    let hi = (f + 3).min(low.len());
                    low[lo..hi].iter().copied().fold(0.0, f32::max)
                })
                .sum::<f32>()
                / frames.iter().skip(phase).step_by(4).count().max(1) as f32;
            if s > best {
                best = s;
                first_downbeat = phase;
            }
        }
    }
    BeatGrid {
        bpm,
        beats,
        beats_per_bar: 4,
        first_downbeat,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_tempo_of_click_track() {
        let sr = 22050.0f32;
        let bpm = 96.0;
        let dur = 20.0;
        let mut x = vec![0.0f32; (sr as f64 * dur) as usize];
        let mut t = 0.5;
        let mut k = 0;
        while t < dur - 0.1 {
            let s = (t * sr as f64) as usize;
            let accent = if k % 4 == 0 { 1.0 } else { 0.5 };
            for i in 0..800 {
                let e = (-(i as f32) / 120.0).exp();
                x[s + i] += accent * e * (i as f32 * 0.3).sin()
                    + 0.3 * e * ((i * 7919 % 13) as f32 / 6.5 - 1.0);
            }
            t += 60.0 / bpm;
            k += 1;
        }
        let g = analyze(&x, sr, None);
        assert!((g.bpm - bpm).abs() < 1.5, "bpm {}", g.bpm);
        assert!(g.beats.len() > 25);
        assert!(
            (g.beats[0] - 0.5).rem_euclid(60.0 / bpm) < 0.05
                || (g.beats[0] - 0.5).rem_euclid(60.0 / bpm) > 60.0 / bpm - 0.05
        );
        let b = g.beat_at(g.beats[3] + 0.1);
        assert!((g.time_at(b) - (g.beats[3] + 0.1)).abs() < 1e-9);
    }
}
