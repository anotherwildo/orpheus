//! A chromatic tuner: YIN pitch detection, with the difference function
//! computed through an FFT so it stays cheap even for a low B on a 5-string.

use crate::instruments::{hz_to_midi, midi_to_hz, note_name, Instrument};
use realfft::num_complex::Complex32;
use realfft::RealFftPlanner;
use std::sync::Arc;

pub struct Yin {
    w: usize,
    fft: Arc<dyn realfft::RealToComplex<f32>>,
    ifft: Arc<dyn realfft::ComplexToReal<f32>>,
    a: Vec<f32>,
    b: Vec<f32>,
    sa: Vec<Complex32>,
    sb: Vec<Complex32>,
    r: Vec<f32>,
    d: Vec<f32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reading {
    pub hz: f32,
    /// 0 = no pitch, 1 = very clear
    pub clarity: f32,
}

impl Yin {
    /// `w` is the analysis window; the input slice must be 2·w long.
    pub fn new(w: usize) -> Self {
        let n = 4 * w;
        let mut p = RealFftPlanner::<f32>::new();
        let fft = p.plan_fft_forward(n);
        let ifft = p.plan_fft_inverse(n);
        Self {
            w,
            a: vec![0.0; n],
            b: vec![0.0; n],
            sa: fft.make_output_vec(),
            sb: fft.make_output_vec(),
            r: vec![0.0; n],
            d: vec![0.0; w],
            fft,
            ifft,
        }
    }

    pub fn needed(&self) -> usize {
        2 * self.w
    }

    pub fn detect(&mut self, x: &[f32], sr: f32) -> Reading {
        let w = self.w;
        if x.len() < 2 * w {
            return Reading::default();
        }
        let x = &x[x.len() - 2 * w..];
        let energy: f32 = x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32;
        if energy < 1e-7 {
            return Reading::default();
        }
        self.a.iter_mut().for_each(|v| *v = 0.0);
        self.b.iter_mut().for_each(|v| *v = 0.0);
        self.a[..w].copy_from_slice(&x[..w]);
        self.b[..2 * w].copy_from_slice(x);
        let _ = self.fft.process(&mut self.a, &mut self.sa);
        let _ = self.fft.process(&mut self.b, &mut self.sb);
        for (p, q) in self.sa.iter_mut().zip(self.sb.iter()) {
            *p = p.conj() * q;
        }
        let _ = self.ifft.process(&mut self.sa, &mut self.r);
        let scale = 1.0 / (4 * w) as f32;
        // energies of the shifted windows, by running sums
        let e0: f32 = x[..w].iter().map(|v| v * v).sum();
        let mut et = e0;
        for tau in 0..w {
            if tau > 0 {
                et += x[tau + w - 1] * x[tau + w - 1] - x[tau - 1] * x[tau - 1];
            }
            self.d[tau] = (e0 + et - 2.0 * self.r[tau] * scale).max(0.0);
        }
        // cumulative mean normalized difference
        self.d[0] = 1.0;
        let mut sum = 0.0;
        for tau in 1..w {
            sum += self.d[tau];
            self.d[tau] = if sum > 0.0 {
                self.d[tau] * tau as f32 / sum
            } else {
                1.0
            };
        }
        let min_tau = (sr / 1500.0) as usize;
        let mut tau = None;
        let mut t = min_tau.max(2);
        while t < w - 1 {
            if self.d[t] < 0.15 {
                while t + 1 < w - 1 && self.d[t + 1] < self.d[t] {
                    t += 1;
                }
                tau = Some(t);
                break;
            }
            t += 1;
        }
        let tau = match tau {
            Some(t) => t,
            None => {
                // fall back to the global minimum if it's reasonably clear
                let (t, v) = self.d[min_tau.max(2)..w - 1].iter().enumerate().fold(
                    (0, f32::MAX),
                    |acc, (i, &v)| if v < acc.1 { (i, v) } else { acc },
                );
                if v > 0.35 {
                    return Reading::default();
                }
                t + min_tau.max(2)
            }
        };
        // parabolic interpolation
        let (y0, y1, y2) = (self.d[tau - 1], self.d[tau], self.d[tau + 1]);
        let den = y0 - 2.0 * y1 + y2;
        let shift = if den.abs() > 1e-9 {
            0.5 * (y0 - y2) / den
        } else {
            0.0
        };
        let period = tau as f32 + shift.clamp(-1.0, 1.0);
        Reading {
            hz: sr / period,
            clarity: (1.0 - y1).clamp(0.0, 1.0),
        }
    }
}

/// What the tuner shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Display {
    pub hz: f32,
    pub note: String,
    pub cents: f32,
    /// the nearest string (index, low string first) when an instrument is set
    pub string: Option<usize>,
    pub target_hz: f32,
}

pub fn display(r: Reading, a4: f32, instrument: Option<(Instrument, &[u8])>) -> Option<Display> {
    if r.hz <= 0.0 || r.clarity < 0.5 {
        return None;
    }
    let m = hz_to_midi(r.hz, a4);
    if let Some((_, strings)) = instrument.filter(|(_, s)| !s.is_empty()) {
        let (i, &p) = strings
            .iter()
            .enumerate()
            .min_by(|a, b| (m - *a.1 as f32).abs().total_cmp(&(m - *b.1 as f32).abs()))?;
        // only lock to a string when it's within a fourth; otherwise chromatic
        if (m - p as f32).abs() <= 2.5 {
            return Some(Display {
                hz: r.hz,
                note: note_name(p),
                cents: (m - p as f32) * 100.0,
                string: Some(i),
                target_hz: midi_to_hz(p as f32, a4),
            });
        }
    }
    let p = m.round();
    Some(Display {
        hz: r.hz,
        note: note_name(p.clamp(0.0, 127.0) as u8),
        cents: (m - p) * 100.0,
        string: None,
        target_hz: midi_to_hz(p, a4),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(f: f32, sr: f32, n: usize) -> Vec<f32> {
        // a plucked-string-like tone with harmonics
        (0..n)
            .map(|i| {
                let t = i as f32 / sr;
                (1..6)
                    .map(|h| (std::f32::consts::TAU * f * h as f32 * t).sin() / h as f32)
                    .sum::<f32>()
                    * 0.3
            })
            .collect()
    }

    #[test]
    fn detects_low_b_and_high_e() {
        let sr = 48000.0;
        let mut y = Yin::new(2048);
        for f in [30.87f32, 41.2, 82.41, 329.63, 1046.5] {
            let r = y.detect(&tone(f, sr, 4096), sr);
            let cents = 1200.0 * (r.hz / f).log2();
            assert!(cents.abs() < 3.0, "{f} Hz read as {} Hz", r.hz);
        }
    }

    #[test]
    fn locks_to_strings() {
        let d = display(
            Reading {
                hz: 110.5,
                clarity: 0.9,
            },
            440.0,
            Some((Instrument::Guitar6, &[40, 45, 50, 55, 59, 64])),
        )
        .unwrap();
        assert_eq!(d.string, Some(1));
        assert!(d.cents > 0.0 && d.cents < 10.0);
    }
}
