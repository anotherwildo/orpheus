//! The standalone metronome: a steady click with a time signature and an
//! accented downbeat, no song needed. The player owns it and makes the sound;
//! this decides when the beats fall. Also works out a tempo from taps.

use serde::{Deserialize, Serialize};

pub const MIN_BPM: f64 = 20.0;
pub const MAX_BPM: f64 = 300.0;

/// Time signatures offered on the Metronome page: beats in a bar, beat unit.
pub const SIGNATURES: [(u32, u32); 8] = [
    (2, 4),
    (3, 4),
    (4, 4),
    (5, 4),
    (6, 8),
    (7, 8),
    (9, 8),
    (12, 8),
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// clicks per minute, whatever the beat unit (so eighths in 6/8)
    pub bpm: f64,
    pub beats: u32,
    pub unit: u32,
    /// play beat 1 higher than the rest
    pub accent: bool,
    pub gain: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            bpm: 100.0,
            beats: 4,
            unit: 4,
            accent: true,
            gain: 0.7,
        }
    }
}

impl Settings {
    pub fn set_bpm(&mut self, bpm: f64) {
        self.bpm = bpm.round().clamp(MIN_BPM, MAX_BPM);
    }
}

#[derive(Default)]
pub struct Metronome {
    playing: bool,
    /// beats until the next click (a fraction, so the tempo can change mid-beat)
    to_next: f64,
    /// which beat of the bar that click is, from 0
    next: u32,
    /// the beat last clicked, for the screen
    current: Option<u32>,
}

impl Metronome {
    /// Start on beat 1, straight away.
    pub fn start(&mut self) {
        *self = Self {
            playing: true,
            ..Default::default()
        };
    }

    pub fn stop(&mut self) {
        *self = Self::default();
    }

    pub fn playing(&self) -> bool {
        self.playing
    }

    /// The beat of the bar now sounding, from 0.
    pub fn beat(&self) -> Option<u32> {
        self.current
    }

    /// Move on by `n` samples, calling `click(sample, accented)` for each beat.
    pub fn advance(&mut self, s: &Settings, sr: f64, n: usize, mut click: impl FnMut(usize, bool)) {
        if !self.playing || n == 0 {
            return;
        }
        let beats_per_sample = s.bpm.clamp(MIN_BPM, MAX_BPM) / 60.0 / sr;
        loop {
            let at = (self.to_next / beats_per_sample).max(0.0) as usize;
            if at >= n {
                break;
            }
            // the bar may have got shorter since the last beat
            let beat = if self.next < s.beats { self.next } else { 0 };
            click(at, s.accent && beat == 0);
            self.current = Some(beat);
            self.next = beat + 1;
            self.to_next += 1.0;
        }
        self.to_next -= n as f64 * beats_per_sample;
    }
}

/// Works out a tempo from taps.
#[derive(Default)]
pub struct TapTempo {
    taps: Vec<f64>,
}

impl TapTempo {
    const KEEP: usize = 8;

    /// Tap at `now` (seconds). Gives the tempo from the second tap on.
    pub fn tap(&mut self, now: f64) -> Option<f64> {
        if let Some(&last) = self.taps.last() {
            let gap = now - last;
            let changed = self.gap().is_some_and(|g| gap > 1.3 * g || gap < g / 1.3);
            if gap > 60.0 / MIN_BPM {
                self.taps.clear(); // a new count
            } else if changed {
                self.taps = vec![last]; // a new tempo
            }
        }
        self.taps.push(now);
        if self.taps.len() > Self::KEEP {
            self.taps.remove(0);
        }
        self.gap()
            .filter(|&g| g > 0.0)
            .map(|g| (60.0 / g).clamp(MIN_BPM, MAX_BPM))
    }

