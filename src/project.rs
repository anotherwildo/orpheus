//! The song library. Each imported song is a folder under
//! `~/.local/share/orpheus/songs/` holding the decoded mix, its stems, and
//! `song.json` with everything the analysis found.

use crate::analysis::beats::BeatGrid;
use crate::analysis::chords::{ChordSpan, Key};
use crate::analysis::stems::{self, Model};
use crate::analysis::{beats, chords, drums, notes};
use crate::audio::{self, Stereo, SR};
use crate::instruments::{DrumHit, Instrument, Note};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Part {
    /// which stem it was transcribed from
    pub stem: String,
    pub instrument: Instrument,
    pub tuning: Vec<u8>,
    pub capo: u8,
    /// as transcribed (concert pitch, before fitting to the instrument)
    pub raw: Vec<Note>,
    pub drums: Vec<DrumHit>,
}

impl Part {
    pub fn notes(&self) -> Vec<Note> {
        notes::for_instrument(&self.raw, self.instrument)
    }

    pub fn set_instrument(&mut self, inst: Instrument) {
        if inst != self.instrument {
            self.instrument = inst;
            self.tuning = inst.standard_tuning();
            self.capo = 0;
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Song {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub source: String,
    pub duration: f64,
    /// stem names, in the order they're mixed; "mix" when not separated
    pub stems: Vec<String>,
    pub grid: BeatGrid,
    pub chords: Vec<ChordSpan>,
    pub key: Option<Key>,
    pub parts: Vec<Part>,
    pub imported: String,
}

pub fn library_dir() -> PathBuf {
    stems::data_dir().join("songs")
}

impl Song {
    pub fn dir(&self) -> PathBuf {
        library_dir().join(&self.id)
    }

    pub fn stem_path(&self, name: &str) -> PathBuf {
        if name == "mix" {
            self.dir().join("mix.wav")
        } else {
            self.dir().join("stems").join(format!("{name}.wav"))
        }
    }

    pub fn save(&self) -> Result<(), String> {
        std::fs::create_dir_all(self.dir()).map_err(|e| e.to_string())?;
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let tmp = self.dir().join("song.json.tmp");
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        std::fs::rename(tmp, self.dir().join("song.json")).map_err(|e| e.to_string())
    }

    pub fn load(id: &str) -> Result<Song, String> {
        let p = library_dir().join(id).join("song.json");
        let text = std::fs::read_to_string(&p).map_err(|e| e.to_string())?;
        serde_json::from_str(&text).map_err(|e| e.to_string())
    }

    /// Load the stems' audio, in `stems` order.
    pub fn load_audio(&self) -> Result<Vec<(String, Stereo)>, String> {
        self.stems
            .iter()
            .map(|n| audio::read_wav(&self.stem_path(n)).map(|a| (n.clone(), a)))
            .collect()
    }

    pub fn display_name(&self) -> String {
        if self.artist.is_empty() {
            self.title.clone()
        } else {
            format!("{} — {}", self.artist, self.title)
        }
    }
}

/// Every song in the library, newest first.
pub fn list() -> Vec<Song> {
    let mut v: Vec<Song> = std::fs::read_dir(library_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Song::load(&e.file_name().to_string_lossy()).ok())
        .collect();
    v.sort_by(|a, b| b.imported.cmp(&a.imported));
    v
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_matches('-').chars().take(48).collect::<String>();
    if out.is_empty() {
        "song".into()
    } else {
        out
    }
}

fn now_stamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{secs:012}")
}

/// Default instrument for a Demucs stem.
pub fn instrument_for_stem(name: &str) -> Option<Instrument> {
    match name {
        "guitar" => Some(Instrument::Guitar6),
        "bass" => Some(Instrument::Bass4),
        "piano" => Some(Instrument::Keys),
        "vocals" => Some(Instrument::Vocals),
        "other" => Some(Instrument::Keys),
        "drums" => Some(Instrument::Drums),
        "mix" => Some(Instrument::Keys),
        _ => None,
    }
}

#[derive(Clone, Debug)]
pub struct ImportOptions {
    pub separate: bool,
    pub model: Model,
    /// Demucs "shifts": 2+ is cleaner and proportionally slower
    pub shifts: u32,
}

impl Default for ImportOptions {
    fn default() -> Self {
        Self {
            separate: true,
            model: Model::SixStem,
            shifts: 1,
        }
    }
}

/// Import a song: decode, separate, analyze, transcribe. `progress` gets a
/// fraction (0–1) and what's happening. Returns the saved song; if stem
/// separation isn't available the song is still imported, with the full
/// mix as its only stem, and the reason is in the second value.
pub fn import(
    path: &Path,
    opts: &ImportOptions,
    progress: &mut dyn FnMut(f32, &str),
) -> Result<(Song, Option<String>), String> {
    progress(0.0, "Reading the file");
    let (mix, tags) = audio::decode(path)?;
    let title = tags.title.clone().unwrap_or_else(|| "Untitled".into());
    let artist = tags.artist.clone().unwrap_or_default();
    let mut id = slug(&format!("{artist} {title}"));
    if library_dir().join(&id).exists() {
        id = format!("{id}-{}", &now_stamp()[6..]);
    }
    let mut song = Song {
        id,
        title,
        artist,
        source: path.to_string_lossy().into_owned(),
        duration: mix.len() as f64 / SR as f64,
        stems: vec!["mix".into()],
        imported: now_stamp(),
        ..Default::default()
    };
    std::fs::create_dir_all(song.dir().join("stems")).map_err(|e| e.to_string())?;
    audio::write_wav(&song.stem_path("mix"), &mix, SR)?;
    progress(0.04, "Reading the file");

    // 1. stems
    let mut warning = None;
    if opts.separate {
        let r = stems::separate(
            &song.stem_path("mix"),
            &song.dir().join("stems"),
            opts.model,
            opts.shifts,
            &mut |f, what| progress(0.05 + 0.6 * f, what),
        );
        match r {
            Ok(names) if !names.is_empty() => song.stems = names,
            Ok(_) => warning = Some("Demucs produced no stems".into()),
            Err(e) => warning = Some(e),
        }
    }
    let audio = song.load_audio()?;
    let get = |n: &str| {
        audio
            .iter()
            .find(|(name, _)| name == n)
            .map(|(_, a)| a.mono())
    };

    // 2. beats, with the bass and drums as the low end for downbeats
    progress(0.66, "Finding the beat");
    let low = match (get("drums"), get("bass")) {
        (Some(d), Some(b)) => Some(d.iter().zip(&b).map(|(x, y)| x + y).collect::<Vec<f32>>()),
        (Some(d), None) => Some(d),
        _ => None,
    };
    let mono_mix = mix.mono();
    let ds = |x: &[f32]| crate::analysis::resample(x, SR as f32, 22050.0);
    let mm = ds(&mono_mix);
    song.grid = beats::analyze(&mm, 22050.0, low.as_deref().map(ds).as_deref());

    // 3. chords from everything harmonic
    progress(0.7, "Working out the chords");
    let harmonic: Vec<f32> = if song.stems.len() > 1 {
        let mut h = vec![0.0f32; mono_mix.len()];
        for (name, a) in &audio {
            if name != "drums" && name != "vocals" {
                for (o, v) in h.iter_mut().zip(a.mono()) {
                    *o += v;
                }
            }
        }
        h
    } else {
        mono_mix.clone()
    };
    song.chords = chords::recognize(&ds(&harmonic), 22050.0, &song.grid);
    song.key = Some(chords::key_from_chords(&song.chords));

    // 4. parts
    let pitched: Vec<&(String, Stereo)> = audio.iter().filter(|(n, _)| n != "drums").collect();
    let total = pitched.len() + 1;
    for (i, (name, a)) in pitched.iter().enumerate() {
        progress(
            0.74 + 0.24 * i as f32 / total as f32,
            &format!("Transcribing {name}"),
        );
        let inst = instrument_for_stem(name).unwrap_or(Instrument::Keys);
        let raw = notes::transcribe(&a.mono(), SR as f32, inst)?;
        song.parts.push(Part {
            stem: name.clone(),
            instrument: inst,
            tuning: inst.standard_tuning(),
            capo: 0,
            raw,
            drums: vec![],
        });
    }
    if let Some(d) = get("drums") {
        progress(
            0.74 + 0.24 * (total - 1) as f32 / total as f32,
            "Transcribing drums",
        );
        song.parts.push(Part {
            stem: "drums".into(),
            instrument: Instrument::Drums,
            tuning: vec![],
            capo: 0,
            raw: vec![],
            drums: drums::transcribe(&d, SR as f32),
        });
    }
    song.save()?;
    progress(1.0, "Done");
    Ok((song, warning))
}

pub fn delete(song: &Song) -> Result<(), String> {
    if song.id.is_empty() || song.id.contains('/') || song.id.contains("..") {
        return Err("bad song id".into());
    }
    std::fs::remove_dir_all(song.dir()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        assert_eq!(slug("Led Zeppelin  Black Dog!"), "led-zeppelin-black-dog");
        assert_eq!(slug("  "), "song");
    }
}
