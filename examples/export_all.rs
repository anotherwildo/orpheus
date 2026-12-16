//! Developer check: export one song as every instrument.
//!   cargo run --release --example export_all -- <song-id> <out-dir>
use orpheus::instruments::Instrument;
use orpheus::project::{Part, Song};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut song = Song::load(&a[1]).expect("song");
    let out = std::path::PathBuf::from(&a[2]);
    std::fs::create_dir_all(&out).unwrap();
    let raw = song.parts[0].raw.clone();
    // synthetic drums from the beat grid so the drum staff gets exercised
    let drums: Vec<_> = song
        .grid
        .beats
        .iter()
        .enumerate()
        .flat_map(|(i, &t)| {
            use orpheus::instruments::{DrumHit, DrumPiece::*};
            let mut v = vec![DrumHit {
                time: t,
                piece: HiHatClosed,
                velocity: 90,
            }];
            v.push(DrumHit {
                time: t,
                piece: if i % 2 == 0 { Kick } else { Snare },
                velocity: 100,
            });
            v
        })
        .collect();
    for inst in Instrument::ALL {
        let mut p = Part {
            stem: "mix".into(),
            instrument: inst,
            tuning: inst.standard_tuning(),
            capo: 0,
            raw: raw.clone(),
            drums: vec![],
        };
        if inst == Instrument::Drums {
            p.raw.clear();
            p.drums = drums.clone();
        }
        song.parts = vec![p];
        let name = format!("{:?}", inst);
        std::fs::write(
            out.join(format!("{name}.musicxml")),
            orpheus::score::musicxml(&song, &[&song.parts[0]]),
        )
        .unwrap();
        std::fs::write(
            out.join(format!("{name}.mid")),
            orpheus::score::midi(&song, &[&song.parts[0]]),
        )
        .unwrap();
    }
}
