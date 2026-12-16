//! Turns timed notes into notation: quantized to the song's beat grid (each
//! beat is straight 16ths or triplets, whichever fits better), split into
//! bars with ties, and written as MusicXML (standard staff plus a TAB staff
//! for guitar and bass, grand staff for keys, percussion staff for drums,
//! transposed parts for horns) or as a Standard MIDI File with the song's
//! tempo map.

use crate::analysis::beats::BeatGrid;
use crate::analysis::chords::{ChordSpan, Key, Quality};
use crate::instruments::{Clef, DrumPiece, Instrument};
use crate::project::{Part, Song};
use crate::tab::{self, Fingered, TabSettings};
use std::fmt::Write;

/// Ticks per beat in the quantized score: 16ths are 3, triplet 8ths are 4.
pub const DIV: i64 = 12;

#[derive(Clone, Debug, PartialEq)]
pub struct QNote {
    /// position in ticks from bar 0's downbeat
    pub pos: i64,
    pub dur: i64,
    pub pitches: Vec<u8>,
    pub frets: Vec<Option<Fingered>>,
    pub drums: Vec<DrumPiece>,
}

fn beat_pos(grid: &BeatGrid, t: f64) -> f64 {
    grid.beat_at(t) - grid.first_downbeat as f64
}

/// Decide per beat whether it's straight or triplet, from the onsets in it.
fn beat_feels(onsets: &[f64]) -> std::collections::HashMap<i64, bool> {
    let mut m: std::collections::HashMap<i64, (f64, f64)> = std::collections::HashMap::new();
    for &b in onsets {
        let beat = b.floor() as i64;
        let f = b - beat as f64;
        let e16 = ((f * 4.0).round() / 4.0 - f).abs();
        let e3 = ((f * 3.0).round() / 3.0 - f).abs();
        let s = m.entry(beat).or_default();
        s.0 += e16;
        s.1 += e3;
    }
    // triplets must fit clearly better to win
    m.into_iter()
        .map(|(k, (a, b))| (k, b + 0.02 < a * 0.6))
        .collect()
}

fn snap(b: f64, feels: &std::collections::HashMap<i64, bool>) -> i64 {
    let beat = b.floor() as i64;
    let trip = *feels.get(&beat).unwrap_or(&false);
    let step = if trip { 4 } else { 3 };
    let ticks = (b - beat as f64) * DIV as f64;
    let q = ((ticks / step as f64).round() as i64) * step;
    beat * DIV + q
}

/// Quantize a pitched part (as chords in one voice).
pub fn quantize_part(part: &Part, grid: &BeatGrid) -> Vec<QNote> {
    let notes = part.notes();
    let fingering: Vec<tab::TabEvent> = if part.instrument.is_fretted() {
        tab::assign(
            &notes,
            &TabSettings {
                tuning: part.tuning.clone(),
                frets: part.instrument.frets(),
                capo: part.capo,
                max_span: 4,
            },
        )
    } else {
        Vec::new()
    };
    let onsets: Vec<f64> = notes.iter().map(|n| beat_pos(grid, n.start)).collect();
    let feels = beat_feels(&onsets);
    let mut out: Vec<QNote> = Vec::new();
    if part.instrument.is_fretted() {
        for ev in &fingering {
            let pos = snap(beat_pos(grid, ev.start), &feels);
            let end = snap(beat_pos(grid, ev.end), &feels).max(pos + 2);
            out.push(QNote {
                pos,
                dur: end - pos,
                pitches: ev.pitches.clone(),
                frets: ev.notes.iter().map(|f| Some(*f)).collect(),
                drums: vec![],
            });
        }
    } else {
        for g in tab::group(&notes, 0.035) {
            let pos = snap(beat_pos(grid, g[0].start), &feels);
            let end_t = g.iter().map(|n| n.end).fold(g[0].end, f64::max);
            let end = snap(beat_pos(grid, end_t), &feels).max(pos + 2);
            out.push(QNote {
                pos,
                dur: end - pos,
                pitches: g.iter().map(|n| n.pitch).collect(),
                frets: vec![None; g.len()],
                drums: vec![],
            });
        }
    }
    merge_same_pos(&mut out);
    // single-line instruments: one pitch per position (quantizing can land
    // two neighbouring notes on the same tick)
    let inst = part.instrument;
    let bassy = matches!(inst, Instrument::Bass4 | Instrument::Bass5);
    if bassy || inst.is_horn() || inst == Instrument::Vocals {
        for q in &mut out {
            if q.pitches.len() > 1 {
                let k = if bassy {
                    (0..q.pitches.len()).min_by_key(|&i| q.pitches[i]).unwrap()
                } else {
                    (0..q.pitches.len()).max_by_key(|&i| q.pitches[i]).unwrap()
                };
                q.pitches = vec![q.pitches[k]];
                q.frets = vec![q.frets[k]];
            }
        }
    }
    // one voice: a note ends where the next begins
    for i in 0..out.len().saturating_sub(1) {
        let next = out[i + 1].pos;
        if out[i].pos + out[i].dur > next {
            out[i].dur = next - out[i].pos;
        }
    }
    out.retain(|q| q.dur > 0);
    out
}

