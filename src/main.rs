//! The standalone app. Audio goes through JACK (PipeWire provides it on
//! Fedora), CoreAudio on macOS, or WASAPI (or JACK, if it's running) on Windows,
//! with your instrument on the input for the tuner and scoring.
//!
//! It also works from the command line, without the window:
//!   orpheus --import SONG [--no-stems] [--musicxml OUT.musicxml] [--midi OUT.mid]
//!   orpheus --setup-stems [cpu|nvidia|amd]

// no console window behind the app
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use nih_plug::prelude::*;
use std::path::PathBuf;

/// A Windows app without a console window can still write to the terminal it was
/// started from.
fn use_terminal() {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn AttachConsole(process: u32) -> i32;
        }
        const PARENT: u32 = u32::MAX;
        unsafe { AttachConsole(PARENT) };
    }
}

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
    if args.len() > 1 {
        use_terminal();
    }
    if let Some(code) = cli(&args) {
        std::process::exit(code);
    }
    orpheus::STANDALONE.store(true, std::sync::atomic::Ordering::Relaxed);
    // listen to the default input unless told otherwise
    let given = |args: &[String], name: &str| args.iter().any(|a| a.starts_with(name));
    if !args.iter().any(|a| a == "--help" || a == "-h") {
        if cfg!(target_os = "linux") && !given(&args, "--connect-jack-inputs") {
            args.push("--connect-jack-inputs".into());
            args.push("system:capture_1,system:capture_2".into());
        }
        // "default" is an addition of ours: see packaging/native-audio.sh
        if option_env!("NATIVE_AUDIO").is_some() && !given(&args, "--input-device") {
            args.push("--input-device".into());
            args.push("default".into());
        }
    }
    // a Windows app has no terminal to write to, so say what went wrong in a file
    if cfg!(windows) && std::env::var_os("NIH_LOG").is_none() {
        let dir = orpheus::analysis::stems::data_dir();
        if std::fs::create_dir_all(&dir).is_ok() {
            let log = dir.join("log.txt");
            let _ = std::fs::remove_file(&log);
            std::env::set_var("NIH_LOG", log);
        }
    }
    nih_export_standalone_with_args::<orpheus::Orpheus, _>(args);
}
