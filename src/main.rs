//! The standalone app. Audio goes through JACK (PipeWire provides it on
//! Fedora), with your instrument on the input for the tuner and scoring.
//!
//! It also works from the command line, without the window:
//!   orpheus --import SONG [--no-stems] [--musicxml OUT.musicxml] [--midi OUT.mid]
//!   orpheus --setup-stems [cpu|nvidia|amd]

use nih_plug::prelude::*;
use std::path::PathBuf;

fn cli(args: &[String]) -> Option<i32> {
    if let Some(k) = args.iter().position(|a| a == "--setup-stems") {
        use orpheus::analysis::stems::{self, Accel};
        let accel = match args.get(k + 1).map(|s| s.as_str()) {
            Some("nvidia") => Accel::Nvidia,
            Some("amd") => Accel::Amd,
            _ => Accel::Cpu,
        };
        return Some(match stems::setup(accel, &mut |l| eprintln!("{l}")) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("error: {e}");
                1
            }
        });
    }
    let i = args.iter().position(|a| a == "--import")?;
    let file = PathBuf::from(args.get(i + 1)?);
    let value = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|k| args.get(k + 1))
            .map(PathBuf::from)
    };
    let opts = orpheus::project::ImportOptions {
        separate: !args.iter().any(|a| a == "--no-stems"),
        ..Default::default()
    };
    let mut last = String::new();
    let r = orpheus::project::import(&file, &opts, &mut |p, what| {
        if what != last {
            eprintln!("[{:3.0}%] {what}", p * 100.0);
            last = what.to_string();
        }
    });
    match r {
        Ok((song, warning)) => {
            if let Some(w) = warning {
                eprintln!("note: imported without stems: {w}");
            }
            println!("{}", song.display_name());
            if let Some(k) = song.key {
                println!(
                    "key {}  tempo {:.1} BPM  {} beats",
                    k.name(),
                    song.grid.bpm,
                    song.grid.beats.len()
                );
            }
            for p in &song.parts {
                println!(
                    "  {:<8} {:<20} {} notes {} hits",
                    p.stem,
                    p.instrument.name(),
                    p.raw.len(),
                    p.drums.len()
                );
            }
            print!("{}", orpheus::score::chord_chart(&song));
            let parts: Vec<&orpheus::project::Part> = song.parts.iter().collect();
            if let Some(out) = value("--musicxml") {
                if let Err(e) = std::fs::write(&out, orpheus::score::musicxml(&song, &parts)) {
                    eprintln!("{e}");
                    return Some(1);
                }
            }
            if let Some(out) = value("--midi") {
                if let Err(e) = std::fs::write(&out, orpheus::score::midi(&song, &parts)) {
                    eprintln!("{e}");
                    return Some(1);
                }
            }
            Some(0)
        }
        Err(e) => {
            eprintln!("error: {e}");
            Some(1)
        }
    }
}

fn main() {
    let mut args: Vec<String> = std::env::args().collect();
    if let Some(code) = cli(&args) {
        std::process::exit(code);
    }
    orpheus::STANDALONE.store(true, std::sync::atomic::Ordering::Relaxed);
    // listen to the default input unless told otherwise (JACK, on Linux; on
    // macOS CoreAudio's default input is used as it is)
    if cfg!(target_os = "linux")
        && !args.iter().any(|a| a.starts_with("--connect-jack-inputs"))
        && !args.iter().any(|a| a == "--help" || a == "-h")
    {
        args.push("--connect-jack-inputs".into());
        args.push("system:capture_1,system:capture_2".into());
    }
    nih_export_standalone_with_args::<orpheus::Orpheus, _>(args);
}