fn merge_same_pos(v: &mut Vec<QNote>) {
    v.sort_by_key(|q| q.pos);
    let mut out: Vec<QNote> = Vec::new();
    for q in v.drain(..) {
        match out.last_mut() {
            Some(l) if l.pos == q.pos => {
                for (i, p) in q.pitches.iter().enumerate() {
                    if !l.pitches.contains(p) {
                        l.pitches.push(*p);
                        l.frets.push(q.frets.get(i).copied().flatten());
                    }
                }
                for d in q.drums {
                    if !l.drums.contains(&d) {
                        l.drums.push(d);
                    }
                }
                l.dur = l.dur.max(q.dur);
            }
            _ => out.push(q),
        }
    }
    *v = out;
}

pub fn quantize_drums(part: &Part, grid: &BeatGrid) -> Vec<QNote> {
    let onsets: Vec<f64> = part.drums.iter().map(|h| beat_pos(grid, h.time)).collect();
    let feels = beat_feels(&onsets);
    let mut out: Vec<QNote> = part
        .drums
        .iter()
        .map(|h| QNote {
            pos: snap(beat_pos(grid, h.time), &feels),
            dur: 0,
            pitches: vec![],
            frets: vec![],
            drums: vec![h.piece],
        })
        .collect();
    merge_same_pos(&mut out);
    // a hit lasts until the next one, but never past the end of its beat
    for i in 0..out.len() {
        let beat_end = (out[i].pos.div_euclid(DIV) + 1) * DIV;
        let next = out.get(i + 1).map_or(beat_end, |q| q.pos);
        out[i].dur = (next.min(beat_end) - out[i].pos).max(1);
    }
    // closed and open hat at once means open
    for q in &mut out {
        if q.drums.contains(&DrumPiece::HiHatOpen) {
            q.drums.retain(|d| *d != DrumPiece::HiHatClosed);
        }
    }
    out
}

/// Note values in ticks, with MusicXML type, dots, and whether it's a triplet.
const VALUES: [(i64, &str, u8, bool); 12] = [
    (48, "whole", 0, false),
    (36, "half", 1, false),
    (24, "half", 0, false),
    (18, "quarter", 1, false),
    (12, "quarter", 0, false),
    (9, "eighth", 1, false),
    (8, "quarter", 0, true),
    (6, "eighth", 0, false),
    (4, "eighth", 0, true),
    (3, "16th", 0, false),
    (2, "16th", 0, true),
    (1, "32nd", 0, true),
];

/// Split [pos, pos+dur) into notatable pieces: at barlines, at beats when the
/// note doesn't start on one, and into the table's values.
pub fn pieces(pos: i64, dur: i64, bar_len: i64) -> Vec<(i64, i64)> {
    let mut out = Vec::new();
    let mut p = pos;
    let end = pos + dur;
    while p < end {
        let bar_end = (p.div_euclid(bar_len) + 1) * bar_len;
        let beat_end = (p.div_euclid(DIV) + 1) * DIV;
        let limit = if p % DIV == 0 {
            bar_end.min(end)
        } else {
            beat_end.min(end)
        };
        let len = limit - p;
        // largest value that fits, and stays on the beat grid when it's long
        let v = VALUES
            .iter()
            .map(|v| v.0)
            .find(|&v| {
                v <= len
                    && (v < DIV || (p % DIV == 0 && v % DIV == 0))
                    && !(v == 36 && (p.rem_euclid(bar_len)) % 24 != 0)
            })
            .unwrap_or(1);
        out.push((p, v));
        p += v;
    }
    out
}

fn value_of(d: i64) -> (&'static str, u8, bool) {
    VALUES
        .iter()
        .find(|v| v.0 == d)
        .map(|v| (v.1, v.2, v.3))
        .unwrap_or(("16th", 0, true))
}

