//! Song analysis: tempo and beats, chords and key, drum hits, and notes for
//! the pitched parts. The stems come from Demucs (see `stems`); everything
//! else runs here in Rust.

pub mod beats;
pub mod chords;
pub mod drums;
pub mod notes;
pub mod stems;

use realfft::RealFftPlanner;

/// Magnitude spectrogram, frames × bins.
pub struct Spectrogram {
    pub sr: f32,
    pub hop: usize,
    pub n_fft: usize,
    pub frames: Vec<Vec<f32>>,
}

impl Spectrogram {
    pub fn new(x: &[f32], sr: f32, n_fft: usize, hop: usize) -> Self {
        let mut p = RealFftPlanner::<f32>::new();
        let fft = p.plan_fft_forward(n_fft);
        let win: Vec<f32> = (0..n_fft)
            .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / n_fft as f32).cos())
            .collect();
        let mut buf = fft.make_input_vec();
        let mut spec = fft.make_output_vec();
        let n_frames = if x.len() < n_fft {
            1
        } else {
            1 + (x.len() - n_fft) / hop
        };
        let mut frames = Vec::with_capacity(n_frames);
        for f in 0..n_frames {
            let s = f * hop;
            for i in 0..n_fft {
                buf[i] = x.get(s + i).copied().unwrap_or(0.0) * win[i];
            }
            let _ = fft.process(&mut buf, &mut spec);
            frames.push(spec.iter().map(|c| c.norm()).collect());
        }
        Self {
            sr,
            hop,
            n_fft,
            frames,
        }
    }

    pub fn bin_hz(&self) -> f32 {
        self.sr / self.n_fft as f32
    }

    pub fn frame_time(&self, f: usize) -> f64 {
        (f * self.hop + self.n_fft / 2) as f64 / self.sr as f64
    }

    pub fn bin(&self, hz: f32) -> usize {
        ((hz / self.bin_hz()).round() as usize).min(self.n_fft / 2)
    }

    /// Spectral flux of the log magnitude inside [lo, hi) Hz.
    pub fn flux(&self, lo: f32, hi: f32) -> Vec<f32> {
        let (a, b) = (self.bin(lo).max(1), self.bin(hi).max(2));
        let mut out = vec![0.0; self.frames.len()];
        for f in 1..self.frames.len() {
            let (p, c) = (&self.frames[f - 1], &self.frames[f]);
            let mut s = 0.0;
            for k in a..b {
                let d = (1.0 + 100.0 * c[k]).ln() - (1.0 + 100.0 * p[k]).ln();
                if d > 0.0 {
                    s += d;
                }
            }
            out[f] = s;
        }
        out
    }

    /// Energy inside [lo, hi) Hz for each frame.
    pub fn band_energy(&self, lo: f32, hi: f32) -> Vec<f32> {
        let (a, b) = (self.bin(lo).max(1), self.bin(hi).max(2));
        self.frames
            .iter()
            .map(|fr| fr[a..b].iter().map(|v| v * v).sum())
            .collect()
    }
}

/// Peak picking on an onset function: local maximum over ±`w` frames that
/// beats the local mean by `delta` (relative to the function's max), and at
/// least `min_gap` frames after the previous peak.
pub fn pick_peaks(f: &[f32], w: usize, delta: f32, min_gap: usize) -> Vec<usize> {
    let max = f.iter().copied().fold(0.0f32, f32::max);
    if max <= 0.0 {
        return Vec::new();
    }
    let mut out: Vec<usize> = Vec::new();
    for i in 0..f.len() {
        let lo = i.saturating_sub(w);
        let hi = (i + w + 1).min(f.len());
        let win = &f[lo..hi];
        if win.iter().any(|&v| v > f[i]) {
            continue;
        }
        let mlo = i.saturating_sub(3 * w);
        let mhi = (i + w + 1).min(f.len());
        let mean = f[mlo..mhi].iter().sum::<f32>() / (mhi - mlo) as f32;
        if f[i] < mean + delta * max {
            continue;
        }
        if let Some(&last) = out.last() {
            if i - last < min_gap {
                continue;
            }
        }
        out.push(i);
    }
    out
}

/// Mix stereo to mono.
pub fn mono(l: &[f32], r: &[f32]) -> Vec<f32> {
    l.iter().zip(r).map(|(a, b)| 0.5 * (a + b)).collect()
}

/// Resample mono audio.
pub fn resample(x: &[f32], from: f32, to: f32) -> Vec<f32> {
    if (from - to).abs() < 0.5 || x.is_empty() {
        return x.to_vec();
    }
    crate::audio::resample_channels(&[x.to_vec()], from as f64, to as f64)
        .pop()
        .unwrap_or_default()
}
