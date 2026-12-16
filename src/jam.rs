//! Jam-along: scoring your playing against the transcribed part, and a
//! backing band (drums, bass and pads) generated from the song's chords.

use crate::analysis::beats::BeatGrid;
use crate::analysis::chords::ChordSpan;
use crate::audio::{Stereo, SR};
use crate::instruments::{DrumHit, Note};

/// How a note went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Pending,
    Hit,
    Missed,
}

#[derive(Clone, Debug, Default)]
pub struct Score {
    pub hits: u32,
    pub misses: u32,
    pub streak: u32,
    pub best_streak: u32,
}

impl Score {
    pub fn percent(&self) -> f32 {
        let total = self.hits + self.misses;
        if total == 0 {
            0.0
        } else {
            100.0 * self.hits as f32 / total as f32
        }
    }
}

/// Follows what you play against the notes (pitched parts) or hits (drums).
pub struct Scorer {
    pub notes: Vec<Note>,
    pub hits: Vec<DrumHit>,
    pub marks: Vec<Mark>,
    pub score: Score,
    /// true: any octave counts (good for horns/keys on a different octave)
    pub octave_free: bool,
    /// timing window for drum hits, seconds
    pub window: f64,
    last_t: f64,
}

impl Scorer {
    pub fn for_notes(notes: Vec<Note>) -> Self {
        let n = notes.len();
        Self {
            notes,
            hits: vec![],
            marks: vec![Mark::Pending; n],
            score: Score::default(),
            octave_free: false,
            window: 0.08,
            last_t: f64::MIN,
        }
    }

    pub fn for_drums(hits: Vec<DrumHit>) -> Self {
        let n = hits.len();
        Self {
            notes: vec![],
            hits,
            marks: vec![Mark::Pending; n],
            score: Score::default(),
            octave_free: false,
            window: 0.08,
            last_t: f64::MIN,
        }
    }

    pub fn reset(&mut self) {
        self.marks.iter_mut().for_each(|m| *m = Mark::Pending);
        self.score = Score::default();
        self.last_t = f64::MIN;
    }

    /// Start again from `t` (after a seek or a loop): notes from there on
    /// are pending again; the score keeps running.
    pub fn rewind(&mut self, t: f64) {
        for (i, m) in self.marks.iter_mut().enumerate() {
            let start = self
                .notes
                .get(i)
                .map(|n| n.start)
                .or(self.hits.get(i).map(|h| h.time))
                .unwrap_or(0.0);
            if start >= t - 0.01 {
                *m = Mark::Pending;
            }
        }
        self.last_t = t;
    }

    fn mark(&mut self, i: usize, hit: bool) {
        if self.marks[i] != Mark::Pending {
            return;
        }
        self.marks[i] = if hit { Mark::Hit } else { Mark::Missed };
        if hit {
            self.score.hits += 1;
            self.score.streak += 1;
            self.score.best_streak = self.score.best_streak.max(self.score.streak);
        } else {
            self.score.misses += 1;
            self.score.streak = 0;
        }
    }

    /// Feed one reading: the song time it applies to, the detected pitch
    /// (fractional MIDI) if any, and whether an attack was heard.
    pub fn feed(&mut self, t: f64, pitch: Option<f32>, onset: bool) {
        if t < self.last_t - 0.5 {
            // jumped back (loop): open the notes up again
            self.rewind(t);
        }
        self.last_t = t;
        if !self.hits.is_empty() {
            if onset {
                let w = self.window;
                if let Some(i) = (0..self.hits.len())
                    .filter(|&i| {
                        self.marks[i] == Mark::Pending && (self.hits[i].time - t).abs() <= w
                    })
                    .min_by(|&a, &b| {
                        (self.hits[a].time - t)
                            .abs()
                            .total_cmp(&(self.hits[b].time - t).abs())
                    })
                {
                    self.mark(i, true);
                }
            }
            for i in 0..self.hits.len() {
                if self.marks[i] == Mark::Pending && self.hits[i].time + self.window < t {
                    self.mark(i, false);
                }
            }
            return;
        }
        for i in 0..self.notes.len() {
            let n = self.notes[i];
            if self.marks[i] != Mark::Pending {
                continue;
            }
            // judge in the first part of the note, after a little slack for the attack
            let len = (n.end - n.start).max(0.06);
            let judge_end = n.start + (0.7 * len).max(0.12);
            if t >= n.start - 0.05 && t <= judge_end {
                if let Some(p) = pitch {
                    let d = p - n.pitch as f32;
                    let d = if self.octave_free {
                        (d + 6.0).rem_euclid(12.0) - 6.0
                    } else {
                        d
                    };
                    if d.abs() <= 0.5 {
                        self.mark(i, true);
                    }
                }
            } else if t > judge_end {
                self.mark(i, false);
            }
        }
    }
}