fn spell(p: i32, sharps: bool) -> (&'static str, i32, i32) {
    const S: [(&str, i32); 12] = [
        ("C", 0),
        ("C", 1),
        ("D", 0),
        ("D", 1),
        ("E", 0),
        ("F", 0),
        ("F", 1),
        ("G", 0),
        ("G", 1),
        ("A", 0),
        ("A", 1),
        ("B", 0),
    ];
    const F: [(&str, i32); 12] = [
        ("C", 0),
        ("D", -1),
        ("D", 0),
        ("E", -1),
        ("E", 0),
        ("F", 0),
        ("G", -1),
        ("G", 0),
        ("A", -1),
        ("A", 0),
        ("B", -1),
        ("B", 0),
    ];
    let (step, alter) = if sharps {
        S[p.rem_euclid(12) as usize]
    } else {
        F[p.rem_euclid(12) as usize]
    };
    (step, alter, p.div_euclid(12) - 1)
}

fn written_fifths(concert: i32, transpose: i32) -> i32 {
    let mut f = (concert + 7 * transpose).rem_euclid(12);
    if f > 6 {
        f -= 12;
    }
    if f == 6 && concert < 0 {
        f = -6;
    }
    f
}

fn chord_kind(q: Quality) -> &'static str {
    match q {
        Quality::Major => "major",
        Quality::Minor => "minor",
        Quality::Dom7 => "dominant",
        Quality::Maj7 => "major-seventh",
        Quality::Min7 => "minor-seventh",
        Quality::Sus4 => "suspended-fourth",
        Quality::Dim => "diminished",
        Quality::Power => "power",
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

struct Staff {
    number: u8,
    voice: u8,
    tab: bool,
}

#[allow(clippy::too_many_arguments)]
fn write_voice(
    x: &mut String,
    notes: &[QNote],
    bar: i64,
    bar_len: i64,
    staff: &Staff,
    transpose: i32,
    sharps: bool,
    inst: Instrument,
    n_strings: usize,
) {
    let start = bar * bar_len;
    let end = start + bar_len;
    // the notes sounding in this bar, clipped to it, with ties across the line
    let mut events: Vec<(i64, i64, Option<&QNote>, bool, bool)> = Vec::new(); // pos, dur, note, tie_stop, tie_start
    for q in notes {
        let (a, b) = (q.pos, q.pos + q.dur);
        if b <= start || a >= end {
            continue;
        }
        events.push((
            a.max(start),
            b.min(end) - a.max(start),
            Some(q),
            a < start,
            b > end,
        ));
    }
    events.sort_by_key(|e| e.0);
    // fill rests
    let mut filled = Vec::new();
    let mut p = start;
    for e in events {
        if e.0 > p {
            filled.push((p, e.0 - p, None, false, false));
        }
        if e.0 < p {
            continue;
        }
        p = e.0 + e.1;
        filled.push(e);
    }
    if p < end {
        filled.push((p, end - p, None, false, false));
    }
    // whole-bar rest
    if filled.len() == 1 && filled[0].2.is_none() {
        let _ = write!(x, "<note><rest measure=\"yes\"/><duration>{bar_len}</duration><voice>{}</voice><staff>{}</staff></note>", staff.voice, staff.number);
        return;
    }
    for (pos, dur, note, tie_stop0, tie_start_last) in filled {
        let ps = pieces(pos - start, dur, bar_len);
        let np = ps.len();
        for (k, (pp, d)) in ps.into_iter().enumerate() {
            let (ty, dots, trip) = value_of(d);
            let tie_stop = tie_stop0 || k > 0;
            let tie_start = tie_start_last || k + 1 < np;
            let beat_local = pp.rem_euclid(DIV);
            let tuplet = if trip && d < DIV {
                if beat_local == 0 {
                    Some("start")
                } else if beat_local + d == DIV {
                    Some("stop")
                } else {
                    None
                }
            } else if trip && d == 8 {
                // triplet quarter: starts or ends the pair of beats
                if beat_local == 0 {
                    Some("start")
                } else {
                    Some("stop")
                }
            } else {
                None
            };
            let tm = if trip {
                "<time-modification><actual-notes>3</actual-notes><normal-notes>2</normal-notes></time-modification>"
            } else {
                ""
            };
            let dots_xml = "<dot/>".repeat(dots as usize);
            match note {
                None => {
                    let _ = write!(x, "<note><rest/><duration>{d}</duration><voice>{}</voice><type>{ty}</type>{dots_xml}{tm}<staff>{}</staff>", staff.voice, staff.number);
                    if let Some(t) = tuplet {
                        let _ = write!(x, "<notations><tuplet type=\"{t}\"/></notations>");
                    }
                    x.push_str("</note>");
                }
                Some(q) if !q.drums.is_empty() => {
                    for (i, piece) in q.drums.iter().enumerate() {
                        let (step, oct, xhead) = piece.staff();
                        let _ = write!(x, "<note>{}<unpitched><display-step>{step}</display-step><display-octave>{oct}</display-octave></unpitched><duration>{d}</duration>", if i > 0 { "<chord/>" } else { "" });
                        let _ = write!(x, "<instrument id=\"P-drums-{}\"/>", piece.gm());
                        let _ = write!(
                            x,
                            "<voice>{}</voice><type>{ty}</type>{dots_xml}{tm}",
                            staff.voice
                        );
                        let up = !matches!(piece, DrumPiece::Kick | DrumPiece::TomFloor);
                        let _ = write!(x, "<stem>{}</stem>", if up { "up" } else { "down" });
                        if xhead {
                            x.push_str(if *piece == DrumPiece::HiHatOpen {
                                "<notehead>circle-x</notehead>"
                            } else {
                                "<notehead>x</notehead>"
                            });
                        }
                        let _ = write!(x, "<staff>{}</staff>", staff.number);
                        if i == 0 {
                            if let Some(t) = tuplet {
                                let _ = write!(x, "<notations><tuplet type=\"{t}\"/></notations>");
                            }
                        }
                        x.push_str("</note>");
                    }
                }
                Some(q) => {
                    // keys: split the chord between the hands
                    let idx: Vec<usize> = (0..q.pitches.len())
                        .filter(|&i| {
                            inst.clef() != Clef::Grand
                                || ((q.pitches[i] >= 60) == (staff.number == 1))
                        })
                        .collect();
                    if idx.is_empty() {
                        let _ = write!(x, "<note><rest/><duration>{d}</duration><voice>{}</voice><type>{ty}</type>{dots_xml}{tm}<staff>{}</staff></note>", staff.voice, staff.number);
                        continue;
                    }
                    for (j, &i) in idx.iter().enumerate() {
                        let written = q.pitches[i] as i32 + transpose;
                        let (step, alter, oct) = spell(written, sharps);
                        x.push_str("<note>");
                        if j > 0 {
                            x.push_str("<chord/>");
                        }
                        let _ = write!(x, "<pitch><step>{step}</step>");
                        if alter != 0 {
                            let _ = write!(x, "<alter>{alter}</alter>");
                        }
                        let _ = write!(x, "<octave>{oct}</octave></pitch><duration>{d}</duration>");
                        if tie_stop {
                            x.push_str("<tie type=\"stop\"/>");
                        }
                        if tie_start {
                            x.push_str("<tie type=\"start\"/>");
                        }
                        let _ = write!(
                            x,
                            "<voice>{}</voice><type>{ty}</type>{dots_xml}{tm}<staff>{}</staff>",
                            staff.voice, staff.number
                        );
                        let mut nots = String::new();
                        if tie_stop {
                            nots.push_str("<tied type=\"stop\"/>");
                        }
                        if tie_start {
                            nots.push_str("<tied type=\"start\"/>");
                        }
                        if j == 0 {
                            if let Some(t) = tuplet {
                                let _ = write!(nots, "<tuplet type=\"{t}\"/>");
                            }
                        }
                        if staff.tab {
                            if let Some(Some(f)) = q.frets.get(i) {
                                let _ = write!(
                                    nots,
                                    "<technical><string>{}</string><fret>{}</fret></technical>",
                                    n_strings - f.string,
                                    f.fret
                                );
                            }
                        }
                        if !nots.is_empty() {
                            let _ = write!(x, "<notations>{nots}</notations>");
                        }
                        x.push_str("</note>");
                    }
                }
            }
        }
    }
}

/// MusicXML for the chosen parts.
pub fn musicxml(song: &Song, parts: &[&Part]) -> String {
    let grid = &song.grid;
    let bpb = grid.beats_per_bar.max(1) as i64;
    let bar_len = bpb * DIV;
    let key = song.key.unwrap_or(Key {
        tonic: 0,
        minor: false,
    });
    let concert_fifths = key.fifths();
    let q: Vec<Vec<QNote>> = parts
        .iter()
        .map(|p| {
            if p.instrument == Instrument::Drums {
                quantize_drums(p, grid)
            } else {
                quantize_part(p, grid)
            }
        })
        .collect();
    let first_bar = q
        .iter()
        .flatten()
        .map(|n| n.pos.div_euclid(bar_len))
        .min()
        .unwrap_or(0)
        .min(0);
    let last_bar = (beat_pos(grid, song.duration) * DIV as f64 / bar_len as f64).ceil() as i64;
    let last_bar = q
        .iter()
        .flatten()
        .map(|n| (n.pos + n.dur - 1).div_euclid(bar_len))
        .max()
        .unwrap_or(0)
        .max(last_bar - 1);

    let mut x = String::new();
    x.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE score-partwise PUBLIC \"-//Recordare//DTD MusicXML 4.0 Partwise//EN\" \"http://www.musicxml.org/dtds/partwise.dtd\">\n<score-partwise version=\"4.0\">");
    let _ = write!(
        x,
        "<work><work-title>{}</work-title></work>",
        esc(&song.title)
    );
    let _ = write!(x, "<identification><creator type=\"composer\">{}</creator><encoding><software>Orpheus {}</software></encoding></identification>", esc(&song.artist), env!("CARGO_PKG_VERSION"));
    x.push_str("<part-list>");
    for (i, p) in parts.iter().enumerate() {
        let _ = write!(
            x,
            "<score-part id=\"P{}\"><part-name>{}</part-name>",
            i + 1,
            esc(p.instrument.name())
        );
        if p.instrument == Instrument::Drums {
            for piece in DrumPiece::ALL {
                let _ = write!(x, "<score-instrument id=\"P-drums-{}\"><instrument-name>{}</instrument-name></score-instrument>", piece.gm(), piece.name());
            }
            for piece in DrumPiece::ALL {
                let _ = write!(x, "<midi-instrument id=\"P-drums-{}\"><midi-channel>10</midi-channel><midi-unpitched>{}</midi-unpitched></midi-instrument>", piece.gm(), piece.gm() + 1);
            }
        } else {
            let _ = write!(x, "<midi-instrument id=\"P{}-I1\"><midi-channel>{}</midi-channel><midi-program>{}</midi-program></midi-instrument>", i + 1, (i % 9) + 1, p.instrument.gm_program() + 1);
        }
        x.push_str("</score-part>");
    }
    x.push_str("</part-list>");

    for (pi, (p, notes)) in parts.iter().zip(&q).enumerate() {
        let inst = p.instrument;
        let tr = inst.transposition() as i32;
        let fifths = if inst == Instrument::Drums {
            0
        } else {
            written_fifths(concert_fifths, tr)
        };
        let sharps = fifths >= 0;
        let fretted = inst.is_fretted();
        let staves = if fretted || inst.clef() == Clef::Grand {
            2
        } else {
            1
        };
        let _ = write!(x, "<part id=\"P{}\">", pi + 1);
        for (bi, bar) in (first_bar..=last_bar).enumerate() {
            let _ = write!(x, "<measure number=\"{}\">", bi + 1);
            if bi == 0 {
                let _ = write!(x, "<attributes><divisions>{DIV}</divisions><key><fifths>{fifths}</fifths></key><time><beats>{bpb}</beats><beat-type>4</beat-type></time>");
                if staves == 2 {
                    x.push_str("<staves>2</staves>");
                }
                match inst.clef() {
                    Clef::Percussion => x.push_str("<clef><sign>percussion</sign></clef>"),
                    Clef::Bass => x.push_str("<clef><sign>F</sign><line>4</line></clef>"),
                    Clef::Grand => x.push_str("<clef number=\"1\"><sign>G</sign><line>2</line></clef><clef number=\"2\"><sign>F</sign><line>4</line></clef>"),
                    Clef::Treble if fretted => {
                        let bassy = matches!(inst, Instrument::Bass4 | Instrument::Bass5);
                        if bassy {
                            x.push_str("<clef number=\"1\"><sign>F</sign><line>4</line></clef>");
                        } else {
                            x.push_str("<clef number=\"1\"><sign>G</sign><line>2</line><clef-octave-change>-1</clef-octave-change></clef>");
                        }
                        x.push_str("<clef number=\"2\"><sign>TAB</sign><line>5</line></clef>");
                        let _ = write!(x, "<staff-details number=\"2\"><staff-lines>{}</staff-lines>", p.tuning.len());
                        // tuning, string 1 = highest
                        for (k, &open) in p.tuning.iter().rev().enumerate() {
                            let (step, alter, oct) = spell(open as i32, false);
                            let _ = write!(x, "<staff-tuning line=\"{}\"><tuning-step>{step}</tuning-step>", p.tuning.len() - k);
                            if alter != 0 {
                                let _ = write!(x, "<tuning-alter>{alter}</tuning-alter>");
                            }
                            let _ = write!(x, "<tuning-octave>{oct}</tuning-octave></staff-tuning>");
                        }
                        if p.capo > 0 {
                            let _ = write!(x, "<capo>{}</capo>", p.capo);
                        }
                        x.push_str("</staff-details>");
                    }
                    Clef::Treble => x.push_str("<clef><sign>G</sign><line>2</line></clef>"),
                }
                // bass is written an octave up in bass clef too; guitar via the 8vb clef
                let display_tr =
                    if fretted && !matches!(inst, Instrument::Bass4 | Instrument::Bass5) {
                        0
                    } else {
                        tr
                    };
                if display_tr != 0
                    || (fretted && matches!(inst, Instrument::Bass4 | Instrument::Bass5))
                {
                    let t = -tr;
                    let oct = t / 12;
                    let rem = t % 12;
                    let dia = (rem as f64 * 7.0 / 12.0).round() as i32;
                    let _ = write!(x, "<transpose><diatonic>{dia}</diatonic><chromatic>{rem}</chromatic>{}</transpose>", if oct != 0 { format!("<octave-change>{oct}</octave-change>") } else { String::new() });
                }
                x.push_str("</attributes>");
                let _ = write!(x, "<direction placement=\"above\"><direction-type><metronome><beat-unit>quarter</beat-unit><per-minute>{}</per-minute></metronome></direction-type><sound tempo=\"{:.1}\"/></direction>", grid.bpm.round(), grid.bpm);
            }
            // chord symbols in the first part
            if pi == 0 {
                let (a, b) = (grid.bar_time(bar), grid.bar_time(bar + 1));
                for span in song
                    .chords
                    .iter()
                    .filter(|s| s.start < b && s.end > a && s.chord.is_some())
                {
                    let c = span.chord.unwrap();
                    if span.start < a - 0.05 && bi > 0 {
                        continue; // carried over, already shown
                    }
                    let offset = ((beat_pos(grid, span.start.max(a)) * DIV as f64).round() as i64
                        - bar * bar_len)
                        .clamp(0, bar_len - 1);
                    let root = (c.root as i32 + tr).rem_euclid(12);
                    let (step, alter, _) = spell(root, sharps);
                    let _ = write!(x, "<harmony><root><root-step>{step}</root-step>{}</root><kind>{}</kind><offset>{offset}</offset></harmony>", if alter != 0 { format!("<root-alter>{alter}</root-alter>") } else { String::new() }, chord_kind(c.quality));
                }
            }
            let written_tr = if fretted && !matches!(inst, Instrument::Bass4 | Instrument::Bass5) {
                12
            } else {
                tr
            };
            match staves {
                2 if fretted => {
                    write_voice(
                        &mut x,
                        notes,
                        bar,
                        bar_len,
                        &Staff {
                            number: 1,
                            voice: 1,
                            tab: false,
                        },
                        written_tr,
                        sharps,
                        inst,
                        p.tuning.len(),
                    );
                    let _ = write!(x, "<backup><duration>{bar_len}</duration></backup>");
                    write_voice(
                        &mut x,
                        notes,
                        bar,
                        bar_len,
                        &Staff {
                            number: 2,
                            voice: 5,
                            tab: true,
                        },
                        written_tr,
                        sharps,
                        inst,
                        p.tuning.len(),
                    );
                }
                2 => {
                    write_voice(
                        &mut x,
                        notes,
                        bar,
                        bar_len,
                        &Staff {
                            number: 1,
                            voice: 1,
                            tab: false,
                        },
                        tr,
                        sharps,
                        inst,
                        0,
                    );
                    let _ = write!(x, "<backup><duration>{bar_len}</duration></backup>");
                    write_voice(
                        &mut x,
                        notes,
                        bar,
                        bar_len,
                        &Staff {
                            number: 2,
                            voice: 5,
                            tab: false,
                        },
                        tr,
                        sharps,
                        inst,
                        0,
                    );
                }
                _ => write_voice(
                    &mut x,
                    notes,
                    bar,
                    bar_len,
                    &Staff {
                        number: 1,
                        voice: 1,
                        tab: false,
                    },
                    tr,
                    sharps,
                    inst,
                    0,
                ),
            }
            x.push_str("</measure>");
        }
        x.push_str("</part>");
    }
    x.push_str("</score-partwise>\n");
    x
}

