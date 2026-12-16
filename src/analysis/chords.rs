//! Chord recognition: beat-synchronous chroma matched against chord
//! templates, smoothed with a Viterbi pass so chords don't flicker; and key
//! detection with the Krumhansl–Kessler profiles.

use super::beats::BeatGrid;
use super::Spectrogram;
use crate::instruments::NOTE_NAMES;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Quality {
    Major,
    Minor,
    Dom7,
    Maj7,
    Min7,
    Sus4,
    Dim,
    Power,
}

impl Quality {
    pub const ALL: [Quality; 8] = [
        Quality::Major,
        Quality::Minor,
        Quality::Dom7,
        Quality::Maj7,
        Quality::Min7,
        Quality::Sus4,
        Quality::Dim,
        Quality::Power,
    ];

    pub fn intervals(self) -> &'static [u8] {
        match self {
            Quality::Major => &[0, 4, 7],
            Quality::Minor => &[0, 3, 7],
            Quality::Dom7 => &[0, 4, 7, 10],
            Quality::Maj7 => &[0, 4, 7, 11],
            Quality::Min7 => &[0, 3, 7, 10],
            Quality::Sus4 => &[0, 5, 7],
            Quality::Dim => &[0, 3, 6],
            Quality::Power => &[0, 7],
        }
    }

    pub fn suffix(self) -> &'static str {
        match self {
            Quality::Major => "",
            Quality::Minor => "m",
            Quality::Dom7 => "7",
            Quality::Maj7 => "maj7",
            Quality::Min7 => "m7",
            Quality::Sus4 => "sus4",
            Quality::Dim => "dim",
            Quality::Power => "5",
        }
    }

    /// Prior: plain triads are far more common than the rest.
    fn bias(self) -> f32 {
        match self {
            Quality::Major | Quality::Minor => 0.0,
            Quality::Dom7 | Quality::Min7 => -0.05,
            Quality::Power => -0.06,
            _ => -0.07,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chord {
    pub root: u8,
    pub quality: Quality,
}

impl Chord {
    pub fn name(&self) -> String {
        format!(
            "{}{}",
            NOTE_NAMES[self.root as usize % 12],
            self.quality.suffix()
        )
    }

    pub fn pitch_classes(&self) -> Vec<u8> {
        self.quality
            .intervals()
            .iter()
            .map(|i| (self.root + i) % 12)
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChordSpan {
    pub start: f64,
    pub end: f64,
    /// None = no chord (silence, or drums only)
    pub chord: Option<Chord>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Key {
    pub tonic: u8,
    pub minor: bool,
}

impl Key {
    pub fn name(&self) -> String {
        format!(
            "{} {}",
            NOTE_NAMES[self.tonic as usize % 12],
            if self.minor { "minor" } else { "major" }
        )
    }

    /// Fifths for the MusicXML key signature (−7..7), concert pitch.
    pub fn fifths(&self) -> i32 {
        let major_tonic = if self.minor {
            (self.tonic + 3) % 12
        } else {
            self.tonic % 12
        };
        // C G D A E B F# / F Bb Eb Ab Db Gb
        const F: [i32; 12] = [0, -5, 2, -3, 4, -1, 6, 1, -4, 3, -2, 5];
        F[major_tonic as usize]
    }
}

/// Chroma vectors, one per spectrogram frame.
pub fn chroma(x: &[f32], sr: f32) -> (Vec<[f32; 12]>, f64) {
    chroma_range(x, sr, 55.0, 1760.0)
}

/// Chroma from the part of the spectrum between `lo_hz` and `hi_hz`.
pub fn chroma_range(x: &[f32], sr: f32, lo_hz: f32, hi_hz: f32) -> (Vec<[f32; 12]>, f64) {
    let spec = Spectrogram::new(x, sr, 8192, 2048);
    let hz = spec.bin_hz();
    let lo = spec.bin(lo_hz);
    let hi = spec.bin(hi_hz);
    let map: Vec<(usize, usize, f32)> = (lo..hi)
        .map(|k| {
            let f = k as f32 * hz;
            let m = 69.0 + 12.0 * (f / 440.0).log2();
            let pc = (m.round() as i32).rem_euclid(12) as usize;
            // de-emphasize bins between semitones
            let w = (1.0 - 2.0 * (m - m.round()).abs()).max(0.0);
            (k, pc, w)
        })
        .collect();
    let out = spec
        .frames
        .iter()
        .map(|fr| {
            let mut c = [0.0f32; 12];
            for &(k, pc, w) in &map {
                c[pc] += w * (1.0 + 20.0 * fr[k]).ln();
            }
            c
        })
        .collect();
    (out, spec.hop as f64 / sr as f64)
}

fn normalize(c: &mut [f32; 12]) -> f32 {
    let n = c.iter().map(|v| v * v).sum::<f32>().sqrt();
    if n > 0.0 {
        c.iter_mut().for_each(|v| *v /= n);
    }
    n
}

/// Chord templates that include each note's first few harmonics, so the
/// overtones of a plain triad don't look like an extra seventh.
pub fn templates() -> Vec<(Chord, [f32; 12])> {
    // pitch-class offsets of harmonics 1–5 and their weights
    const H: [(u8, f32); 5] = [(0, 1.0), (0, 0.6), (7, 0.45), (0, 0.3), (4, 0.25)];
    let mut v = Vec::new();
    for root in 0..12u8 {
        for q in Quality::ALL {
            let mut t = [0.0f32; 12];
            for (i, iv) in q.intervals().iter().enumerate() {
                let w = if i == 0 { 1.0 } else { 0.85 };
                for (off, hw) in H {
                    t[((root + iv + off) % 12) as usize] += w * hw;
                }
            }
            normalize(&mut t);
            v.push((Chord { root, quality: q }, t));
        }
    }
    v
}

/// Chords per beat, merged into spans.
pub fn recognize(x: &[f32], sr: f32, grid: &BeatGrid) -> Vec<ChordSpan> {
    let (ch, frame_s) = chroma(x, sr);
    // the bass says a lot about the root
    let (bass, _) = chroma_range(x, sr, 38.0, 200.0);
    let duration = x.len() as f64 / sr as f64;
    // segment boundaries: beats, or half-second slices when there are none
    let mut bounds: Vec<f64> = if grid.beats.len() > 1 {
        grid.beats.clone()
    } else {
        (0..)
            .map(|i| i as f64 * 0.5)
            .take_while(|&t| t < duration)
            .collect()
    };
    if bounds.first().map_or(true, |&b| b > 0.05) {
        bounds.insert(0, 0.0);
    }
    bounds.push(duration);
    let tmpl = templates();
    let n_states = tmpl.len() + 1; // + no chord
    let mut obs: Vec<Vec<f32>> = Vec::new();
    let mut energies = Vec::new();
    for w in bounds.windows(2) {
        let a = ((w[0] / frame_s) as usize).min(ch.len());
        let b = ((w[1] / frame_s).ceil() as usize).clamp(a + 1, ch.len().max(a + 1));
        let mut c = [0.0f32; 12];
        for fr in &ch[a.min(ch.len().saturating_sub(1))..b.min(ch.len())] {
            for i in 0..12 {
                c[i] += fr[i];
            }
        }
        // subtract the floor so noise doesn't look like every chord at once
        let floor = c.iter().copied().fold(f32::MAX, f32::min);
        c.iter_mut().for_each(|v| *v -= floor);
        let e = normalize(&mut c);
        energies.push(e);
        let mut bc = [0.0f32; 12];
        for fr in &bass[a.min(bass.len().saturating_sub(1))..b.min(bass.len())] {
            for i in 0..12 {
                bc[i] += fr[i];
            }
        }
        let bfloor = bc.iter().copied().fold(f32::MAX, f32::min);
        bc.iter_mut().for_each(|v| *v -= bfloor);
        let bmax = bc.iter().copied().fold(0.0f32, f32::max).max(1e-9);
        let mut row: Vec<f32> = tmpl
            .iter()
            .map(|(ch, t)| {
                t.iter().zip(&c).map(|(a, b)| a * b).sum::<f32>()
                    + ch.quality.bias()
                    + 0.12 * bc[ch.root as usize] / bmax
            })
            .collect();
        row.push(0.0);
        obs.push(row);
    }
    let emax = energies.iter().copied().fold(0.0f32, f32::max).max(1e-9);
    for (row, e) in obs.iter_mut().zip(&energies) {
        let quiet = *e < 0.05 * emax;
        let last = row.len() - 1;
        row[last] = if quiet { 2.0 } else { 0.3 };
    }
    // Viterbi with a constant switch penalty
    let switch = 0.12f32;
    let mut score = obs[0].clone();
    let mut back: Vec<Vec<u16>> = vec![vec![0; n_states]];
    for row in obs.iter().skip(1) {
        let (bi, bs) =
            score
                .iter()
                .enumerate()
                .fold((0, f32::MIN), |a, (i, &s)| if s > a.1 { (i, s) } else { a });
        let mut ns = vec![0.0; n_states];
        let mut nb = vec![0u16; n_states];
        for j in 0..n_states {
            let stay = score[j];
            let (from, s) = if stay >= bs - switch {
                (j, stay)
            } else {
                (bi, bs - switch)
            };
            ns[j] = s + row[j];
            nb[j] = from as u16;
        }
        score = ns;
        back.push(nb);
    }
    let mut k = score
        .iter()
        .enumerate()
        .fold((0, f32::MIN), |a, (i, &s)| if s > a.1 { (i, s) } else { a })
        .0;
    let mut path = vec![0usize; obs.len()];
    for i in (0..obs.len()).rev() {
        path[i] = k;
        k = back[i][k] as usize;
    }
    let mut spans: Vec<ChordSpan> = Vec::new();
    for (i, &s) in path.iter().enumerate() {
        let chord = if s < tmpl.len() {
            Some(tmpl[s].0)
        } else {
            None
        };
        match spans.last_mut() {
            Some(last) if last.chord == chord => last.end = bounds[i + 1],
            _ => spans.push(ChordSpan {
                start: bounds[i],
                end: bounds[i + 1],
                chord,
            }),
        }
    }
    spans
}

const MAJOR: [f32; 12] = [
    6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
];
const MINOR: [f32; 12] = [
    6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
];

fn corr(a: &[f32; 12], b: &[f32]) -> f32 {
    let ma = a.iter().sum::<f32>() / 12.0;
    let mb = b.iter().sum::<f32>() / 12.0;
    let mut n = 0.0;
    let mut da = 0.0;
    let mut db = 0.0;
    for i in 0..12 {
        n += (a[i] - ma) * (b[i] - mb);
        da += (a[i] - ma).powi(2);
        db += (b[i] - mb).powi(2);
    }
    n / (da * db).sqrt().max(1e-9)
}

pub fn key_from_profile(total: &[f32; 12]) -> Key {
    let mut best = (
        f32::MIN,
        Key {
            tonic: 0,
            minor: false,
        },
    );
    for tonic in 0..12u8 {
        for minor in [false, true] {
            let p = if minor { &MINOR } else { &MAJOR };
            let rot: Vec<f32> = (0..12).map(|i| p[(i + 12 - tonic as usize) % 12]).collect();
            let c = corr(total, &rot);
            if c > best.0 {
                best = (c, Key { tonic, minor });
            }
        }
    }
    best.1
}

/// Key from the chords' pitch content, weighted by how long each lasts.
pub fn key_from_chords(spans: &[ChordSpan]) -> Key {
    let mut total = [0.0f32; 12];
    for s in spans {
        if let Some(c) = s.chord {
            let d = (s.end - s.start) as f32;
            for (i, pc) in c.pitch_classes().into_iter().enumerate() {
                total[pc as usize] += d * if i == 0 { 1.5 } else { 1.0 };
            }
        }
    }
    key_from_profile(&total)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(ps: &[u8], sr: f32, dur: f32) -> Vec<f32> {
        (0..(sr * dur) as usize)
            .map(|i| {
                let t = i as f32 / sr;
                ps.iter()
                    .map(|&p| {
                        let f = 440.0 * 2f32.powf((p as f32 - 69.0) / 12.0);
                        (1..4)
                            .map(|h| {
                                (std::f32::consts::TAU * f * h as f32 * t).sin() / (h * h) as f32
                            })
                            .sum::<f32>()
                    })
                    .sum::<f32>()
                    * 0.1
            })
            .collect()
    }

    #[test]
    fn c_am_f_g() {
        let sr = 22050.0;
        let mut x = Vec::new();
        for ch in [
            [48u8, 60, 64, 67],
            [45, 57, 60, 64],
            [41, 57, 60, 65],
            [43, 55, 59, 62],
        ] {
            x.extend(tone(&ch, sr, 2.0));
        }
        let grid = BeatGrid::steady(120.0, 0.0, 8.0, 4);
        let spans = recognize(&x, sr, &grid);
        let names: Vec<String> = spans
            .iter()
            .filter(|s| s.end - s.start > 0.9)
            .filter_map(|s| s.chord.map(|c| c.name()))
            .collect();
        assert_eq!(names, vec!["C", "Am", "F", "G"]);
        assert_eq!(key_from_chords(&spans).name(), "C major");
    }
}