/// Simple onset detector for the live input (attack = a jump in level).
#[derive(Default)]
pub struct OnsetFollower {
    env: f32,
    slow: f32,
    hold: u32,
}

impl OnsetFollower {
    pub fn feed(&mut self, block: &[f32]) -> bool {
        let rms = (block.iter().map(|v| v * v).sum::<f32>() / block.len().max(1) as f32).sqrt();
        self.env = rms;
        let onset = self.hold == 0 && rms > 0.02 && rms > 2.2 * self.slow + 0.005;
        self.slow = 0.9 * self.slow + 0.1 * rms;
        if onset {
            self.hold = 3;
        } else if self.hold > 0 {
            self.hold -= 1;
        }
        onset
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct BackingOptions {
    pub drums: bool,
    pub bass: bool,
    pub pads: bool,
    /// 0 = straight rock, 1 = half-time, 2 = shuffle, 3 = ballad
    pub style: u8,
}

impl Default for BackingOptions {
    fn default() -> Self {
        Self {
            drums: true,
            bass: true,
            pads: true,
            style: 0,
        }
    }
}

pub const STYLES: [&str; 4] = ["Straight", "Half-time", "Shuffle", "Ballad"];

fn add(out: &mut Stereo, at: f64, sig: &[f32], gain: f32, pan: f32) {
    let s = (at * SR as f64) as isize;
    let (gl, gr) = ((1.0 - pan).min(1.0) * gain, (1.0 + pan).min(1.0) * gain);
    for (i, v) in sig.iter().enumerate() {
        let k = s + i as isize;
        if k < 0 || k as usize >= out.len() {
            continue;
        }
        out.l[k as usize] += v * gl;
        out.r[k as usize] += v * gr;
    }
}

struct Kit {
    kick: Vec<f32>,
    snare: Vec<f32>,
    hat: Vec<f32>,
}

fn noise(seed: &mut u32) -> f32 {
    *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
    (*seed >> 8) as f32 / (1u32 << 23) as f32 - 1.0
}

fn kit() -> Kit {
    let sr = SR as f32;
    let mut seed = 7u32;
    let kick = (0..(0.35 * sr) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let f = 50.0 + 90.0 * (-t * 35.0).exp();
            (-t * 9.0).exp() * (std::f32::consts::TAU * f * t).sin()
        })
        .collect();
    let mut lp = 0.0;
    let snare = (0..(0.25 * sr) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let n = noise(&mut seed);
            lp = 0.6 * lp + 0.4 * n;
            0.6 * (-t * 18.0).exp() * lp
                + 0.4 * (-t * 30.0).exp() * (std::f32::consts::TAU * 190.0 * t).sin()
        })
        .collect();
    let mut prev = 0.0;
    let hat = (0..(0.06 * sr) as usize)
        .map(|i| {
            let t = i as f32 / sr;
            let n = noise(&mut seed);
            let hp = n - prev;
            prev = n;
            0.5 * (-t * 70.0).exp() * hp
        })
        .collect();
    Kit { kick, snare, hat }
}

fn bass_note(p: u8, dur: f64) -> Vec<f32> {
    let sr = SR as f32;
    let f = 440.0 * 2f32.powf((p as f32 - 69.0) / 12.0);
    let n = (dur as f32 * sr) as usize;
    let mut lp = 0.0f32;
    (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            // a soft saw through a one-pole low-pass, plucked envelope
            let saw = 2.0 * (f * t).fract() - 1.0;
            lp += 0.08 * (saw - lp);
            let env = (1.0 - (-t * 400.0).exp())
                * (-t * 2.5).exp()
                * (1.0 - (i as f32 / n as f32).powi(8));
            lp * env
        })
        .collect()
}

fn pad(pcs: &[u8], dur: f64) -> Vec<f32> {
    let sr = SR as f32;
    let n = (dur as f32 * sr) as usize;
    let freqs: Vec<f32> = pcs
        .iter()
        .map(|&pc| 440.0 * 2f32.powf(((pc as f32 + 60.0) - 69.0) / 12.0))
        .collect();
    let fade = (0.08 * sr) as usize;
    (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            let env = (i.min(n - i).min(fade) as f32 / fade as f32).min(1.0);
            let s: f32 = freqs
                .iter()
                .map(|&f| {
                    (std::f32::consts::TAU * f * t).sin()
                        + 0.3 * (std::f32::consts::TAU * f * 1.003 * t).sin()
                })
                .sum();
            env * s / freqs.len().max(1) as f32
        })
        .collect()
}