/// A Standard MIDI File with one track per part and the song's real tempo
/// map, so it lines up with the recording in a DAW.
pub fn midi(song: &Song, parts: &[&Part]) -> Vec<u8> {
    use midly::num::{u15, u24, u28, u4, u7};
    use midly::{
        Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind,
    };
    const TPQ: f64 = 480.0;
    let grid = &song.grid;
    let origin = grid.beat_at(0.0);
    let tick = |t: f64| ((grid.beat_at(t) - origin) * TPQ).round().max(0.0) as u32;

    let title = song.title.clone().into_bytes();
    let names: Vec<Vec<u8>> = parts
        .iter()
        .map(|p| p.instrument.name().as_bytes().to_vec())
        .collect();
    fn to_track(mut ev: Vec<(u32, TrackEventKind<'_>)>) -> Vec<TrackEvent<'_>> {
        ev.sort_by_key(|e| {
            (
                e.0,
                matches!(
                    e.1,
                    TrackEventKind::Midi {
                        message: MidiMessage::NoteOn { .. },
                        ..
                    }
                ),
            )
        });
        let mut last = 0;
        let mut out: Vec<TrackEvent> = ev
            .into_iter()
            .map(|(t, kind)| {
                let d = t - last;
                last = t;
                TrackEvent {
                    delta: u28::new(d),
                    kind,
                }
            })
            .collect();
        out.push(TrackEvent {
            delta: u28::new(0),
            kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
        });
        out
    }
    let mut tracks: Vec<Vec<TrackEvent>> = Vec::new();
    // tempo track: one tempo per beat, from the tracked beats
    let mut tempo: Vec<(u32, TrackEventKind)> =
        vec![(0, TrackEventKind::Meta(MetaMessage::TrackName(&title)))];
    let b = &grid.beats;
    let tempo_ev = |secs_per_beat: f64| {
        TrackEventKind::Meta(MetaMessage::Tempo(u24::new(
            (secs_per_beat * 1e6).round().clamp(1.0, 16_777_215.0) as u32,
        )))
    };
    if b.len() >= 2 {
        tempo.push((0, tempo_ev(b[1] - b[0])));
        for i in 0..b.len() - 1 {
            tempo.push((tick(b[i]), tempo_ev(b[i + 1] - b[i])));
        }
    } else {
        tempo.push((0, tempo_ev(60.0 / grid.bpm.max(1.0))));
    }
    tempo.push((
        0,
        TrackEventKind::Meta(MetaMessage::TimeSignature(
            grid.beats_per_bar as u8,
            2,
            24,
            8,
        )),
    ));
    tracks.push(to_track(tempo));
    for (i, p) in parts.iter().enumerate() {
        let drums = p.instrument == Instrument::Drums;
        let ch = if drums {
            9
        } else if i >= 9 {
            (i % 15) as u8 + 1
        } else {
            i as u8
        };
        let chn = u4::new(ch);
        let mut ev: Vec<(u32, TrackEventKind)> =
            vec![(0, TrackEventKind::Meta(MetaMessage::TrackName(&names[i])))];
        if !drums {
            ev.push((
                0,
                TrackEventKind::Midi {
                    channel: chn,
                    message: MidiMessage::ProgramChange {
                        program: u7::new(p.instrument.gm_program()),
                    },
                },
            ));
            for n in p.notes() {
                let (a, b) = (tick(n.start), tick(n.end).max(tick(n.start) + 1));
                ev.push((
                    a,
                    TrackEventKind::Midi {
                        channel: chn,
                        message: MidiMessage::NoteOn {
                            key: u7::new(n.pitch.min(127)),
                            vel: u7::new(n.velocity.clamp(1, 127)),
                        },
                    },
                ));
                ev.push((
                    b,
                    TrackEventKind::Midi {
                        channel: chn,
                        message: MidiMessage::NoteOff {
                            key: u7::new(n.pitch.min(127)),
                            vel: u7::new(0),
                        },
                    },
                ));
            }
        } else {
            for h in &p.drums {
                let a = tick(h.time);
                let k = u7::new(h.piece.gm());
                ev.push((
                    a,
                    TrackEventKind::Midi {
                        channel: chn,
                        message: MidiMessage::NoteOn {
                            key: k,
                            vel: u7::new(h.velocity.clamp(1, 127)),
                        },
                    },
                ));
                ev.push((
                    a + 60,
                    TrackEventKind::Midi {
                        channel: chn,
                        message: MidiMessage::NoteOff {
                            key: k,
                            vel: u7::new(0),
                        },
                    },
                ));
            }
        }
        tracks.push(to_track(ev));
    }
    let smf = Smf {
        header: Header::new(Format::Parallel, Timing::Metrical(u15::new(TPQ as u16))),
        tracks,
    };
    let mut out = Vec::new();
    let _ = smf.write_std(&mut out);
    out
}

/// Chord chart as plain text: one line per 4 bars.
pub fn chord_chart(song: &Song) -> String {
    let grid = &song.grid;
    let mut s = format!("{}\n", song.display_name());
    if let Some(k) = song.key {
        let _ = writeln!(s, "Key: {}   Tempo: {:.0} BPM\n", k.name(), grid.bpm);
    }
    let last_bar = grid.bar_of(song.duration).0;
    let mut line = String::new();
    for bar in 0..=last_bar {
        let (a, b) = (grid.bar_time(bar), grid.bar_time(bar + 1));
        let names: Vec<String> = song
            .chords
            .iter()
            .filter(|c: &&ChordSpan| c.end > a + 0.05 && c.start < b - 0.05)
            .map(|c| c.chord.map(|c| c.name()).unwrap_or_else(|| "N.C.".into()))
            .collect();
        let mut dedup: Vec<String> = Vec::new();
        for n in names {
            if dedup.last() != Some(&n) {
                dedup.push(n);
            }
        }
        let _ = write!(line, "| {:<12}", dedup.join(" "));
        if bar % 4 == 3 {
            s.push_str(&line);
            s.push_str("|\n");
            line.clear();
        }
    }
    if !line.is_empty() {
        s.push_str(&line);
        s.push_str("|\n");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instruments::Note;

    fn song_with(part: Part) -> Song {
        Song {
            id: "t".into(),
            title: "Test".into(),
            duration: 8.0,
            grid: BeatGrid::steady(120.0, 0.0, 8.0, 4),
            parts: vec![part],
            ..Default::default()
        }
    }

    #[test]
    fn pieces_split_at_beats_and_bars() {
        assert_eq!(pieces(0, 48, 48), vec![(0, 48)]);
        assert_eq!(pieces(3, 12, 48), vec![(3, 9), (12, 3)]);
        assert_eq!(pieces(36, 24, 48), vec![(36, 12), (48, 12)]);
        assert_eq!(pieces(12, 36, 48), vec![(12, 24), (36, 12)]);
        assert_eq!(pieces(0, 8, 48), vec![(0, 8)]);
    }

    #[test]
    fn quantizes_and_writes_tab() {
        // quarter notes with a little human timing
        let raw: Vec<Note> = [(0.01, 40u8), (0.49, 45), (1.02, 50), (1.5, 55)]
            .iter()
            .map(|&(t, p)| Note {
                start: t,
                end: t + 0.45,
                pitch: p,
                velocity: 90,
            })
            .collect();
        let part = Part {
            stem: "guitar".into(),
            instrument: Instrument::Guitar6,
            tuning: vec![40, 45, 50, 55, 59, 64],
            capo: 0,
            raw,
            drums: vec![],
        };
        let s = song_with(part.clone());
        let q = quantize_part(&part, &s.grid);
        assert_eq!(
            q.iter().map(|n| (n.pos, n.dur)).collect::<Vec<_>>(),
            vec![(0, 12), (12, 12), (24, 12), (36, 12)]
        );
        let x = musicxml(&s, &[&s.parts[0]]);
        assert!(x.contains("<sign>TAB</sign>"));
        assert!(x.contains("<string>6</string><fret>0</fret>"));
        assert!(x.contains("<string>3</string><fret>0</fret>"));
        // guitar is written an octave up: low E2 sounds, E3 is written
        assert!(x.contains("<step>E</step><octave>3</octave>"));
        let bars = x.matches("<measure ").count();
        assert_eq!(bars, 4);
    }

    #[test]
    fn horn_transposes() {
        let raw = vec![Note {
            start: 0.0,
            end: 0.5,
            pitch: 60,
            velocity: 90,
        }];
        let part = Part {
            stem: "other".into(),
            instrument: Instrument::Trumpet,
            tuning: vec![],
            capo: 0,
            raw,
            drums: vec![],
        };
        let s = song_with(part);
        let x = musicxml(&s, &[&s.parts[0]]);
        // concert C4 is a written D4 for B♭ trumpet, and C major becomes D major
        assert!(x.contains("<step>D</step><octave>4</octave>"), "{x}");
        assert!(x.contains("<fifths>2</fifths>"));
        assert!(x.contains("<chromatic>-2</chromatic>"));
    }

    #[test]
    fn midi_has_tracks() {
        let raw = vec![Note {
            start: 0.5,
            end: 1.0,
            pitch: 60,
            velocity: 90,
        }];
        let part = Part {
            stem: "piano".into(),
            instrument: Instrument::Keys,
            tuning: vec![],
            capo: 0,
            raw,
            drums: vec![],
        };
        let s = song_with(part);
        let m = midi(&s, &[&s.parts[0]]);
        let smf = midly::Smf::parse(&m).unwrap();
        assert_eq!(smf.tracks.len(), 2);
    }
}
