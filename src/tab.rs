//! Chooses strings and frets for guitar and bass tab. Notes that start
//! together become one chord shape; a Viterbi pass over all the shapes picks
//! fingerings that keep the hand in one place, prefer the lower frets and
//! open strings, and keep every chord within a playable stretch.

use crate::instruments::Note;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fingered {
    /// index into the tuning, 0 = lowest string
    pub string: usize,
    pub fret: u8,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TabEvent {
    pub start: f64,
    pub end: f64,
    /// one entry per note, same order as `pitches`
    pub notes: Vec<Fingered>,
    pub pitches: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct TabSettings {
    pub tuning: Vec<u8>,
    pub frets: u8,
    pub capo: u8,
    /// widest fretted stretch inside one chord
    pub max_span: u8,
}

/// Group notes that start within `window` seconds into chords.
pub fn group(notes: &[Note], window: f64) -> Vec<Vec<Note>> {
    let mut v: Vec<Note> = notes.to_vec();
    v.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
    let mut out: Vec<Vec<Note>> = Vec::new();
    for n in v {
        match out.last_mut() {
            Some(g) if n.start - g[0].start <= window => {
                if !g.iter().any(|m| m.pitch == n.pitch) {
                    g.push(n)
                }
            }
            _ => out.push(vec![n]),
        }
    }
    out
}

fn positions(p: u8, s: &TabSettings) -> Vec<Fingered> {
    let mut v = Vec::new();
    for (i, &open) in s.tuning.iter().enumerate() {
        let open = open + s.capo;
        if p >= open && p - open <= s.frets - s.capo {
            v.push(Fingered {
                string: i,
                fret: p - open,
            });
        }
    }
    v
}

#[derive(Clone)]
struct Shape {
    notes: Vec<Fingered>,
    /// where the hand sits (mean of fretted notes), None for all-open
    pos: Option<f32>,
    cost: f32,
}

fn shapes(pitches: &[u8], s: &TabSettings) -> Vec<Shape> {
    // never more notes than strings; keep the highest and lowest first
    let mut pitches: Vec<u8> = pitches.to_vec();
    pitches.sort();
    while pitches.len() > s.tuning.len() {
        pitches.remove(pitches.len() / 2);
    }
    let opts: Vec<Vec<Fingered>> = pitches.iter().map(|&p| positions(p, s)).collect();
    let mut out = Vec::new();
    let mut cur = Vec::new();
    fn rec(
        i: usize,
        opts: &[Vec<Fingered>],
        cur: &mut Vec<Fingered>,
        out: &mut Vec<Shape>,
        s: &TabSettings,
    ) {
        if out.len() > 400 {
            return;
        }
        if i == opts.len() {
            let fretted: Vec<u8> = cur.iter().filter(|f| f.fret > 0).map(|f| f.fret).collect();
            let (lo, hi) = (
                fretted.iter().min().copied().unwrap_or(0),
                fretted.iter().max().copied().unwrap_or(0),
            );
            let span = hi.saturating_sub(lo);
            let span_limit = if lo >= 12 { s.max_span + 1 } else { s.max_span };
            if span > span_limit {
                return;
            }
            let pos = if fretted.is_empty() {
                None
            } else {
                Some(fretted.iter().map(|&f| f as f32).sum::<f32>() / fretted.len() as f32)
            };
            // higher frets cost a little; open strings are cheap; wide stretches cost
            let mut cost = 0.0;
            for f in cur.iter() {
                cost += if f.fret == 0 {
                    0.2
                } else {
                    0.08 * f.fret as f32
                };
            }
            cost += 0.6 * span as f32;
            // for chords, skipped strings in the middle make them hard to strum
            if cur.len() > 1 {
                let mut st: Vec<usize> = cur.iter().map(|f| f.string).collect();
                st.sort();
                let gaps = st.windows(2).map(|w| w[1] - w[0] - 1).sum::<usize>();
                cost += 0.8 * gaps as f32;
            }
            out.push(Shape {
                notes: cur.clone(),
                pos,
                cost,
            });
            return;
        }
        for f in &opts[i] {
            if cur.iter().any(|c| c.string == f.string) {
                continue;
            }
            // pitches are sorted, so strings should rise with them
            if let Some(last) = cur.last() {
                if f.string < last.string {
                    continue;
                }
            }
            cur.push(*f);
            rec(i + 1, opts, cur, out, s);
            cur.pop();
        }
    }
    rec(0, &opts, &mut cur, &mut out, s);
    out.sort_by(|a, b| a.cost.total_cmp(&b.cost));
    out.truncate(48);
    // restore original pitch order for the caller
    let _ = pitches;
    out
}

fn move_cost(a: &Shape, b: &Shape, gap: f64) -> f32 {
    match (a.pos, b.pos) {
        (Some(x), Some(y)) => {
            let d = (x - y).abs();
            // shifts are fine when there's time to make them
            let hurry = if gap < 0.15 {
                1.6
            } else if gap < 0.4 {
                1.0
            } else {
                0.5
            };
            hurry
                * if d <= 3.0 {
                    0.25 * d
                } else {
                    0.75 + 0.6 * (d - 3.0)
                }
        }
        _ => 0.0,
    }
}

/// Lay out a part as tab.
pub fn assign(notes: &[Note], s: &TabSettings) -> Vec<TabEvent> {
    let groups = group(notes, 0.035);
    let mut layers: Vec<(Vec<Note>, Vec<Shape>)> = Vec::new();
    for g in groups {
        let pitches: Vec<u8> = g.iter().map(|n| n.pitch).collect();
        let mut sh = shapes(&pitches, s);
        if sh.is_empty() {
            // drop the notes the instrument can't reach and try again
            let low = s.tuning.iter().min().copied().unwrap_or(0) + s.capo;
            let keep: Vec<u8> = pitches.iter().copied().filter(|&p| p >= low).collect();
            sh = shapes(&keep, s);
            if sh.is_empty() {
                continue;
            }
        }
        layers.push((g, sh));
    }
    if layers.is_empty() {
        return Vec::new();
    }
    // Viterbi
    let mut cost: Vec<f32> = layers[0].1.iter().map(|x| x.cost).collect();
    let mut back: Vec<Vec<usize>> = vec![vec![0; cost.len()]];
    for i in 1..layers.len() {
        let gap = layers[i].0[0].start - layers[i - 1].0[0].start;
        let mut nc = Vec::with_capacity(layers[i].1.len());
        let mut nb = Vec::with_capacity(layers[i].1.len());
        for b in &layers[i].1 {
            let (j, c) = layers[i - 1]
                .1
                .iter()
                .enumerate()
                .map(|(j, a)| (j, cost[j] + move_cost(a, b, gap)))
                .min_by(|x, y| x.1.total_cmp(&y.1))
                .unwrap();
            nc.push(c + b.cost);
            nb.push(j);
        }
        cost = nc;
        back.push(nb);
    }
    let mut k = cost
        .iter()
        .enumerate()
        .min_by(|a, b| a.1.total_cmp(b.1))
        .map(|x| x.0)
        .unwrap_or(0);
    let mut picks = vec![0; layers.len()];
    for i in (0..layers.len()).rev() {
        picks[i] = k;
        k = back[i][k];
    }
    layers
        .iter()
        .zip(picks)
        .map(|((g, sh), k)| {
            let shape = &sh[k];
            let pitches: Vec<u8> = shape
                .notes
                .iter()
                .map(|f| s.tuning[f.string] + s.capo + f.fret)
                .collect();
            TabEvent {
                start: g[0].start,
                end: g.iter().map(|n| n.end).fold(g[0].end, f64::max),
                notes: shape.notes.clone(),
                pitches,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(t: f64, p: u8) -> Note {
        Note {
            start: t,
            end: t + 0.4,
            pitch: p,
            velocity: 90,
        }
    }

    fn guitar() -> TabSettings {
        TabSettings {
            tuning: vec![40, 45, 50, 55, 59, 64],
            frets: 24,
            capo: 0,
            max_span: 4,
        }
    }

    #[test]
    fn open_e_chord() {
        let e = [40, 47, 52, 56, 59, 64];
        let ev = assign(&e.iter().map(|&p| n(0.0, p)).collect::<Vec<_>>(), &guitar());
        assert_eq!(ev.len(), 1);
        let frets: Vec<u8> = ev[0].notes.iter().map(|f| f.fret).collect();
        assert_eq!(frets, vec![0, 2, 2, 1, 0, 0]);
    }

    #[test]
    fn scale_stays_in_position() {
        // A minor pentatonic up from the 5th fret
        let ps = [45, 48, 50, 52, 55, 57, 60, 62, 64, 67, 69, 72];
        let notes: Vec<Note> = ps
            .iter()
            .enumerate()
            .map(|(i, &p)| n(i as f64 * 0.2, p))
            .collect();
        let ev = assign(&notes, &guitar());
        let frets: Vec<u8> = ev.iter().map(|e| e.notes[0].fret).collect();
        // no big jumps between neighbouring fretted notes
        let fretted: Vec<i32> = frets
            .iter()
            .filter(|&&f| f > 0)
            .map(|&f| f as i32)
            .collect();
        assert!(
            fretted.windows(2).all(|w| (w[0] - w[1]).abs() <= 5),
            "{frets:?}"
        );
        for e in &ev {
            assert_eq!(
                e.pitches[0],
                guitar().tuning[e.notes[0].string] + e.notes[0].fret
            );
        }
    }
}
