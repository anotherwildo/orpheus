//! Orpheus: learn songs by ear. Import a song and it's split into stems
//! (vocals, drums, bass, guitar, piano, other), transcribed to tab and sheet
//! music, and ready to practice with: slow it down without changing pitch,
//! loop a section with a speed trainer, mute your part and play along, get
//! scored, jam over a generated backing band, use the metronome, and tune up.
//! Runs as an app and as a CLAP/VST3 plugin.

pub mod analysis;
pub mod audio;
mod gui;
mod tutor;
mod support;
pub mod instruments;
pub mod jam;
pub mod metronome;
pub mod player;
pub mod project;
pub mod score;
pub mod tab;
pub mod tuner;

use analysis::stems::{Accel, Model};
use instruments::Instrument;
use jam::BackingOptions;
use nih_plug::params::persist::PersistentField;
use nih_plug::prelude::*;
use nih_plug_egui::EguiState;
use parking_lot::Mutex;
use player::{Player, StemMix};
use project::{ImportOptions, Song};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Set by the standalone app before it starts.
pub static STANDALONE: AtomicBool = AtomicBool::new(false);

/// The last few seconds of the live input, for the tuner and scoring.
pub struct InputRing {
    pub buf: Vec<f32>,
    pub write: usize,
    /// total samples ever written
    pub count: u64,
    /// song time (seconds) at the end of the last block, and whether the song was playing
    pub song_time: f64,
    pub playing: bool,
    pub sample_rate: f32,
    pub speed: f32,
}

impl InputRing {
    fn new() -> Self {
        Self {
            buf: vec![0.0; 1 << 15],
            write: 0,
            count: 0,
            song_time: 0.0,
            playing: false,
            sample_rate: 48000.0,
            speed: 1.0,
        }
    }

    pub fn push(&mut self, x: &[f32]) {
        let n = self.buf.len();
        for &v in x {
            self.buf[self.write] = v;
            self.write = (self.write + 1) % n;
        }
        self.count += x.len() as u64;
    }