/// Render a backing band for the whole song.
pub fn backing(grid: &BeatGrid, chords: &[ChordSpan], duration: f64, o: &BackingOptions) -> Stereo {
    let mut out = Stereo::silent((duration * SR as f64) as usize + SR as usize);
    let k = kit();
    let bpb = grid.beats_per_bar.max(1) as i64;
    let beats = &grid.beats;
    let chord_at = |t: f64| {
        chords
            .iter()
            .find(|c| c.start <= t + 0.01 && c.end > t + 0.01)
            .and_then(|c| c.chord)
    };
    for i in 0..beats.len() {
        let t = beats[i];
        let next = beats
            .get(i + 1)
            .copied()
            .unwrap_or(t + 60.0 / grid.bpm.max(1.0));
        let len = next - t;
        let in_bar = (i as i64 - grid.first_downbeat as i64).rem_euclid(bpb);
        let playing = chord_at(t).is_some();
        if o.drums && playing {
            let (kick, snare) = match o.style {
                1 => (in_bar == 0, in_bar == 2),
                3 => (in_bar == 0 || in_bar == 2, in_bar == 1 || in_bar == 3),
                _ => (in_bar == 0 || in_bar == 2, in_bar == 1 || in_bar == 3),
            };
            if kick {
                add(&mut out, t, &k.kick, 0.8, 0.0);
            }
            if snare {
                add(
                    &mut out,
                    t,
                    &k.snare,
                    if o.style == 3 { 0.35 } else { 0.6 },
                    0.0,
                );
            }
            match o.style {
                2 => {
                    add(&mut out, t, &k.hat, 0.35, 0.3);
                    add(&mut out, t + len * 2.0 / 3.0, &k.hat, 0.25, 0.3);
                }
                3 => add(&mut out, t, &k.hat, 0.2, 0.3),
                _ => {
                    add(&mut out, t, &k.hat, 0.35, 0.3);
                    add(&mut out, t + len / 2.0, &k.hat, 0.25, 0.3);
                }
            }
        }
        if let Some(c) = chord_at(t) {
            if o.bass {
                let root = 36 + c.root % 12;
                let root = if root > 43 { root - 12 } else { root };
                let play = match o.style {
                    3 => in_bar == 0,
                    1 => in_bar == 0 || in_bar == 2,
                    _ => true,
                };
                if play {
                    let d = if o.style == 3 {
                        len * bpb as f64 * 0.95
                    } else {
                        len * 0.9
                    };
                    // walk to the fifth on beat 3 now and then
                    let p = if in_bar == 2 && o.style == 0 {
                        root + 7
                    } else {
                        root
                    };
                    add(&mut out, t, &bass_note(p, d), 0.5, -0.1);
                }
            }
        }
    }
    if o.pads {
        for c in chords {
            if let Some(ch) = c.chord {
                if c.end - c.start > 0.1 {
                    add(
                        &mut out,
                        c.start,
                        &pad(&ch.pitch_classes(), c.end - c.start),
                        0.12,
                        0.0,
                    );
                }
            }
        }
    }
    // keep it out of clipping
    let peak = out
        .l
        .iter()
        .chain(&out.r)
        .fold(0.0f32, |a, v| a.max(v.abs()));
    if peak > 0.9 {
        let g = 0.9 / peak;
        out.l
            .iter_mut()
            .chain(out.r.iter_mut())
            .for_each(|v| *v *= g);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::chords::{Chord, Quality};

    #[test]
    fn scores_notes() {
        let notes = vec![
            Note {
                start: 1.0,
                end: 1.5,
                pitch: 60,
                velocity: 90,
            },
            Note {
                start: 2.0,
                end: 2.5,
                pitch: 64,
                velocity: 90,
            },
        ];
        let mut s = Scorer::for_notes(notes);
        let mut t = 0.9;
        while t < 3.0 {
            let p = if (1.0..1.4).contains(&t) {
                Some(60.1)
            } else if (2.0..2.4).contains(&t) {
                Some(62.0)
            } else {
                None
            };
            s.feed(t, p, false);
            t += 0.025;
        }
        assert_eq!(s.marks, vec![Mark::Hit, Mark::Missed]);
        assert_eq!(s.score.percent(), 50.0);
    }

    #[test]
    fn scores_drums() {
        let hits = vec![
            DrumHit {
                time: 1.0,
                piece: crate::instruments::DrumPiece::Kick,
                velocity: 100,
            },
            DrumHit {
                time: 1.5,
                piece: crate::instruments::DrumPiece::Snare,
                velocity: 100,
            },
        ];
        let mut s = Scorer::for_drums(hits);
        s.feed(1.03, None, true);
        s.feed(1.7, None, false);
        assert_eq!(s.marks, vec![Mark::Hit, Mark::Missed]);
    }

    #[test]
    fn renders_backing() {
        let grid = BeatGrid::steady(120.0, 0.0, 4.0, 4);
        let chords = vec![ChordSpan {
            start: 0.0,
            end: 4.0,
            chord: Some(Chord {
                root: 9,
                quality: Quality::Minor,
            }),
        }];
        let b = backing(&grid, &chords, 4.0, &BackingOptions::default());
        assert!(b.l.iter().any(|v| v.abs() > 0.1));
        assert!(b.l.iter().all(|v| v.abs() <= 0.91));
    }
}
