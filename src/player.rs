//! The playback engine, run on the audio thread: mixes the stems (with mute,
//! solo and level), stretches them with Signalsmith Stretch so tempo and
//! pitch are independent, loops A–B with a count-in and a speed trainer,
//! and adds a click and the generated backing track. The standalone
//! metronome plays through it too, in place of a song.

use crate::analysis::beats::BeatGrid;
use crate::audio::{Stereo, SR};
use crate::metronome::{self, Metronome};
use serde::{Deserialize, Serialize};
use signalsmith_stretch::Stretch;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StemMix {
    pub name: String,
    pub gain: f32,
    pub mute: bool,
    pub solo: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Trainer {
    pub on: bool,
    /// speed the trainer starts at and climbs from
    pub start: f32,
    pub target: f32,
    /// added after every `every` passes of the loop
    pub step: f32,
    pub every: u32,
}

impl Default for Trainer {
    fn default() -> Self {
        Self {
            on: false,
            start: 0.6,
            target: 1.0,
            step: 0.05,
            every: 2,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub speed: f32,
    pub transpose: f32,
    /// fine tune in cents, for recordings that aren't at A=440
    pub cents: f32,
    pub loop_on: bool,
    pub loop_a: f64,
    pub loop_b: f64,
    pub count_in: bool,
    pub click: bool,
    pub click_gain: f32,
    pub backing_gain: f32,
    pub backing_on: bool,
    pub monitor: bool,
    pub monitor_gain: f32,
    pub master: f32,
    pub trainer: Trainer,
    pub metronome: metronome::Settings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            speed: 1.0,
            transpose: 0.0,
            cents: 0.0,
            loop_on: false,
            loop_a: 0.0,
            loop_b: 0.0,
            count_in: true,
            click: false,
            click_gain: 0.5,
            backing_gain: 0.8,
            backing_on: false,
            monitor: false,
            monitor_gain: 1.0,
            master: 1.0,
            trainer: Trainer::default(),
            metronome: Default::default(),
        }
    }
}

pub struct Player {
    pub s: Settings,
    pub stems: Vec<(Arc<Stereo>, StemMix)>,
    pub backing: Option<Arc<Stereo>>,
    pub grid: BeatGrid,
    pub length: usize,
    /// source position in 44.1 kHz frames (what's being fed to the stretcher)
    pub pos: f64,
    pub playing: bool,
    /// plays instead of the song, never along with it
    pub metronome: Metronome,
    /// output frames of count-in left, and when its clicks fall
    count_left: usize,
    count_step: usize,
    pub loops_done: u32,
    host_sr: f64,
    stretch: Stretch,
    applied: (f32, f32, f64),
    inbuf: Vec<f32>,
    outbuf: Vec<f32>,
    carry: f64,
    /// the click sounding now: samples played, accented, level
    click_phase: Option<(usize, bool, f32)>,
    /// clicks in this block: sample, accented, level
    pending_clicks: Vec<(usize, bool, f32)>,
    /// set when the trainer changes the speed, for the screen
    pub speed_changed: bool,
    pub ended: bool,
}

const MAX_SPEED: f32 = 1.5;

impl Player {
    pub fn new(sr: f64, max_block: usize) -> Self {
        let mut p = Self {
            s: Settings::default(),
            stems: Vec::new(),
            backing: None,
            grid: BeatGrid::default(),
            length: 0,
            pos: 0.0,
            playing: false,
            metronome: Metronome::default(),
            count_left: 0,
            count_step: 0,
            loops_done: 0,
            host_sr: sr,
            stretch: Stretch::preset_default(2, SR),
            applied: (f32::NAN, f32::NAN, 0.0),
            inbuf: Vec::new(),
            outbuf: Vec::new(),
            carry: 0.0,
            click_phase: None,
            pending_clicks: Vec::new(),
            speed_changed: false,
            ended: false,
        };
        p.set_sample_rate(sr, max_block);
        p
    }

    pub fn set_sample_rate(&mut self, sr: f64, max_block: usize) {
        self.host_sr = sr;
        let max_in =
            ((max_block.max(64) as f64) * MAX_SPEED as f64 * SR as f64 / sr).ceil() as usize + 16;
        self.inbuf = vec![0.0; 2 * max_in];
        self.outbuf = vec![0.0; 2 * max_block.max(64)];
        self.pending_clicks.reserve(64);
        self.stretch.reset();
        self.applied = (f32::NAN, f32::NAN, 0.0);
    }

    pub fn load(&mut self, stems: Vec<(Arc<Stereo>, StemMix)>, grid: BeatGrid) {
        self.length = stems.iter().map(|(a, _)| a.len()).max().unwrap_or(0);
        self.stems = stems;
        self.grid = grid;
        self.backing = None;
        self.pos = 0.0;
        self.playing = false;
        self.s.loop_on = false;
        self.s.loop_a = 0.0;
        self.s.loop_b = self.length as f64 / SR as f64;
        self.stretch.reset();
    }

    pub fn unload(&mut self) {
        self.stems.clear();
        self.backing = None;
        self.length = 0;
        self.playing = false;
    }

    /// Where the listener is, in seconds of the song (what's coming out of
    /// the speakers, allowing for the stretcher's delay).
    pub fn time(&self) -> f64 {
        let lat = self.stretch.output_latency() as f64 * self.s.speed as f64 * SR as f64
            / self.host_sr
            + self.stretch.input_latency() as f64;
        ((self.pos - lat).max(0.0)) / SR as f64
    }

    pub fn duration(&self) -> f64 {
        self.length as f64 / SR as f64
    }

    pub fn seek(&mut self, t: f64) {
        self.pos = (t.max(0.0) * SR as f64).min(self.length as f64);
        self.stretch.reset();
        self.carry = 0.0;
        self.ended = false;
    }

    pub fn play(&mut self) {
        if self.length == 0 {
            return;
        }
        if self.pos as usize >= self.length {
            self.seek(if self.s.loop_on { self.s.loop_a } else { 0.0 });
        }
        if self.s.trainer.on && self.s.loop_on {
            self.s.speed = self.s.trainer.start;
            self.speed_changed = true;
        }
        self.metronome.stop();
        self.loops_done = 0;
        self.playing = true;
        if self.s.count_in {
            let beat_s = 60.0 / self.grid.bpm.max(30.0) / self.s.speed.max(0.1) as f64;
            self.count_step = (beat_s * self.host_sr) as usize;
            self.count_left = self.count_step * self.grid.beats_per_bar.max(1) as usize;
        } else {
            self.count_left = 0;
        }
    }

    pub fn counting_in(&self) -> bool {
        self.count_left > 0
    }

    pub fn stop(&mut self) {
        self.playing = false;
        self.count_left = 0;
    }

    /// Start the metronome, stopping the song if it's playing.
    pub fn start_metronome(&mut self) {
        self.stop();
        self.metronome.start();
    }

    fn update_stretch(&mut self) {
        let want = (self.s.transpose, self.s.cents, self.host_sr);
        if want != self.applied {
            // the stretcher works at 44.1 kHz; at another host rate the
            // output would be off-pitch by the ratio, so correct for it
            let rate_fix = SR as f64 / self.host_sr;
            let factor = 2f64.powf((self.s.transpose as f64 + self.s.cents as f64 / 100.0) / 12.0)
                * rate_fix;
            self.stretch.set_transpose_factor(factor as f32, None);
            self.applied = want;
        }
    }

    fn mix_into(&self, start: usize, out: &mut [f32]) {
        let any_solo = self.stems.iter().any(|(_, m)| m.solo);
        let frames = out.len() / 2;
        out.iter_mut().for_each(|v| *v = 0.0);
        for (a, m) in &self.stems {
            let audible = if any_solo { m.solo } else { !m.mute };
            if !audible || m.gain <= 0.0 {
                continue;
            }
            let end = (start + frames).min(a.len());
            if start >= end {
                continue;
            }
            for (i, k) in (start..end).enumerate() {
                out[2 * i] += a.l[k] * m.gain;
                out[2 * i + 1] += a.r[k] * m.gain;
            }
        }
        if self.s.backing_on {
            if let Some(b) = &self.backing {
                let end = (start + frames).min(b.len());
                for (i, k) in (start.min(end)..end).enumerate() {
                    out[2 * i] += b.l[k] * self.s.backing_gain;
                    out[2 * i + 1] += b.r[k] * self.s.backing_gain;
                }
            }
        }
    }

    fn click(&mut self, at: usize, accent: bool, gain: f32) {
        if self.pending_clicks.len() < self.pending_clicks.capacity() {
            self.pending_clicks.push((at, accent, gain));
        }
    }

    /// Render the next block. `input` is the live instrument (for monitoring).
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], input: Option<(&[f32], &[f32])>) {
        let n = l.len().min(r.len());
        l[..n].iter_mut().for_each(|v| *v = 0.0);
        r[..n].iter_mut().for_each(|v| *v = 0.0);
        self.pending_clicks.clear();
        let mut done = 0;

        // count-in
        if self.playing && self.count_left > 0 {
            let total = self.count_step * self.grid.beats_per_bar.max(1) as usize;
            let elapsed = total - self.count_left;
            let k = n.min(self.count_left);
            for i in 0..k {
                let e = elapsed + i;
                if e % self.count_step.max(1) == 0 {
                    self.click(i, e == 0, self.s.click_gain);
                }
            }
            self.count_left -= k;
            done = k;
        }

        if self.playing && done < n && self.length > 0 {
            self.update_stretch();
            let out_frames = n - done;
            let ratio = self.s.speed.clamp(0.1, MAX_SPEED) as f64 * SR as f64 / self.host_sr;
            let want = out_frames as f64 * ratio + self.carry;
            let in_frames = (want.floor() as usize).min(self.inbuf.len() / 2);
            self.carry = want - in_frames as f64;

            // gather input, wrapping at the loop end
            let mut filled = 0;
            let mut inbuf = std::mem::take(&mut self.inbuf);
            while filled < in_frames {
                let (lo, hi) = if self.s.loop_on && self.s.loop_b > self.s.loop_a + 0.05 {
                    (
                        (self.s.loop_a * SR as f64) as usize,
                        ((self.s.loop_b * SR as f64) as usize).min(self.length),
                    )
                } else {
                    (0, self.length)
                };
                let p = self.pos as usize;
                if p >= hi {
                    if self.s.loop_on && hi > lo {
                        self.pos = lo as f64;
                        self.loops_done += 1;
                        self.advance_trainer();
                        continue;
                    }
                    // end of song: pad with silence, then stop
                    inbuf[2 * filled..2 * in_frames]
                        .iter_mut()
                        .for_each(|v| *v = 0.0);
                    self.ended = true;
                    break;
                }
                let k = (in_frames - filled).min(hi - p);
                // clicks on beats inside this stretch of source
                if self.s.click {
                    let (t0, t1) = (p as f64 / SR as f64, (p + k) as f64 / SR as f64);
                    let i0 = self.grid.beats.partition_point(|&b| b < t0);
                    let mut i = i0;
                    while i < self.grid.beats.len() && self.grid.beats[i] < t1 {
                        let src_off = (self.grid.beats[i] - t0) * SR as f64 + filled as f64;
                        let out_off = done + (src_off / ratio) as usize;
                        let accent = (i as i64 - self.grid.first_downbeat as i64)
                            .rem_euclid(self.grid.beats_per_bar.max(1) as i64)
                            == 0;
                        if out_off < n {
                            self.click(out_off, accent, self.s.click_gain);
                        }
                        i += 1;
                    }
                }
                self.mix_into(p, &mut inbuf[2 * filled..2 * (filled + k)]);
                filled += k;
                self.pos += k as f64;
            }
            let mut outbuf = std::mem::take(&mut self.outbuf);
            self.stretch
                .process(&inbuf[..2 * in_frames], &mut outbuf[..2 * out_frames]);
            let m = self.s.master;
            for i in 0..out_frames {
                l[done + i] = outbuf[2 * i] * m;
                r[done + i] = outbuf[2 * i + 1] * m;
            }
            self.inbuf = inbuf;
            self.outbuf = outbuf;
            if self.ended {
                self.playing = false;
            }
        }

        let mut metronome = std::mem::take(&mut self.metronome);
        let m = self.s.metronome.clone();
        metronome.advance(&m, self.host_sr, n, |at, accent| {
            self.click(at, accent, m.gain)
        });
        self.metronome = metronome;

        // click sound: a short decaying sine, higher on the downbeat
        let mut clicks = std::mem::take(&mut self.pending_clicks);
        clicks.sort_unstable_by_key(|c| c.0);
        let sr = self.host_sr as f32;
        let mut ci = 0;
        let mut cur = self.click_phase;
        for i in 0..n {
            while ci < clicks.len() && clicks[ci].0 == i {
                cur = Some((0, clicks[ci].1, clicks[ci].2));
                ci += 1;
            }
            if let Some((k, acc, g)) = cur {
                let len = (0.03 * sr) as usize;
                if k >= len {
                    cur = None;
                    continue;
                }
                let f = if acc { 1500.0 } else { 1000.0 };
                let t = k as f32 / sr;
                let v = g
                    * (std::f32::consts::TAU * f * t).sin()
                    * (1.0 - k as f32 / len as f32).powi(2);
                l[i] += v;
                r[i] += v;
                cur = Some((k + 1, acc, g));
            }
        }
        self.click_phase = cur;
        self.pending_clicks = clicks;

        if self.s.monitor {
            if let Some((il, ir)) = input {
                let g = self.s.monitor_gain;
                for i in 0..n.min(il.len()) {
                    l[i] += il[i] * g;
                    r[i] += ir.get(i).copied().unwrap_or(il[i]) * g;
                }
            }
        }
    }

    fn advance_trainer(&mut self) {
        let t = &self.s.trainer;
        if !t.on || t.every == 0 {
            return;
        }
        if self.loops_done % t.every == 0 && self.s.speed < t.target {
            self.s.speed = (self.s.speed + t.step).min(t.target);
            self.speed_changed = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(f: f32, secs: f32) -> Stereo {
        let n = (secs * SR as f32) as usize;
        let l: Vec<f32> = (0..n)
            .map(|i| 0.5 * (std::f32::consts::TAU * f * i as f32 / SR as f32).sin())
            .collect();
        Stereo { r: l.clone(), l }
    }

    fn run(p: &mut Player, secs: f64, sr: f64) -> Vec<f32> {
        let mut out = Vec::new();
        let block = 512;
        let mut l = vec![0.0; block];
        let mut r = vec![0.0; block];
        for _ in 0..(secs * sr / block as f64) as usize {
            p.process(&mut l, &mut r, None);
            out.extend_from_slice(&l);
        }
        out
    }

    fn freq(x: &[f32], sr: f32) -> f32 {
        let zc = x.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        zc as f32 * sr / x.len() as f32
    }

    #[test]
    fn half_speed_keeps_pitch_at_48k() {
        let sr = 48000.0;
        let mut p = Player::new(sr, 512);
        let grid = BeatGrid::steady(120.0, 0.0, 4.0, 4);
        p.load(
            vec![(
                Arc::new(tone(440.0, 4.0)),
                StemMix {
                    name: "a".into(),
                    gain: 1.0,
                    mute: false,
                    solo: false,
                },
            )],
            grid,
        );
        p.s.speed = 0.5;
        p.s.count_in = false;
        p.play();
        let out = run(&mut p, 2.0, sr);
        let f = freq(&out[(0.5 * sr) as usize..], sr as f32);
        assert!((f - 440.0).abs() < 6.0, "{f}");
        // half speed: two seconds of output used about one second of song
        assert!(
            (p.pos / SR as f64 - 1.0).abs() < 0.05,
            "{}",
            p.pos / SR as f64
        );
    }

    #[test]
    fn transposes_and_loops() {
        let sr = 44100.0;
        let mut p = Player::new(sr, 512);
        p.load(
            vec![(
                Arc::new(tone(440.0, 4.0)),
                StemMix {
                    name: "a".into(),
                    gain: 1.0,
                    mute: false,
                    solo: false,
                },
            )],
            BeatGrid::steady(120.0, 0.0, 4.0, 4),
        );
        p.s.transpose = 12.0;
        p.s.count_in = false;
        p.s.loop_on = true;
        p.s.loop_a = 1.0;
        p.s.loop_b = 1.5;
        p.seek(1.0);
        p.play();
        let out = run(&mut p, 2.0, sr);
        let f = freq(&out[(0.3 * sr) as usize..], sr as f32);
        assert!((f - 880.0).abs() < 12.0, "{f}");
        assert!(p.loops_done >= 3);
        assert!(p.pos >= SR as f64 && p.pos <= 1.5 * SR as f64 + 1.0);
    }

    #[test]
    fn trainer_speeds_up() {
        let sr = 44100.0;
        let mut p = Player::new(sr, 512);
        p.load(
            vec![(
                Arc::new(tone(220.0, 2.0)),
                StemMix {
                    name: "a".into(),
                    gain: 1.0,
                    mute: false,
                    solo: false,
                },
            )],
            BeatGrid::steady(120.0, 0.0, 2.0, 4),
        );
        p.s.count_in = false;
        p.s.loop_on = true;
        p.s.loop_a = 0.0;
        p.s.loop_b = 0.25;
        p.s.trainer = Trainer {
            on: true,
            start: 0.5,
            target: 0.7,
            step: 0.1,
            every: 1,
        };
        p.play();
        run(&mut p, 3.0, sr);
        assert!((p.s.speed - 0.7).abs() < 1e-6);
    }

    /// Where the clicks start in a rendering, and how long each one's wave is.
    fn heard(out: &[f32]) -> Vec<(usize, usize)> {
        let mut v: Vec<(usize, usize)> = Vec::new();
        let mut quiet = usize::MAX;
        for (i, w) in out.windows(2).enumerate() {
            if w[1] != 0.0 && quiet > 1000 {
                let up = |from: usize| {
                    (from..out.len() - 1).find(|&k| out[k] <= 0.0 && out[k + 1] > 0.0)
                };
                let a = up(i).unwrap();
                v.push((i, up(a + 1).unwrap() - a));
            }
            quiet = if w[1] == 0.0 { quiet.saturating_add(1) } else { 0 };
        }
        v
    }

    #[test]
    fn metronome_plays_without_a_song() {
        let sr = 48000.0;
        let mut p = Player::new(sr, 512);
        p.s.metronome.set_bpm(150.0);
        p.s.metronome.beats = 3;
        assert!(run(&mut p, 0.5, sr).iter().all(|&v| v == 0.0));
        p.start_metronome();
        let got = heard(&run(&mut p, 4.0, sr));
        assert_eq!(got.len(), 10, "{got:?}");
        for (i, &(at, wave)) in got.iter().enumerate() {
            assert!(at.abs_diff(i * 19200) <= 2, "{got:?}");
            // 1500 Hz on beat 1, 1000 Hz on the others
            let want = if i % 3 == 0 { 32 } else { 48 };
            assert!(wave.abs_diff(want) <= 1, "{got:?}");
        }
        p.metronome.stop();
        run(&mut p, 0.1, sr);
        assert!(run(&mut p, 1.0, sr).iter().all(|&v| v == 0.0));
    }

    #[test]
    fn metronome_and_song_take_turns() {
        let sr = 44100.0;
        let mut p = Player::new(sr, 512);
        p.start_metronome();
        p.play(); // no song: nothing to play, so the metronome carries on
        assert!(p.metronome.playing());
        p.load(
            vec![(
                Arc::new(tone(220.0, 4.0)),
                StemMix {
                    name: "a".into(),
                    gain: 1.0,
                    mute: false,
                    solo: false,
                },
            )],
            BeatGrid::steady(120.0, 0.0, 4.0, 4),
        );
        p.play();
        assert!(p.playing && !p.metronome.playing());
        p.start_metronome();
        assert!(!p.playing && p.metronome.playing());
    }

    #[test]
    fn settings_from_before_the_metronome_still_load() {
        let s: Settings = serde_json::from_str(r#"{"speed":0.5,"click":true}"#).unwrap();
        assert_eq!(s.speed, 0.5);
        assert_eq!(s.metronome, metronome::Settings::default());
    }

    #[test]
    fn count_in_delays_start() {
        let sr = 44100.0;
        let mut p = Player::new(sr, 512);
        p.load(
            vec![(
                Arc::new(tone(220.0, 4.0)),
                StemMix {
                    name: "a".into(),
                    gain: 1.0,
                    mute: false,
                    solo: false,
                },
            )],
            BeatGrid::steady(120.0, 0.0, 4.0, 4),
        );
        p.play();
        run(&mut p, 1.0, sr);
        // a 4-beat count-in at 120 BPM lasts 2 s
        assert_eq!(p.pos, 0.0);
    }
}