    /// Average time between the taps so far.
    fn gap(&self) -> Option<f64> {
        let n = self.taps.len();
        (n >= 2).then(|| (self.taps[n - 1] - self.taps[0]) / (n - 1) as f64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clicks(m: &mut Metronome, s: &Settings, sr: f64, blocks: usize, n: usize) -> Vec<(usize, bool)> {
        let mut out = Vec::new();
        for b in 0..blocks {
            m.advance(s, sr, n, |at, acc| out.push((b * n + at, acc)));
        }
        out
    }

    #[test]
    fn keeps_time_without_drifting() {
        // 137 BPM at 44.1 kHz isn't a whole number of samples per beat
        let s = Settings {
            bpm: 137.0,
            beats: 3,
            ..Default::default()
        };
        let sr = 44100.0;
        let mut m = Metronome::default();
        m.start();
        // ten minutes, stopping just short of the beat that would start the next
        let got = clicks(&mut m, &s, sr, (600.0 * sr / 480.0) as usize - 1, 480);
        assert_eq!(got.len(), 1370);
        for (i, &(at, acc)) in got.iter().enumerate() {
            let want = i as f64 * 60.0 / 137.0 * sr;
            assert!((at as f64 - want).abs() <= 1.5, "beat {i}: {at} vs {want}");
            assert_eq!(acc, i % 3 == 0, "beat {i}");
        }
    }

    #[test]
    fn several_beats_in_one_block() {
        let s = Settings {
            bpm: 300.0,
            ..Default::default()
        };
        let mut m = Metronome::default();
        m.start();
        // 0.2 s a beat at 8 kHz
        let got = clicks(&mut m, &s, 8000.0, 1, 8000);
        let at: Vec<usize> = got.iter().map(|c| c.0).collect();
        assert_eq!(at.len(), 5);
        for (i, a) in at.iter().enumerate() {
            assert!(a.abs_diff(i * 1600) <= 1, "{at:?}");
        }
    }

    #[test]
    fn accent_can_be_turned_off() {
        let s = Settings {
            accent: false,
            ..Default::default()
        };
        let mut m = Metronome::default();
        m.start();
        let got = clicks(&mut m, &s, 48000.0, 1000, 512);
        assert!(got.len() > 8 && got.iter().all(|c| !c.1));
    }

    #[test]
    fn changes_while_running() {
        let mut s = Settings {
            bpm: 60.0,
            beats: 12,
            ..Default::default()
        };
        let mut m = Metronome::default();
        m.start();
        clicks(&mut m, &s, 1000.0, 65, 100); // 6.5 s: beat 7 has sounded
        assert_eq!(m.beat(), Some(6));
        // half a beat is left, and at double the tempo that's 0.25 s
        s.bpm = 120.0;
        s.beats = 4;
        let got = clicks(&mut m, &s, 1000.0, 1, 1000);
        assert!(got[0].0.abs_diff(250) <= 1, "{got:?}");
        // the shorter bar starts again from beat 1
        assert!(got[0].1);
    }

    #[test]
    fn silent_until_started() {
        let mut m = Metronome::default();
        assert!(clicks(&mut m, &Settings::default(), 48000.0, 1000, 512).is_empty());
        m.start();
        m.stop();
        assert!(clicks(&mut m, &Settings::default(), 48000.0, 1000, 512).is_empty());
    }

    #[test]
    fn taps_give_a_tempo() {
        let mut t = TapTempo::default();
        assert_eq!(t.tap(10.0), None);
        // uneven taps around 120 BPM
        let mut bpm = 0.0;
        for x in [10.51, 10.99, 11.5, 12.01, 12.5] {
            bpm = t.tap(x).unwrap();
        }
        assert!((bpm - 120.0).abs() < 0.5, "{bpm}");
        // straight on at 80 BPM: the old taps don't drag it
        let bpm = t.tap(13.25).unwrap();
        assert!((bpm - 80.0).abs() < 0.5, "{bpm}");
        // after a pause, start over
        assert_eq!(t.tap(30.0), None);
        assert!((t.tap(31.0).unwrap() - 60.0).abs() < 0.01);
    }
}