    /// The most recent `k` samples, oldest first.
    pub fn latest(&self, k: usize, out: &mut Vec<f32>) {
        let n = self.buf.len();
        let k = k.min(n);
        out.clear();
        for i in 0..k {
            out.push(self.buf[(self.write + n - k + i) % n]);
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Job {
    pub title: String,
    pub progress: f32,
    pub detail: String,
    pub log: Vec<String>,
    pub running: bool,
}

pub enum Request {
    Import(PathBuf),
    Open(String),
    Delete(String),
    SetupEngine(Accel),
    CheckEngine,
    Backing,
    SaveSong,
    Export {
        kind: ExportKind,
        path: PathBuf,
        parts: Vec<usize>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportKind {
    MusicXml,
    Midi,
    ChordChart,
    Stem,
}

/// Settings kept between runs (and in a DAW project).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AppState {
    pub player: player::Settings,
    pub model: Model,
    pub shifts: u32,
    pub separate: bool,
    pub a4: f32,
    pub tuner_instrument: Option<Instrument>,
    pub tuner_tuning: Vec<u8>,
    pub song: Option<String>,
    pub practice_part: usize,
    pub backing: BackingOptions,
    pub octave_free: bool,
    pub accel: Accel,
    /// Interface size multiplier (1.0 = 100%).
    pub ui_scale: f32,
    /// Grow text and controls with the window instead of just adding space.
    pub ui_fit: bool,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            player: player::Settings::default(),
            model: Model::SixStem,
            shifts: 1,
            separate: true,
            a4: 440.0,
            tuner_instrument: Some(Instrument::Guitar6),
            tuner_tuning: Instrument::Guitar6.standard_tuning(),
            song: None,
            practice_part: 0,
            backing: BackingOptions::default(),
            octave_free: false,
            accel: Accel::Cpu,
            ui_scale: 1.0,
            ui_fit: true,
        }
    }
}

/// Everything the screen, the audio thread and the worker share.
pub struct Shared {
    pub player: Mutex<Player>,
    pub input: Mutex<InputRing>,
    pub song: Mutex<Option<Song>>,
    pub library: Mutex<Vec<Song>>,
    pub job: Mutex<Job>,
    pub engine: Mutex<analysis::stems::EngineInfo>,
    pub app: Mutex<AppState>,
    pub status: Mutex<Option<(String, Instant)>>,
    /// bumped when the song or its parts change, so the screen rebuilds views
    pub song_version: std::sync::atomic::AtomicU64,
    requests: Mutex<Sender<Request>>,
    receiver: Mutex<Option<Receiver<Request>>>,
    worker_started: AtomicBool,
}

impl Shared {
    pub fn say(&self, s: impl Into<String>) {
        *self.status.lock() = Some((s.into(), Instant::now()));
    }

    pub fn request(&self, r: Request) {
        let _ = self.requests.lock().send(r);
    }

    fn app_file() -> PathBuf {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(dirs::config_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("orpheus").join("app.json")
    }

    /// Copy the player's settings into the saved state.
    fn capture(&self) -> AppState {
        let mut a = self.app.lock().clone();
        a.player = self.player.lock().s.clone();
        a.song = self.song.lock().as_ref().map(|s| s.id.clone());
        a
    }

    fn restore(&self, a: AppState) {
        {
            let mut p = self.player.lock();
            let (lo, la, lb) = (p.s.loop_on, p.s.loop_a, p.s.loop_b);
            p.s = a.player.clone();
            // loop points belong to the open song
            p.s.loop_on = lo;
            p.s.loop_a = la;
            p.s.loop_b = lb;
        }
        let song = a.song.clone();
        *self.app.lock() = a;
        if let Some(id) = song {
            self.request(Request::Open(id));
        }
    }
}

pub struct StateField(pub Arc<Shared>);

impl<'a> PersistentField<'a, String> for StateField {
    fn set(&self, text: String) {
        if let Ok(s) = serde_json::from_str::<AppState>(&text) {
            self.0.restore(s);
        }
    }

    fn map<F, R>(&self, f: F) -> R
    where
        F: Fn(&String) -> R,
    {
        let text = serde_json::to_string(&self.0.capture()).unwrap_or_default();
        f(&text)
    }
}

#[derive(Params)]
pub struct OrpheusParams {
    #[persist = "editor-state"]
    editor_state: Arc<EguiState>,
    #[persist = "state"]
    state: StateField,
}

pub struct Orpheus {
    params: Arc<OrpheusParams>,
    shared: Arc<Shared>,
    scratch: Vec<f32>,
    host_was_playing: bool,
}

impl Default for Orpheus {
    fn default() -> Self {
        let (tx, rx) = channel();
        let shared = Arc::new(Shared {
            player: Mutex::new(Player::new(48000.0, 1024)),
            input: Mutex::new(InputRing::new()),
            song: Mutex::new(None),
            library: Mutex::new(Vec::new()),
            job: Mutex::new(Job::default()),
            engine: Mutex::new(Default::default()),
            app: Mutex::new(AppState::default()),
            status: Mutex::new(None),
            song_version: Default::default(),
            requests: Mutex::new(tx),
            receiver: Mutex::new(Some(rx)),
            worker_started: AtomicBool::new(false),
        });
        if STANDALONE.load(Ordering::Relaxed) {
            if let Ok(text) = std::fs::read_to_string(Shared::app_file()) {
                if let Ok(s) = serde_json::from_str::<AppState>(&text) {
                    shared.restore(s);
                }
            }
        }
        let params = Arc::new(OrpheusParams {
            editor_state: EguiState::from_size(gui::WIDTH, gui::HEIGHT),
            state: StateField(shared.clone()),
        });
        Self {
            params,
            shared,
            scratch: Vec::new(),
            host_was_playing: false,
        }
    }
}

fn open_song(sh: &Shared, id: &str) -> Result<(), String> {
    let song = Song::load(id)?;
    let audio = song.load_audio()?;
    let stems: Vec<(Arc<audio::Stereo>, StemMix)> = audio
        .into_iter()
        .map(|(name, a)| {
            (
                Arc::new(a),
                StemMix {
                    name,
                    gain: 1.0,
                    mute: false,
                    solo: false,
                },
            )
        })
        .collect();
    {
        let mut p = sh.player.lock();
        p.load(stems, song.grid.clone());
    }
    let title = song.display_name();
    *sh.song.lock() = Some(song);
    sh.song_version.fetch_add(1, Ordering::Relaxed);
    {
        let mut app = sh.app.lock();
        app.song = Some(id.to_string());
    }
    // the backing band is rendered fresh for each song
    sh.request(Request::Backing);
    sh.say(format!("Opened {title}"));
    Ok(())
}

fn run_job(
    sh: &Arc<Shared>,
    title: &str,
    f: impl FnOnce(&Arc<Shared>, &mut dyn FnMut(f32, &str)) -> Result<String, String>,
) {
    *sh.job.lock() = Job {
        title: title.into(),
        running: true,
        ..Default::default()
    };
    let sh2 = sh.clone();
    let mut progress = move |p: f32, what: &str| {
        let mut j = sh2.job.lock();
        j.progress = p;
        if j.detail != what {
            j.detail = what.to_string();
            if j.log.len() > 200 {
                j.log.remove(0);
            }
            j.log.push(what.to_string());
        }
    };
    let r = f(sh, &mut progress);
    let mut j = sh.job.lock();
    j.running = false;
    match r {
        Ok(msg) => {
            j.progress = 1.0;
            j.detail = msg.clone();
            drop(j);
            sh.say(msg);
        }
        Err(e) => {
            j.detail = format!("Error: {e}");
            let d = j.detail.clone();
            j.log.push(d);
            drop(j);
            sh.say(format!("{title} failed: {e}"));
        }
    }
}

fn handle(sh: &Arc<Shared>, req: Request) {
    match req {
        Request::Import(path) => {
            let opts = {
                let a = sh.app.lock();
                ImportOptions {
                    separate: a.separate,
                    model: a.model,
                    shifts: a.shifts,
                }
            };
            run_job(sh, "Importing", |sh, progress| {
                let (song, warning) = project::import(&path, &opts, progress)?;
                *sh.library.lock() = project::list();
                open_song(sh, &song.id)?;
                Ok(match warning {
                    Some(w) => format!("Imported without stems ({w})"),
                    None => format!("Imported {}", song.display_name()),
                })
            });
        }
        Request::Open(id) => {
            if let Err(e) = open_song(sh, &id) {
                sh.say(format!("Couldn't open the song: {e}"));
            }
        }
        Request::Delete(id) => {
            if let Ok(song) = Song::load(&id) {
                let is_open = sh.song.lock().as_ref().map(|s| s.id == id).unwrap_or(false);
                if is_open {
                    sh.player.lock().unload();
                    *sh.song.lock() = None;
                    sh.song_version.fetch_add(1, Ordering::Relaxed);
                }
                match project::delete(&song) {
                    Ok(()) => sh.say(format!("Deleted {}", song.display_name())),
                    Err(e) => sh.say(format!("Couldn't delete: {e}")),
                }
            }
            *sh.library.lock() = project::list();
        }
        Request::SetupEngine(accel) => {
            run_job(sh, "Setting up stem separation", |sh, progress| {
                let mut step = 0.0f32;
                analysis::stems::setup(accel, &mut |line| {
                    step = (step + 0.01).min(0.95);
                    progress(step, line);
                })?;
                *sh.engine.lock() = analysis::stems::check();
                Ok("Stem separation is ready".into())
            });
        }
        Request::CheckEngine => {
            *sh.engine.lock() = analysis::stems::check();
        }
        Request::Backing => {
            let song = sh.song.lock().clone();
            if let Some(song) = song {
                let opts = sh.app.lock().backing.clone();
                let b = jam::backing(&song.grid, &song.chords, song.duration, &opts);
                sh.player.lock().backing = Some(Arc::new(b));
            }
        }
        Request::SaveSong => {
            let song = sh.song.lock().clone();
            if let Some(s) = song {
                if let Err(e) = s.save() {
                    sh.say(format!("Couldn't save: {e}"));
                }
                *sh.library.lock() = project::list();
            }
        }
        Request::Export { kind, path, parts } => {
            let song = sh.song.lock().clone();
            let Some(song) = song else { return };
            let chosen: Vec<&project::Part> =
                parts.iter().filter_map(|&i| song.parts.get(i)).collect();
            let r = match kind {
                ExportKind::MusicXml => std::fs::write(&path, score::musicxml(&song, &chosen))
                    .map_err(|e| e.to_string()),
                ExportKind::Midi => {
                    std::fs::write(&path, score::midi(&song, &chosen)).map_err(|e| e.to_string())
                }
                ExportKind::ChordChart => {
                    std::fs::write(&path, score::chord_chart(&song)).map_err(|e| e.to_string())
                }
                ExportKind::Stem => {
                    // the stems as the player hears them right now (mute/solo/levels);
                    // copy the list first so the audio thread isn't kept waiting
                    let (stems, length) = {
                        let p = sh.player.lock();
                        (p.stems.clone(), p.length)
                    };
                    let any_solo = stems.iter().any(|(_, m)| m.solo);
                    let mut out = audio::Stereo::silent(length);
                    for (a, m) in &stems {
                        if (any_solo && !m.solo) || (!any_solo && m.mute) {
                            continue;
                        }
                        for i in 0..a.len().min(length) {
                            out.l[i] += a.l[i] * m.gain;
                            out.r[i] += a.r[i] * m.gain;
                        }
                    }
                    audio::write_wav(&path, &out, audio::SR)
                }
            };
            match r {
                Ok(()) => sh.say(format!("Saved {}", path.display())),
                Err(e) => sh.say(format!("Couldn't save: {e}")),
            }
        }
    }
}

fn start_worker(sh: &Arc<Shared>) {
    if sh.worker_started.swap(true, Ordering::Relaxed) {
        return;
    }
    let Some(rx) = sh.receiver.lock().take() else {
        return;
    };
    let weak = Arc::downgrade(sh);
    let _ = std::thread::Builder::new()
        .name("orpheus-worker".into())
        .spawn(move || {
            if let Some(sh) = weak.upgrade() {
                *sh.library.lock() = project::list();
                *sh.engine.lock() = analysis::stems::check();
            }
            let mut last_save = Instant::now();
            let mut last_state = String::new();
            loop {
                match rx.recv_timeout(Duration::from_millis(250)) {
                    Ok(req) => {
                        let Some(sh) = weak.upgrade() else { return };
                        handle(&sh, req);
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                    Err(_) => {}
                }
                let Some(sh) = weak.upgrade() else { return };
                if STANDALONE.load(Ordering::Relaxed)
                    && last_save.elapsed() > Duration::from_secs(3)
                {
                    last_save = Instant::now();
                    let text = serde_json::to_string_pretty(&sh.capture()).unwrap_or_default();
                    if text != last_state {
                        let f = Shared::app_file();
                        let _ = std::fs::create_dir_all(f.parent().unwrap());
                        if std::fs::write(&f, &text).is_ok() {
                            last_state = text;
                        }
                    }
                }
            }
        });
}

impl Plugin for Orpheus {
    const NAME: &'static str = "Orpheus";
    const VENDOR: &'static str = "William Maitland";
    const URL: &'static str = "https://github.com/anotherwildo/orpheus";
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[
        AudioIOLayout {
            main_input_channels: NonZeroU32::new(2),
            main_output_channels: NonZeroU32::new(2),
            ..AudioIOLayout::const_default()
        },
        AudioIOLayout {
            main_input_channels: NonZeroU32::new(1),
            main_output_channels: NonZeroU32::new(2),
            ..AudioIOLayout::const_default()
        },
    ];

    const MIDI_INPUT: MidiConfig = MidiConfig::None;
    const MIDI_OUTPUT: MidiConfig = MidiConfig::None;
    const SAMPLE_ACCURATE_AUTOMATION: bool = false;

    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    fn editor(&mut self, _executor: AsyncExecutor<Self>) -> Option<Box<dyn Editor>> {
        gui::create(self.shared.clone(), self.params.editor_state.clone())
    }

    fn initialize(
        &mut self,
        _layout: &AudioIOLayout,
        cfg: &BufferConfig,
        _ctx: &mut impl InitContext<Self>,
    ) -> bool {
        // The app is told its --period-size (512), but JACK and PipeWire can send
        // bigger blocks than that, so leave room for them.
        let max_block = (cfg.max_buffer_size as usize).max(8192);
        self.shared
            .player
            .lock()
            .set_sample_rate(cfg.sample_rate as f64, max_block);
        self.shared.input.lock().sample_rate = cfg.sample_rate;
        self.scratch = vec![0.0; max_block * 2];
        start_worker(&self.shared);
        true
    }

    fn process(
        &mut self,
        buffer: &mut Buffer,
        _aux: &mut AuxiliaryBuffers,
        ctx: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        let n = buffer.samples();
        if self.scratch.len() < 2 * n {
            return ProcessStatus::Normal; // can't happen after initialize
        }
        let chans = buffer.as_slice();
        // keep the input (mono mix) for the tuner and scoring, and for monitoring
        let (inl, inr) = self.scratch.split_at_mut(n);
        let inr = &mut inr[..n];
        match chans.len() {
            0 => return ProcessStatus::Normal,
            1 => {
                inl.copy_from_slice(&chans[0][..n]);
                inr.copy_from_slice(&chans[0][..n]);
            }
            _ => {
                inl.copy_from_slice(&chans[0][..n]);
                inr.copy_from_slice(&chans[1][..n]);
            }
        }
        // In a DAW, follow its transport: play when it plays (if a song is open)
        let host_playing = ctx.transport().playing;
        let mut p = self.shared.player.lock();
        if !STANDALONE.load(Ordering::Relaxed) && host_playing != self.host_was_playing {
            if host_playing {
                p.play();
            } else {
                p.stop();
            }
        }
        self.host_was_playing = host_playing;

        if let Some(mut ring) = self.shared.input.try_lock() {
            for i in 0..n {
                let v = 0.5 * (inl[i] + inr[i]);
                let w = ring.write;
                let len = ring.buf.len();
                ring.buf[w] = v;
                ring.write = (w + 1) % len;
            }
            ring.count += n as u64;
            ring.song_time = p.time();
            ring.playing = p.playing && !p.counting_in();
            ring.speed = p.s.speed;
        }
        let (l, r) = if chans.len() >= 2 {
            let (a, b) = chans.split_at_mut(1);
            (&mut a[0][..], &mut b[0][..])
        } else {
            return ProcessStatus::Normal;
        };
        p.process(l, r, Some((inl, inr)));
        ProcessStatus::KeepAlive
    }
}

impl ClapPlugin for Orpheus {
    const CLAP_ID: &'static str = "net.williammaitland.orpheus";
    const CLAP_DESCRIPTION: Option<&'static str> =
        Some("Learn songs by ear: stems, slow-down, tab and sheet music, jam-along and tuner");
    const CLAP_MANUAL_URL: Option<&'static str> = Some(Self::URL);
    const CLAP_SUPPORT_URL: Option<&'static str> = Some(Self::URL);
    const CLAP_FEATURES: &'static [ClapFeature] = &[
        ClapFeature::AudioEffect,
        ClapFeature::Stereo,
        ClapFeature::Utility,
        ClapFeature::Analyzer,
    ];
}

impl Vst3Plugin for Orpheus {
    const VST3_CLASS_ID: [u8; 16] = *b"OrpheusLearnSong";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[
        Vst3SubCategory::Fx,
        Vst3SubCategory::Tools,
        Vst3SubCategory::Analyzer,
    ];
}

nih_export_clap!(Orpheus);
nih_export_vst3!(Orpheus);
