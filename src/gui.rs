//! The window: Library (import and open songs), Practice (mixer, transport,
//! loop and speed trainer, the scrolling tab/notation for your part, jam
//! scoring, exports), Metronome, Tuner, and Settings (stem separation setup).

use crate::analysis::stems::{Accel, Model};
use crate::instruments::{note_name, DrumPiece, Instrument, Note};
use crate::jam::{Mark, OnsetFollower, Scorer, STYLES};
use crate::metronome::{TapTempo, MAX_BPM, MIN_BPM, SIGNATURES};
use crate::project::Song;
use crate::tab::{self, TabEvent, TabSettings};
use crate::tuner::{self, Yin};
use crate::{ExportKind, Request, Shared};
use nih_plug::prelude::*;
use nih_plug_egui::egui::{
    self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, Vec2,
};
use nih_plug_egui::{create_egui_editor, EguiState};
use std::sync::atomic::Ordering;
use std::sync::Arc;

pub const WIDTH: u32 = 1280;
pub const HEIGHT: u32 = 820;

const BG: Color32 = Color32::from_rgb(0x14, 0x15, 0x1b);
const PANEL: Color32 = Color32::from_rgb(0x1e, 0x20, 0x28);
const CARD: Color32 = Color32::from_rgb(0x27, 0x2a, 0x34);
const CELL: Color32 = Color32::from_rgb(0x36, 0x3a, 0x46);
const GOLD: Color32 = Color32::from_rgb(0xe0, 0xa8, 0x48);
const LYRE: Color32 = Color32::from_rgb(0x6f, 0xb8, 0xe8);
const GOOD: Color32 = Color32::from_rgb(0x3c, 0xc8, 0x78);
const BAD: Color32 = Color32::from_rgb(0xe0, 0x4a, 0x40);
const DIM: Color32 = Color32::from_rgb(0x8a, 0x8f, 0x9c);
const INK: Color32 = Color32::from_rgb(0xe8, 0xe6, 0xe0);

#[derive(PartialEq, Clone, Copy, Default)]
enum Tab {
    #[default]
    Library,
    Practice,
    Metronome,
    Tuner,
    Settings,
    Help,
}

/// The part being practiced, ready to draw.
struct PartView {
    key: (u64, usize, Instrument, Vec<u8>, u8),
    notes: Vec<Note>,
    tab: Vec<TabEvent>,
    drums: Vec<crate::instruments::DrumHit>,
}

struct Ui {
    tab: Tab,
    view: Option<PartView>,
    scorer: Option<Scorer>,
    scoring: bool,
    yin: Yin,
    input: Vec<f32>,
    reading: Option<tuner::Display>,
    smooth_cents: f32,
    onsets: OnsetFollower,
    last_count: u64,
    seen_version: u64,
    px_per_beat: f32,
    confirm_delete: Option<String>,
    export_parts: Vec<bool>,
    dragging_loop: Option<f64>,
    /// overview waveform: (song version, width, peak per column)
    wave: Option<(u64, usize, Vec<f32>)>,
    wildo: Option<egui::TextureHandle>,
    tutor: crate::tutor::Tutor,
    taps: TapTempo,
    started: std::time::Instant,
}

impl Default for Ui {
    fn default() -> Self {
        Self {
            tab: Tab::Library,
            view: None,
            scorer: None,
            scoring: false,
            yin: Yin::new(2048),
            input: Vec::new(),
            reading: None,
            smooth_cents: 0.0,
            onsets: OnsetFollower::default(),
            last_count: 0,
            seen_version: u64::MAX,
            px_per_beat: 90.0,
            confirm_delete: None,
            export_parts: Vec::new(),
            dragging_loop: None,
            wave: None,
            wildo: None,
            tutor: Default::default(),
            taps: TapTempo::default(),
            started: std::time::Instant::now(),
        }
    }
}

/// For Help › Ask the Tutor (standalone only): the manual and a map of the window.
const TUTOR_MANUAL: &str = include_str!("../README.md");
const TUTOR_MAP: &str = "- Top bar: the ORPHEUS tabs Library, Practice, Metronome, Tuner, Settings and Help, and the open song\n- Library: your songs and importing new ones\n- Practice: stems, slow-down, loops, tab and sheet music, jam-along\n- Metronome: a click without a song, with tempo, tap tempo, time signature, accent and volume\n- Tuner\n- Settings";

pub fn create(sh: Arc<Shared>, state: Arc<EguiState>) -> Option<Box<dyn Editor>> {
    create_egui_editor(
        state,
        Ui::default(),
        |ctx, _| style(ctx),
        move |ctx, _setter, st| {
            crate::tutor::window(ctx, &mut st.tutor, "Orpheus", TUTOR_MAP, TUTOR_MANUAL, GOLD);
            ctx.request_repaint();
            apply_zoom(ctx, &sh);
            let v = sh.song_version.load(Ordering::Relaxed);
            if v != st.seen_version {
                st.seen_version = v;
                st.view = None;
                st.scorer = None;
                if sh.song.lock().is_some() && st.tab == Tab::Library {
                    st.tab = Tab::Practice;
                }
            }
            listen(&sh, st);
            egui::TopBottomPanel::top("top")
                .frame(frame(PANEL))
                .show(ctx, |ui| top_bar(ui, &sh, st));
            egui::TopBottomPanel::bottom("status")
                .frame(frame(PANEL))
                .show(ctx, |ui| status_bar(ui, &sh, st.tab));
            egui::CentralPanel::default()
                .frame(frame(BG))
                .show(ctx, |ui| match st.tab {
                    Tab::Library => library(ui, &sh, st),
                    Tab::Practice => practice(ui, &sh, st),
                    Tab::Metronome => {
                        egui::ScrollArea::vertical()
                            .id_salt("metronome")
                            .auto_shrink([false, true])
                            .show(ui, |ui| metronome_tab(ui, &sh, st));
                    }
                    Tab::Tuner => tuner_tab(ui, &sh, st),
                    Tab::Settings => {
                        egui::ScrollArea::vertical()
                            .id_salt("settings")
                            .show(ui, |ui| settings(ui, &sh));
                    }
                    Tab::Help => {
                        egui::ScrollArea::vertical()
                            .id_salt("help")
                            .show(ui, |ui| help_tab(ui, st));
                    }
                });
        },
    )
}

fn help_tab(ui: &mut egui::Ui, st: &mut Ui) {
    ui.add_space(6.0);
    let guide = ("User guide on GitHub", "https://github.com/anotherwildo/orpheus#readme");
    crate::tutor::help_button(ui, &mut st.tutor, crate::STANDALONE.load(Ordering::Relaxed), GOLD);
    ui.add_space(4.0);
    crate::support::panel(ui, &mut st.wildo, "Orpheus", GOLD, 160.0, guide);
}

fn style(ctx: &egui::Context) {
    let mut s = (*ctx.style()).clone();
    s.visuals = egui::Visuals::dark();
    s.visuals.panel_fill = PANEL;
    s.visuals.selection.bg_fill = GOLD.gamma_multiply(0.7);
    s.visuals.widgets.inactive.bg_fill = CELL;
    s.visuals.widgets.inactive.weak_bg_fill = CELL;
    s.spacing.item_spacing = Vec2::new(6.0, 5.0);
    s.spacing.slider_width = 120.0;
    // egui's "small" text (9 pt) is hard to read; keep it only a little
    // smaller than body text
    s.text_styles
        .insert(egui::TextStyle::Small, FontId::proportional(11.5));
    ctx.set_style(s);
    // Ctrl +/- are handled by apply_zoom so the size is remembered.
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
}

pub const MIN_SCALE: f32 = 0.75;
pub const MAX_SCALE: f32 = 3.0;

fn set_scale(sh: &Shared, scale: f32) {
    sh.app.lock().ui_scale = ((scale * 20.0).round() / 20.0).clamp(MIN_SCALE, MAX_SCALE);
}

/// Size everything: the chosen interface size times, with "grow with the
/// window" on, how much bigger the window is than the default layout.
fn apply_zoom(ctx: &egui::Context, sh: &Shared) {
    let (bigger, smaller, reset) = ctx.input_mut(|i| {
        use egui::{Key, KeyboardShortcut, Modifiers};
        let sc = |k| KeyboardShortcut::new(Modifiers::COMMAND, k);
        (
            i.consume_shortcut(&sc(Key::Plus)) || i.consume_shortcut(&sc(Key::Equals)),
            i.consume_shortcut(&sc(Key::Minus)),
            i.consume_shortcut(&sc(Key::Num0)),
        )
    });
    let scale = sh.app.lock().ui_scale;
    if bigger {
        set_scale(sh, scale + 0.1);
    } else if smaller {
        set_scale(sh, scale - 0.1);
    } else if reset {
        set_scale(sh, 1.0);
    }
    let (scale, fit) = {
        let a = sh.app.lock();
        (a.ui_scale.clamp(MIN_SCALE, MAX_SCALE), a.ui_fit)
    };
    let zoom = ctx.zoom_factor();
    // the window's size before zooming
    let window = ctx.screen_rect().size() * zoom;
    let grow = if fit {
        (window.x / WIDTH as f32)
            .min(window.y / HEIGHT as f32)
            .clamp(1.0, 4.0)
    } else {
        1.0
    };
    let target = scale * grow;
    if (target - zoom).abs() > 0.005 {
        ctx.set_zoom_factor(target);
    }
}

/// The interface-size controls (top bar and Settings).
/// `rtl`: the layout runs right to left, so add them in reverse.
fn size_buttons(ui: &mut egui::Ui, sh: &Shared, rtl: bool) {
    let scale = sh.app.lock().ui_scale;
    let mut parts: [Box<dyn FnOnce(&mut egui::Ui)>; 3] = [
        Box::new(|ui| {
            if ui
                .add_enabled(scale > MIN_SCALE, egui::Button::new(RichText::new("A−").size(13.0)))
                .on_hover_text("Smaller text and controls (Ctrl −)")
                .clicked()
            {
                set_scale(sh, scale - 0.1);
            }
        }),
        Box::new(|ui| {
            ui.label(RichText::new(format!("{:.0}%", scale * 100.0)).color(DIM))
                .on_hover_text("Interface size. Ctrl 0 puts it back to 100%.");
        }),
        Box::new(|ui| {
            if ui
                .add_enabled(scale < MAX_SCALE, egui::Button::new(RichText::new("A+").size(17.0)))
                .on_hover_text("Bigger text and controls (Ctrl +)")
                .clicked()
            {
                set_scale(sh, scale + 0.1);
            }
        }),
    ];
    if rtl {
        parts.reverse();
    }
    for p in parts {
        p(ui);
    }
}

fn frame(fill: Color32) -> egui::Frame {
    egui::Frame::new()
        .fill(fill)
        .inner_margin(egui::Margin::same(8))
}

fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(CARD)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(egui::Margin::same(8))
        .show(ui, add);
}

fn toggle(ui: &mut egui::Ui, on: bool, text: &str, color: Color32) -> egui::Response {
    let b = egui::Button::new(RichText::new(text).color(if on {
        Color32::BLACK
    } else {
        Color32::LIGHT_GRAY
    }))
    .fill(if on { color } else { CELL });
    ui.add(b)
}

fn clock(t: f64) -> String {
    let t = t.max(0.0);
    format!("{}:{:04.1}", (t / 60.0) as u32, t % 60.0)
}

/// Pitch detection for the tuner and scoring, from the live input.
fn listen(sh: &Shared, st: &mut Ui) {
    let (sr, count, song_time, playing, speed) = {
        let r = sh.input.lock();
        if r.count == st.last_count {
            return;
        }
        r.latest(st.yin.needed(), &mut st.input);
        (r.sample_rate, r.count, r.song_time, r.playing, r.speed)
    };
    let fresh = (count - st.last_count).min(4096) as usize;
    st.last_count = count;
    let reading = st.yin.detect(&st.input, sr);
    let (inst, tuning, a4) = {
        let a = sh.app.lock();
        (a.tuner_instrument, a.tuner_tuning.clone(), a.a4)
    };
    let d = tuner::display(reading, a4, inst.map(|i| (i, &tuning[..])));
    if let Some(d) = &d {
        st.smooth_cents = if st
            .reading
            .as_ref()
            .map(|r| r.note == d.note)
            .unwrap_or(false)
        {
            0.7 * st.smooth_cents + 0.3 * d.cents
        } else {
            d.cents
        };
    }
    st.reading = d;
    let onset = st
        .onsets
        .feed(&st.input[st.input.len() - fresh.max(1).min(st.input.len())..]);
    if st.scoring && playing {
        if let Some(sc) = st.scorer.as_mut() {
            // the reading describes the middle of the window, in song time
            let t = song_time - (st.yin.needed() as f64 / 2.0 / sr as f64) * speed as f64;
            let pitch = if reading.clarity > 0.6 && reading.hz > 0.0 {
                Some(crate::instruments::hz_to_midi(reading.hz, a4))
            } else {
                None
            };
            sc.feed(t, pitch, onset);
        }
    }
}

// ---------------------------------------------------------------- top bar

fn top_bar(ui: &mut egui::Ui, sh: &Arc<Shared>, st: &mut Ui) {
    // at big interface sizes the tabs get a row of their own, so they don't
    // run into the size buttons
    let two_rows = ui.available_width() < 620.0;
    ui.horizontal(|ui| {
        ui.label(RichText::new("ORPHEUS").size(20.0).strong().color(GOLD));
        ui.separator();
        if !two_rows {
            tabs(ui, st);
            ui.separator();
        }
        let job = sh.job.lock().clone();
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // right to left, so the buttons go in reverse
            size_buttons(ui, sh, true);
            if job.running {
                ui.separator();
                ui.add(
                    egui::ProgressBar::new(job.progress)
                        .desired_width(220.0)
                        .text(format!("{} {:.0}%", job.detail, 100.0 * job.progress)),
                );
                ui.label(RichText::new(&job.title).color(GOLD));
            }
            // the song gets what's left
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                if let Some(s) = sh.song.lock().as_ref() {
                    let name = RichText::new(s.display_name()).strong().color(INK);
                    ui.add(egui::Label::new(name).truncate());
                    if let Some(k) = s.key.filter(|_| ui.available_width() > 60.0) {
                        let info = format!("{} · {:.0} BPM", k.name(), s.grid.bpm);
                        ui.add(egui::Label::new(RichText::new(info).color(DIM)).truncate());
                    }
                }
            });
        });
    });
    if two_rows {
        ui.horizontal_wrapped(|ui| tabs(ui, st));
    }
}

fn tabs(ui: &mut egui::Ui, st: &mut Ui) {
    for (t, name) in [
        (Tab::Library, "Library"),
        (Tab::Practice, "Practice"),
        (Tab::Metronome, "Metronome"),
        (Tab::Tuner, "Tuner"),
        (Tab::Settings, "Settings"),
        (Tab::Help, "Help"),
    ] {
        if toggle(ui, st.tab == t, name, GOLD).clicked() {
            st.tab = t;
        }
    }
}

fn status_bar(ui: &mut egui::Ui, sh: &Arc<Shared>, tab: Tab) {
    ui.horizontal(|ui| {
        let msg = sh.status.lock().clone();
        if let Some((m, t)) = msg {
            if t.elapsed().as_secs() < 12 {
                ui.label(RichText::new(m).color(INK));
                return;
            }
        }
        if tab == Tab::Metronome {
            ui.label(RichText::new("Space: start/stop · T: tap the tempo · Up/Down arrows: faster/slower · Ctrl + and Ctrl −: bigger/smaller").color(DIM));
            return;
        }
        ui.label(RichText::new("Space: play/stop · L: loop on/off · [ and ]: loop start/end at the playhead · Left/Right arrows: back/forward 5 s · Ctrl + and Ctrl −: bigger/smaller").color(DIM));
    });
}

// ---------------------------------------------------------------- library

fn pick_and_import(sh: &Arc<Shared>) {
    let sh = sh.clone();
    std::thread::spawn(move || {
        if let Some(files) = rfd::FileDialog::new()
            .add_filter(
                "Audio",
                &[
                    "mp3", "flac", "wav", "aiff", "aif", "ogg", "m4a", "mp4", "aac", "alac", "caf",
                    "mkv", "webm",
                ],
            )
            .set_title("Import songs")
            .pick_files()
        {
            for f in files {
                sh.request(Request::Import(f));
            }
        }
    });
}

fn library(ui: &mut egui::Ui, sh: &Arc<Shared>, st: &mut Ui) {
    ui.horizontal(|ui| {
        if ui
            .add(
                egui::Button::new(
                    RichText::new("+  Import songs…")
                        .size(16.0)
                        .color(Color32::BLACK),
                )
                .fill(GOLD),
            )
            .clicked()
        {
            pick_and_import(sh);
        }
        let mut a = sh.app.lock();
        ui.checkbox(&mut a.separate, "Separate stems");
        if a.separate {
            egui::ComboBox::from_id_salt("model")
                .selected_text(a.model.label())
                .show_ui(ui, |ui| {
                    for m in [Model::SixStem, Model::FourStemFine] {
                        ui.selectable_value(&mut a.model, m, m.label());
                    }
                });
        }
    });
    let engine = sh.engine.lock().clone();
    if sh.app.lock().separate && !engine.ok {
        card(ui, |ui| {
            ui.label(RichText::new("Stem separation isn't set up yet, so songs will import as a single track (you still get tab, chords, slow-down and the tuner). Set it up once in Settings.").color(GOLD));
        });
    }
    ui.add_space(6.0);
    let songs = sh.library.lock().clone();
    if songs.is_empty() {
        ui.add_space(40.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("Your library is empty").size(22.0).color(INK));
            ui.label(RichText::new("Import an MP3, FLAC, WAV, M4A or Ogg file to split it into stems and transcribe it.").color(DIM));
        });
        return;
    }
    let open_id = sh.song.lock().as_ref().map(|s| s.id.clone());
    egui::ScrollArea::vertical().show(ui, |ui| {
        for s in &songs {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    let is_open = open_id.as_deref() == Some(&s.id);
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(&s.title)
                                .size(16.0)
                                .strong()
                                .color(if is_open { GOLD } else { INK }),
                        );
                        let mut info = vec![];
                        if !s.artist.is_empty() {
                            info.push(s.artist.clone());
                        }
                        info.push(clock(s.duration));
                        if let Some(k) = s.key {
                            info.push(k.name());
                        }
                        info.push(format!("{:.0} BPM", s.grid.bpm));
                        info.push(if s.stems.len() > 1 {
                            format!("{} stems", s.stems.len())
                        } else {
                            "no stems".into()
                        });
                        ui.label(RichText::new(info.join(" · ")).color(DIM));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if st.confirm_delete.as_deref() == Some(&s.id) {
                            if ui
                                .add(egui::Button::new("Delete for good").fill(BAD))
                                .clicked()
                            {
                                sh.request(Request::Delete(s.id.clone()));
                                st.confirm_delete = None;
                            }
                            if ui.button("Keep").clicked() {
                                st.confirm_delete = None;
                            }
                        } else if ui
                            .button("🗑")
                            .on_hover_text("Delete this song and its stems")
                            .clicked()
                        {
                            st.confirm_delete = Some(s.id.clone());
                        }
                        if ui
                            .button(if is_open { "Practice" } else { "Open" })
                            .clicked()
                        {
                            if is_open {
                                st.tab = Tab::Practice;
                            } else {
                                sh.request(Request::Open(s.id.clone()));
                            }
                        }
                    });
                });
            });
            ui.add_space(4.0);
        }
    });
}

// ---------------------------------------------------------------- practice

fn rebuild_view(sh: &Shared, st: &mut Ui, song: &Song, idx: usize) {
    let Some(part) = song.parts.get(idx) else {
        st.view = None;
        return;
    };
    let key = (
        sh.song_version.load(Ordering::Relaxed),
        idx,
        part.instrument,
        part.tuning.clone(),
        part.capo,
    );
    if st.view.as_ref().map(|v| v.key == key).unwrap_or(false) {
        return;
    }
    let notes = part.notes();
    let tab = if part.instrument.is_fretted() {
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
        vec![]
    };
    let octave_free = sh.app.lock().octave_free;
    let mut scorer = if part.instrument == Instrument::Drums {
        Scorer::for_drums(part.drums.clone())
    } else {
        Scorer::for_notes(notes.clone())
    };
    scorer.octave_free = octave_free;
    st.scorer = Some(scorer);
    st.view = Some(PartView {
        key,
        notes,
        tab,
        drums: part.drums.clone(),
    });
}

fn practice(ui: &mut egui::Ui, sh: &Arc<Shared>, st: &mut Ui) {
    let Some(song) = sh.song.lock().clone() else {
        ui.add_space(40.0);
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new("Open a song from the Library to practice it")
                    .size(18.0)
                    .color(DIM),
            );
        });
        return;
    };
    keys(ui, sh);
    let mut part_idx = sh
        .app
        .lock()
        .practice_part
        .min(song.parts.len().saturating_sub(1));
    rebuild_view(sh, st, &song, part_idx);

    transport(ui, sh, st, &song);
    ui.add_space(4.0);
    overview(ui, sh, st, &song);
    ui.add_space(6.0);

    ui.horizontal_top(|ui| {
        // left column: mixer, part, jam
        // (scrolls when the interface size makes it taller than the window)
        ui.vertical(|ui| {
            ui.set_width(342.0);
            egui::ScrollArea::vertical()
                .id_salt("practice-left")
                .auto_shrink([true, false])
                .show(ui, |ui| {
                    ui.set_width(330.0);
                    mixer(ui, sh, &song, part_idx);
                    ui.add_space(6.0);
                    part_card(ui, sh, st, &song, &mut part_idx);
                    ui.add_space(6.0);
                    jam_card(ui, sh, st);
                    ui.add_space(6.0);
                    export_card(ui, sh, st, &song);
                });
        });
        // notation
        ui.vertical(|ui| {
            notation(ui, sh, st, &song, part_idx);
        });
    });
}

fn keys(ui: &mut egui::Ui, sh: &Arc<Shared>) {
    if ui.ctx().wants_keyboard_input() {
        return;
    }
    let (space, l, open_b, close_b, left, right) = ui.input(|i| {
        (
            i.key_pressed(egui::Key::Space),
            i.key_pressed(egui::Key::L),
            i.key_pressed(egui::Key::OpenBracket),
            i.key_pressed(egui::Key::CloseBracket),
            i.key_pressed(egui::Key::ArrowLeft),
            i.key_pressed(egui::Key::ArrowRight),
        )
    });
    let mut p = sh.player.lock();
    if space {
        if p.playing {
            p.stop();
        } else {
            p.play();
        }
    }
    if l {
        p.s.loop_on = !p.s.loop_on;
    }
    let now = p.time();
    if open_b {
        p.s.loop_a = now;
        if p.s.loop_b <= now {
            p.s.loop_b = (now + 4.0).min(p.duration());
        }
    }
    if close_b && now > p.s.loop_a {
        p.s.loop_b = now;
        p.s.loop_on = true;
    }
    if left {
        p.seek(now - 5.0);
    }
    if right {
        p.seek(now + 5.0);
    }
}

fn transport(ui: &mut egui::Ui, sh: &Arc<Shared>, st: &mut Ui, song: &Song) {
    card(ui, |ui| {
        ui.horizontal(|ui| {
            let mut p = sh.player.lock();
            let playing = p.playing;
            let label = if playing { "⏹ Stop" } else { "▶ Play" };
            if ui
                .add(
                    egui::Button::new(RichText::new(label).size(16.0).color(Color32::BLACK))
                        .fill(if playing { LYRE } else { GOLD })
                        .min_size(Vec2::new(86.0, 30.0)),
                )
                .clicked()
            {
                if playing {
                    p.stop();
                } else {
                    if let Some(sc) = st.scorer.as_mut() {
                        sc.rewind(p.time());
                    }
                    p.play();
                }
            }
            if ui
                .button("⏮")
                .on_hover_text("Back to the start (of the loop, if it's on)")
                .clicked()
            {
                let t = if p.s.loop_on { p.s.loop_a } else { 0.0 };
                p.seek(t);
            }
            let t = p.time();
            let (bar, beat) = song.grid.bar_of(t);
            let where_ = if bar < 0 {
                "pickup".to_string()
            } else {
                format!("bar {} beat {}", bar + 1, beat.floor() as i64 + 1)
            };
            ui.label(
                RichText::new(format!("{}  ·  {where_}", clock(t)))
                    .monospace()
                    .size(15.0)
                    .color(INK),
            );
            if p.counting_in() {
                ui.label(RichText::new("count-in").color(GOLD));
            }
            ui.separator();

            ui.label("Speed");
            let mut speed = p.s.speed * 100.0;
            if ui
                .add(
                    egui::Slider::new(&mut speed, 25.0..=150.0)
                        .suffix("%")
                        .step_by(1.0),
                )
                .changed()
            {
                p.s.speed = speed / 100.0;
            }
            for v in [50.0, 75.0, 100.0] {
                if ui.small_button(format!("{v:.0}")).clicked() {
                    p.s.speed = v / 100.0;
                }
            }
            ui.separator();
            ui.label("Pitch");
            ui.add(
                egui::DragValue::new(&mut p.s.transpose)
                    .range(-12.0..=12.0)
                    .speed(0.05)
                    .fixed_decimals(0)
                    .suffix(" st"),
            )
            .on_hover_text("Transpose in semitones (e.g. −1 to play an Eb-tuned song in standard)");
            ui.add(
                egui::DragValue::new(&mut p.s.cents)
                    .range(-50.0..=50.0)
                    .speed(0.2)
                    .fixed_decimals(0)
                    .suffix(" ¢"),
            )
            .on_hover_text("Fine tune, for recordings that aren't at A = 440");
            if p.speed_changed {
                p.speed_changed = false;
            }
        });
        ui.horizontal(|ui| {
            let mut p = sh.player.lock();
            let lo = p.s.loop_on;
            if toggle(ui, lo, "⟲ Loop", GOLD).clicked() {
                p.s.loop_on = !lo;
            }
            let dur = p.duration();
            ui.label("A");
            ui.add(
                egui::DragValue::new(&mut p.s.loop_a)
                    .range(0.0..=dur)
                    .speed(0.02)
                    .custom_formatter(|v, _| clock(v)),
            );
            if ui
                .small_button("set")
                .on_hover_text("Loop start = now  ( [ )")
                .clicked()
            {
                p.s.loop_a = p.time();
            }
            ui.label("B");
            ui.add(
                egui::DragValue::new(&mut p.s.loop_b)
                    .range(0.0..=dur)
                    .speed(0.02)
                    .custom_formatter(|v, _| clock(v)),
            );
            if ui
                .small_button("set")
                .on_hover_text("Loop end = now  ( ] )")
                .clicked()
            {
                p.s.loop_b = p.time();
                p.s.loop_on = true;
            }
            if ui
                .small_button("bar")
                .on_hover_text("Loop the bar you're in")
                .clicked()
            {
                let (bar, _) = song.grid.bar_of(p.time());
                p.s.loop_a = song.grid.bar_time(bar);
                p.s.loop_b = song.grid.bar_time(bar + 1);
                p.s.loop_on = true;
            }
            if ui
                .small_button("snap")
                .on_hover_text("Move A and B to the nearest beats")
                .clicked()
            {
                let snap = |t: f64| song.grid.time_at(song.grid.beat_at(t).round());
                p.s.loop_a = snap(p.s.loop_a);
                p.s.loop_b = snap(p.s.loop_b);
            }
            ui.separator();
            let ci = p.s.count_in;
            if toggle(ui, ci, "Count-in", LYRE).clicked() {
                p.s.count_in = !ci;
            }
            let cl = p.s.click;
            if toggle(ui, cl, "Click", LYRE).clicked() {
                p.s.click = !cl;
            }
            ui.separator();
            let tr = p.s.trainer.on;
            if toggle(ui, tr, "Speed trainer", GOOD)
                .on_hover_text("With the loop on: start slow and speed up every few passes")
                .clicked()
            {
                p.s.trainer.on = !tr;
            }
            if p.s.trainer.on {
                let mut start = p.s.trainer.start * 100.0;
                let mut target = p.s.trainer.target * 100.0;
                let mut step = p.s.trainer.step * 100.0;
                ui.add(
                    egui::DragValue::new(&mut start)
                        .range(25.0..=150.0)
                        .suffix("%")
                        .prefix("from "),
                );
                ui.add(
                    egui::DragValue::new(&mut target)
                        .range(25.0..=150.0)
                        .suffix("%")
                        .prefix("to "),
                );
                ui.add(
                    egui::DragValue::new(&mut step)
                        .range(1.0..=25.0)
                        .suffix("%")
                        .prefix("+"),
                );
                ui.add(
                    egui::DragValue::new(&mut p.s.trainer.every)
                        .range(1..=16)
                        .prefix("every ")
                        .suffix(" loops"),
                );
                p.s.trainer.start = start / 100.0;
                p.s.trainer.target = target / 100.0;
                p.s.trainer.step = step / 100.0;
                ui.label(RichText::new(format!("pass {}", p.loops_done + 1)).color(DIM));
            }
        });
    });
}

/// Waveform overview with chords and the loop; click to seek, drag to set a loop.
fn overview(ui: &mut egui::Ui, sh: &Arc<Shared>, st: &mut Ui, song: &Song) {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 64.0), Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::same(4), CARD);
    let dur = song.duration.max(0.1);
    let x_of = |t: f64| rect.left() + (t / dur) as f32 * rect.width();
    let t_of = |x: f32| ((x - rect.left()) / rect.width()).clamp(0.0, 1.0) as f64 * dur;
    // waveform of all the stems, a peak per pixel column, worked out once per song
    let cols = rect.width().max(1.0) as usize;
    let version = sh.song_version.load(Ordering::Relaxed);
    if st
        .wave
        .as_ref()
        .map(|w| w.0 != version || w.1 != cols)
        .unwrap_or(true)
    {
        let stems: Vec<Arc<crate::audio::Stereo>> = sh
            .player
            .lock()
            .stems
            .iter()
            .map(|(a, _)| a.clone())
            .collect();
        let len = stems.iter().map(|a| a.len()).max().unwrap_or(0);
        let per = (len / cols).max(1);
        let peaks: Vec<f32> = (0..cols)
            .map(|c| {
                let mut peak = 0.0f32;
                let mut k = c * per;
                while k < ((c + 1) * per).min(len) {
                    let v: f32 = stems
                        .iter()
                        .map(|a| a.l.get(k).map_or(0.0, |x| x.abs()))
                        .sum();
                    peak = peak.max(v);
                    k += 31;
                }
                peak
            })
            .collect();
        let max = peaks.iter().copied().fold(1e-6f32, f32::max);
        st.wave = Some((version, cols, peaks.into_iter().map(|p| p / max).collect()));
    }
    if let Some((_, _, peaks)) = &st.wave {
        for (c, &pk) in peaks.iter().enumerate() {
            let h = pk * 22.0;
            let x = rect.left() + c as f32;
            painter.line_segment(
                [
                    Pos2::new(x, rect.top() + 36.0 - h),
                    Pos2::new(x, rect.top() + 36.0 + h),
                ],
                Stroke::new(1.0_f32, CELL.gamma_multiply(1.6)),
            );
        }
    }
    {
        let p = sh.player.lock();
        // loop
        if p.s.loop_b > p.s.loop_a {
            let r = Rect::from_x_y_ranges(x_of(p.s.loop_a)..=x_of(p.s.loop_b), rect.y_range());
            painter.rect_filled(
                r,
                CornerRadius::ZERO,
                GOLD.gamma_multiply(if p.s.loop_on { 0.22 } else { 0.08 }),
            );
        }
        // playhead
        let x = x_of(p.time());
        painter.line_segment(
            [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
            Stroke::new(2.0_f32, GOLD),
        );
    }
    // chords along the bottom
    let mut last_x = f32::MIN;
    for c in &song.chords {
        if let Some(ch) = c.chord {
            let x = x_of(c.start);
            if x - last_x > 28.0 {
                painter.text(
                    Pos2::new(x + 2.0, rect.bottom() - 2.0),
                    Align2::LEFT_BOTTOM,
                    ch.name(),
                    FontId::proportional(11.0),
                    DIM,
                );
                last_x = x;
            }
        }
    }
    if let Some(pos) = resp.interact_pointer_pos() {
        let t = t_of(pos.x);
        let mut p = sh.player.lock();
        if resp.drag_started() {
            st.dragging_loop = Some(t);
        }
        if let Some(a) = st.dragging_loop {
            if (t - a).abs() > 0.3 {
                p.s.loop_a = a.min(t);
                p.s.loop_b = a.max(t);
                p.s.loop_on = true;
            }
        }
        if resp.clicked() {
            p.seek(t);
            if let Some(sc) = st.scorer.as_mut() {
                sc.rewind(t);
            }
        }
    }
    if resp.drag_stopped() {
        if let Some(a) = st.dragging_loop.take() {
            let mut p = sh.player.lock();
            if p.s.loop_on && (p.s.loop_b - p.s.loop_a) > 0.3 {
                let a = p.s.loop_a;
                p.seek(a);
            }
            let _ = a;
        }
    }
}

fn mixer(ui: &mut egui::Ui, sh: &Arc<Shared>, song: &Song, part_idx: usize) {
    card(ui, |ui| {
        ui.label(RichText::new("MIXER").strong().color(GOLD));
        let my_stem = song.parts.get(part_idx).map(|p| p.stem.clone());
        let mut p = sh.player.lock();
        for (_, m) in p.stems.iter_mut() {
            ui.horizontal(|ui| {
                let mine = my_stem.as_deref() == Some(&m.name);
                ui.label(
                    RichText::new(format!("{:<7}", m.name))
                        .monospace()
                        .color(if mine { GOLD } else { INK }),
                );
                if toggle(ui, m.mute, "M", BAD).on_hover_text("Mute").clicked() {
                    m.mute = !m.mute;
                }
                if toggle(ui, m.solo, "S", GOOD)
                    .on_hover_text("Solo (isolate)")
                    .clicked()
                {
                    m.solo = !m.solo;
                }
                ui.add(egui::Slider::new(&mut m.gain, 0.0..=1.5).show_value(false));
            });
        }
        ui.horizontal(|ui| {
            let on = p.s.backing_on;
            if toggle(ui, on, "Backing band", LYRE)
                .on_hover_text("Drums, bass and pads generated from the chords")
                .clicked()
            {
                p.s.backing_on = !on;
            }
            ui.add(egui::Slider::new(&mut p.s.backing_gain, 0.0..=1.5).show_value(false));
        });
        drop(p);
        ui.horizontal(|ui| {
            let mut a = sh.app.lock();
            let before = a.backing.clone();
            egui::ComboBox::from_id_salt("bstyle")
                .width(90.0)
                .selected_text(STYLES[a.backing.style as usize % STYLES.len()])
                .show_ui(ui, |ui| {
                    for (i, s) in STYLES.iter().enumerate() {
                        ui.selectable_value(&mut a.backing.style, i as u8, *s);
                    }
                });
            ui.checkbox(&mut a.backing.drums, "drums");
            ui.checkbox(&mut a.backing.bass, "bass");
            ui.checkbox(&mut a.backing.pads, "pads");
            if a.backing != before {
                drop(a);
                sh.request(Request::Backing);
            }
        });
        let mut p = sh.player.lock();
        ui.horizontal(|ui| {
            let mon = p.s.monitor;
            if toggle(ui, mon, "Hear my input", LYRE).on_hover_text("Play your instrument through Orpheus (off if your interface already monitors it)").clicked() {
                p.s.monitor = !mon;
            }
            ui.add(egui::Slider::new(&mut p.s.monitor_gain, 0.0..=2.0).show_value(false));
        });
        ui.horizontal(|ui| {
            ui.label("Master");
            ui.add(egui::Slider::new(&mut p.s.master, 0.0..=1.5).show_value(false));
        });
    });
}

fn part_card(ui: &mut egui::Ui, sh: &Arc<Shared>, st: &mut Ui, song: &Song, part_idx: &mut usize) {
    card(ui, |ui| {
        ui.label(RichText::new("MY PART").strong().color(GOLD));
        if song.parts.is_empty() {
            ui.label(RichText::new("No parts were transcribed.").color(DIM));
            return;
        }
        let label = |i: usize| {
            format!(
                "{} ({})",
                song.parts[i].instrument.name(),
                song.parts[i].stem
            )
        };
        let mut idx = *part_idx;
        egui::ComboBox::from_id_salt("part")
            .width(300.0)
            .selected_text(label(idx))
            .show_ui(ui, |ui| {
                for i in 0..song.parts.len() {
                    ui.selectable_value(&mut idx, i, label(i));
                }
            });
        if idx != *part_idx {
            *part_idx = idx;
            sh.app.lock().practice_part = idx;
            st.view = None;
        }
        let part = &song.parts[*part_idx];
        if part.instrument != Instrument::Drums {
            let mut inst = part.instrument;
            ui.horizontal(|ui| {
                ui.label("Play it on");
                egui::ComboBox::from_id_salt("inst")
                    .width(200.0)
                    .selected_text(inst.name())
                    .show_ui(ui, |ui| {
                        for i in Instrument::ALL {
                            if i != Instrument::Drums {
                                ui.selectable_value(&mut inst, i, i.name());
                            }
                        }
                    });
            });
            let mut tuning = part.tuning.clone();
            let mut capo = part.capo;
            if inst.is_fretted() {
                ui.horizontal(|ui| {
                    ui.label("Tuning");
                    let current = inst
                        .tunings()
                        .into_iter()
                        .find(|t| t.1 == tuning)
                        .map(|t| t.0)
                        .unwrap_or("Custom");
                    egui::ComboBox::from_id_salt("tuning")
                        .width(170.0)
                        .selected_text(current)
                        .show_ui(ui, |ui| {
                            for (name, t) in inst.tunings() {
                                ui.selectable_value(&mut tuning, t, name);
                            }
                        });
                    ui.add(
                        egui::DragValue::new(&mut capo)
                            .range(0..=12)
                            .prefix("capo "),
                    );
                });
            }
            if inst != part.instrument || tuning != part.tuning || capo != part.capo {
                let mut g = sh.song.lock();
                if let Some(s) = g.as_mut() {
                    let p = &mut s.parts[*part_idx];
                    p.set_instrument(inst);
                    if inst.is_fretted() && inst == part.instrument {
                        p.tuning = tuning;
                        p.capo = capo;
                    }
                }
                drop(g);
                st.view = None;
                sh.song_version.fetch_add(1, Ordering::Relaxed);
                sh.request(Request::SaveSong);
            }
        }
        ui.horizontal(|ui| {
            let mut p = sh.player.lock();
            let stem = part.stem.clone();
            let muted = p.stems.iter().any(|(_, m)| m.name == stem && m.mute);
            if toggle(ui, muted, "Mute my part", BAD)
                .on_hover_text("Take this stem out so you play it")
                .clicked()
            {
                for (_, m) in p.stems.iter_mut() {
                    if m.name == stem {
                        m.mute = !muted;
                    }
                }
            }
            let solo = p.stems.iter().any(|(_, m)| m.name == stem && m.solo);
            if toggle(ui, solo, "Isolate it", GOOD)
                .on_hover_text("Hear only this stem")
                .clicked()
            {
                for (_, m) in p.stems.iter_mut() {
                    m.solo = m.name == stem && !solo;
                }
            }
        });
        if let Some(v) = &st.view {
            let n = if part.instrument == Instrument::Drums {
                v.drums.len()
            } else {
                v.notes.len()
            };
            ui.label(
                RichText::new(format!(
                    "{n} {}",
                    if part.instrument == Instrument::Drums {
                        "hits"
                    } else {
                        "notes"
                    }
                ))
                .color(DIM),
            );
        }
        ui.horizontal(|ui| {
            ui.label("Zoom");
            ui.add(egui::Slider::new(&mut st.px_per_beat, 30.0..=240.0).show_value(false));
        });
    });
}

fn jam_card(ui: &mut egui::Ui, sh: &Arc<Shared>, st: &mut Ui) {
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("JAM SCORE").strong().color(GOLD));
            if toggle(ui, st.scoring, if st.scoring { "On" } else { "Off" }, GOOD)
                .on_hover_text("Score what you play on your input against the part")
                .clicked()
            {
                st.scoring = !st.scoring;
            }
            if ui.small_button("Reset").clicked() {
                if let Some(s) = st.scorer.as_mut() {
                    s.reset();
                }
            }
            let mut of = sh.app.lock().octave_free;
            if ui.checkbox(&mut of, "any octave").changed() {
                sh.app.lock().octave_free = of;
                if let Some(s) = st.scorer.as_mut() {
                    s.octave_free = of;
                }
            }
        });
        if let Some(s) = &st.scorer {
            let sc = &s.score;
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("{:.0}%", sc.percent()))
                        .size(26.0)
                        .strong()
                        .color(if sc.percent() >= 80.0 {
                            GOOD
                        } else if sc.percent() >= 50.0 {
                            GOLD
                        } else {
                            INK
                        }),
                );
                ui.vertical(|ui| {
                    ui.label(format!("{} hit · {} missed", sc.hits, sc.misses));
                    ui.label(
                        RichText::new(format!("streak {} · best {}", sc.streak, sc.best_streak))
                            .color(DIM),
                    );
                });
            });
        }
        if st.scoring && !crate::STANDALONE.load(Ordering::Relaxed) {
            ui.label(
                RichText::new("Route your instrument into this track's input.")
                    .color(DIM)
                    .small(),
            );
        }
    });
}

fn export_card(ui: &mut egui::Ui, sh: &Arc<Shared>, st: &mut Ui, song: &Song) {
    card(ui, |ui| {
        ui.label(RichText::new("EXPORT").strong().color(GOLD));
        st.export_parts.resize(song.parts.len(), true);
        ui.horizontal_wrapped(|ui| {
            for (i, p) in song.parts.iter().enumerate() {
                ui.checkbox(&mut st.export_parts[i], p.stem.as_str());
            }
        });
        let parts: Vec<usize> = st
            .export_parts
            .iter()
            .enumerate()
            .filter(|(_, &on)| on)
            .map(|(i, _)| i)
            .collect();
        ui.horizontal_wrapped(|ui| {
            let base = crate::project::library_dir().join(&song.id);
            let save = |kind: ExportKind, label: &str, ext: &str, filter: &str, hover: &str, ui: &mut egui::Ui| {
                if ui.button(label).on_hover_text(hover).clicked() {
                    let sh = sh.clone();
                    let parts = parts.clone();
                    let name = format!("{}.{ext}", song.title);
                    let dir = base.clone();
                    let filter = filter.to_string();
                    let ext = ext.to_string();
                    std::thread::spawn(move || {
                        if let Some(path) = rfd::FileDialog::new().set_directory(dirs::document_dir().unwrap_or(dir)).set_file_name(&name).add_filter(&filter, &[&ext]).save_file() {
                            sh.request(Request::Export { kind, path, parts });
                        }
                    });
                }
            };
            save(ExportKind::MusicXml, "Sheet music + tab", "musicxml", "MusicXML", "MusicXML: open in MuseScore, Guitar Pro, TuxGuitar or Dorico to print", ui);
            save(ExportKind::Midi, "MIDI", "mid", "MIDI", "One track per part, with the song's real tempo map (lines up with the recording in your DAW)", ui);
            save(ExportKind::ChordChart, "Chord chart", "txt", "Text", "Chords, four bars to a line", ui);
            save(ExportKind::Stem, "Audio (as mixed)", "wav", "WAV", "The stems as you have them mixed now, e.g. a backing track without your part", ui);
        });
    });
}

// ---------------------------------------------------------------- notation

fn notation(ui: &mut egui::Ui, sh: &Arc<Shared>, st: &mut Ui, song: &Song, part_idx: usize) {
    let Some(part) = song.parts.get(part_idx) else {
        return;
    };
    let size = Vec2::new(ui.available_width(), ui.available_height().max(260.0));
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::same(6), CARD);
    let (now, speed) = {
        let p = sh.player.lock();
        (p.time(), p.s.speed)
    };
    let _ = speed;
    let grid = &song.grid;
    let now_beat = grid.beat_at(now);
    let ppb = st.px_per_beat;
    let play_x = rect.left() + rect.width() * 0.22;
    let x_of = |t: f64| play_x + ((grid.beat_at(t) - now_beat) as f32) * ppb;
    let visible = |x: f32| x > rect.left() - 40.0 && x < rect.right() + 40.0;
    let top = rect.top() + 34.0;

    // bars, beats and chords
    let first_beat = (now_beat - (play_x - rect.left()) as f64 / ppb as f64).floor() as i64 - 1;
    let last_beat = (now_beat + (rect.right() - play_x) as f64 / ppb as f64).ceil() as i64 + 1;
    let bpb = grid.beats_per_bar.max(1) as i64;
    for b in first_beat..=last_beat {
        let x = play_x + (b as f64 - now_beat) as f32 * ppb;
        let downbeat = (b - grid.first_downbeat as i64).rem_euclid(bpb) == 0;
        if downbeat {
            painter.line_segment(
                [Pos2::new(x, top - 4.0), Pos2::new(x, rect.bottom() - 8.0)],
                Stroke::new(1.2_f32, CELL.gamma_multiply(1.8)),
            );
            let bar = (b - grid.first_downbeat as i64).div_euclid(bpb) + 1;
            painter.text(
                Pos2::new(x + 3.0, rect.top() + 4.0),
                Align2::LEFT_TOP,
                format!("{bar}"),
                FontId::monospace(10.0),
                DIM,
            );
        } else {
            painter.line_segment(
                [Pos2::new(x, top + 2.0), Pos2::new(x, rect.bottom() - 8.0)],
                Stroke::new(0.5_f32, CELL),
            );
        }
    }
    let tr = part.instrument.transposition() as i32;
    for c in &song.chords {
        if let Some(ch) = c.chord {
            let x = x_of(c.start);
            if visible(x) || (x < play_x && x_of(c.end) > rect.left()) {
                let x = x.max(rect.left() + 4.0);
                // horns read chord names in their key
                let shown = if part.instrument.is_horn() {
                    crate::analysis::chords::Chord {
                        root: ((ch.root as i32 + tr).rem_euclid(12)) as u8,
                        quality: ch.quality,
                    }
                    .name()
                } else {
                    ch.name()
                };
                painter.text(
                    Pos2::new(x, rect.top() + 16.0),
                    Align2::LEFT_TOP,
                    shown,
                    FontId::proportional(14.0),
                    LYRE,
                );
            }
        }
    }
    let marks = st
        .scorer
        .as_ref()
        .map(|s| s.marks.clone())
        .unwrap_or_default();
    let mark_color = |i: usize, default: Color32| match marks.get(i) {
        Some(Mark::Hit) => GOOD,
        Some(Mark::Missed) => BAD,
        _ => default,
    };
    let Some(view) = &st.view else { return };
    let area = Rect::from_min_max(
        Pos2::new(rect.left(), top + 10.0),
        Pos2::new(rect.right(), rect.bottom() - 12.0),
    );

    if part.instrument.is_fretted() {
        // TAB: highest string on top
        let n = part.tuning.len().max(1);
        let gap = (area.height() / (n as f32 + 1.0)).min(26.0);
        let y0 = area.top() + gap;
        let y_of = |string: usize| y0 + (n - 1 - string) as f32 * gap;
        for s in 0..n {
            let y = y_of(s);
            painter.line_segment(
                [
                    Pos2::new(rect.left() + 26.0, y),
                    Pos2::new(rect.right() - 4.0, y),
                ],
                Stroke::new(1.0_f32, CELL.gamma_multiply(1.6)),
            );
            let open = part.tuning[s] + part.capo;
            painter.text(
                Pos2::new(rect.left() + 6.0, y),
                Align2::LEFT_CENTER,
                crate::instruments::NOTE_NAMES[(open % 12) as usize],
                FontId::monospace(11.0),
                DIM,
            );
        }
        // the notes' index in the scorer's list, to color them
        let mut idx_of = std::collections::HashMap::new();
        for (i, n) in view.notes.iter().enumerate() {
            idx_of
                .entry(((n.start * 1000.0) as i64, n.pitch))
                .or_insert(i);
        }
        for ev in &view.tab {
            let x = x_of(ev.start);
            if !visible(x) || x < rect.left() + 34.0 {
                continue;
            }
            let x_end = x_of(ev.end).min(rect.right());
            for (k, f) in ev.notes.iter().enumerate() {
                let y = y_of(f.string);
                let i = idx_of
                    .get(&((ev.start * 1000.0) as i64, ev.pitches[k]))
                    .copied()
                    .unwrap_or(usize::MAX);
                let col = mark_color(i, INK);
                painter.line_segment(
                    [Pos2::new(x, y), Pos2::new(x_end, y)],
                    Stroke::new(3.0_f32, col.gamma_multiply(0.25)),
                );
                let txt = format!("{}", f.fret);
                let w = 8.0 + 6.0 * txt.len() as f32;
                painter.rect_filled(
                    Rect::from_center_size(Pos2::new(x, y), Vec2::new(w, 15.0)),
                    CornerRadius::same(3),
                    CARD,
                );
                painter.text(
                    Pos2::new(x, y),
                    Align2::CENTER_CENTER,
                    txt,
                    FontId::monospace(13.0),
                    col,
                );
            }
        }
        if view.tab.is_empty() {
            painter.text(
                area.center(),
                Align2::CENTER_CENTER,
                "No notes in this part",
                FontId::proportional(14.0),
                DIM,
            );
        }
    } else if part.instrument == Instrument::Drums {
        let rows = [
            DrumPiece::Crash,
            DrumPiece::Ride,
            DrumPiece::HiHatOpen,
            DrumPiece::HiHatClosed,
            DrumPiece::TomHigh,
            DrumPiece::Snare,
            DrumPiece::TomMid,
            DrumPiece::TomFloor,
            DrumPiece::Kick,
        ];
        let gap = (area.height() / (rows.len() as f32 + 0.5)).min(24.0);
        for (r, piece) in rows.iter().enumerate() {
            let y = area.top() + gap * (r as f32 + 0.5);
            painter.line_segment(
                [
                    Pos2::new(rect.left() + 80.0, y),
                    Pos2::new(rect.right() - 4.0, y),
                ],
                Stroke::new(0.6_f32, CELL),
            );
            painter.text(
                Pos2::new(rect.left() + 6.0, y),
                Align2::LEFT_CENTER,
                piece.name(),
                FontId::proportional(11.0),
                DIM,
            );
        }
        for (i, h) in view.drums.iter().enumerate() {
            let x = x_of(h.time);
            if !visible(x) || x < rect.left() + 80.0 {
                continue;
            }
            let r = rows.iter().position(|p| *p == h.piece).unwrap_or(0);
            let y = area.top() + gap * (r as f32 + 0.5);
            let col = mark_color(i, INK);
            let s = 4.0 + 3.0 * (h.velocity as f32 / 127.0);
            if matches!(
                h.piece,
                DrumPiece::Crash | DrumPiece::Ride | DrumPiece::HiHatClosed | DrumPiece::HiHatOpen
            ) {
                painter.line_segment(
                    [Pos2::new(x - s, y - s), Pos2::new(x + s, y + s)],
                    Stroke::new(2.0_f32, col),
                );
                painter.line_segment(
                    [Pos2::new(x - s, y + s), Pos2::new(x + s, y - s)],
                    Stroke::new(2.0_f32, col),
                );
                if h.piece == DrumPiece::HiHatOpen {
                    painter.circle_stroke(Pos2::new(x, y), s + 2.0, Stroke::new(1.0_f32, col));
                }
            } else {
                painter.circle_filled(Pos2::new(x, y), s, col);
            }
        }
    } else {
        staff_view(
            &painter,
            area,
            part.instrument,
            &view.notes,
            &x_of,
            &visible,
            &mark_color,
        );
    }

    // playhead
    painter.line_segment(
        [
            Pos2::new(play_x, rect.top() + 2.0),
            Pos2::new(play_x, rect.bottom() - 2.0),
        ],
        Stroke::new(2.0_f32, GOLD),
    );
    if resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let beat = now_beat + ((pos.x - play_x) / ppb) as f64;
            let t = grid.time_at(beat);
            sh.player.lock().seek(t);
            if let Some(sc) = st.scorer.as_mut() {
                sc.rewind(t);
            }
        }
    }
}

fn treble_clef(c: &str) -> bool {
    c == "𝄞"
}

/// A staff showing written pitches: note heads with ledger lines and
/// accidentals; length drawn as a bar after the head. Keys get two staves.
fn staff_view(
    painter: &egui::Painter,
    area: Rect,
    inst: Instrument,
    notes: &[Note],
    x_of: &dyn Fn(f64) -> f32,
    visible: &dyn Fn(f32) -> bool,
    mark_color: &dyn Fn(usize, Color32) -> Color32,
) {
    let tr = inst.transposition() as i32;
    let grand = inst.clef() == crate::instruments::Clef::Grand;
    let bass_clef = inst.clef() == crate::instruments::Clef::Bass;
    let line_gap = (area.height() / if grand { 22.0 } else { 14.0 }).min(11.0);
    // diatonic step of a MIDI note (C4 = 28 = 4*7), and whether it needs a sharp
    const STEP: [(i32, bool); 12] = [
        (0, false),
        (0, true),
        (1, false),
        (1, true),
        (2, false),
        (3, false),
        (3, true),
        (4, false),
        (4, true),
        (5, false),
        (5, true),
        (6, false),
    ];
    let step_of = |p: i32| -> (i32, bool) {
        let (s, sharp) = STEP[p.rem_euclid(12) as usize];
        (p.div_euclid(12) * 7 + s, sharp)
    };
    // staves: (center y, bottom line step)
    let treble_bottom = 4 * 7 + 2 + 7; // E4
    let bass_bottom = 2 * 7 + 4 + 7; // G2
    let mut staves = Vec::new();
    if grand {
        staves.push((area.top() + area.height() * 0.32, treble_bottom, "𝄞", true));
        staves.push((area.top() + area.height() * 0.70, bass_bottom, "𝄢", false));
    } else if bass_clef {
        staves.push((area.center().y, bass_bottom, "𝄢", false));
    } else {
        staves.push((area.center().y, treble_bottom, "𝄞", true));
    }
    for &(cy, _, clef, _) in &staves {
        for l in -2..=2 {
            let y = cy + l as f32 * line_gap;
            painter.line_segment(
                [
                    Pos2::new(area.left() + 8.0, y),
                    Pos2::new(area.right() - 4.0, y),
                ],
                Stroke::new(1.0_f32, DIM.gamma_multiply(0.6)),
            );
        }
        if treble_clef(clef) {
            painter.text(
                Pos2::new(area.left() + 12.0, cy),
                Align2::LEFT_CENTER,
                clef,
                FontId::proportional(line_gap * 5.0),
                DIM,
            );
        } else {
            // bass clef, drawn: a dot on the F line curling up, over and down,
            // and the two dots either side of the F line
            let g = line_gap;
            let x0 = area.left() + 16.0;
            let fy = cy - g;
            let p = |x: f32, y: f32| Pos2::new(x0 + x * g, fy + y * g);
            let upper = egui::epaint::CubicBezierShape::from_points_stroke(
                [p(0.0, 0.0), p(0.1, -1.3), p(2.0, -1.4), p(2.0, 0.2)],
                false,
                Color32::TRANSPARENT,
                Stroke::new(2.4_f32, DIM),
            );
            let lower = egui::epaint::CubicBezierShape::from_points_stroke(
                [p(2.0, 0.2), p(2.0, 1.3), p(1.0, 2.0), p(0.0, 2.6)],
                false,
                Color32::TRANSPARENT,
                Stroke::new(2.4_f32, DIM),
            );
            painter.add(upper);
            painter.add(lower);
            painter.circle_filled(p(0.15, 0.0), g * 0.33, DIM);
            painter.circle_filled(p(2.6, -0.5), 1.8, DIM);
            painter.circle_filled(p(2.6, 0.5), 1.8, DIM);
        }
    }
    for (i, n) in notes.iter().enumerate() {
        let x = x_of(n.start);
        if !visible(x) || x < area.left() + 40.0 {
            continue;
        }
        let written = n.pitch as i32 + tr;
        let (step, sharp) = step_of(written);
        let staff = if grand {
            if written >= 60 {
                0
            } else {
                1
            }
        } else {
            0
        };
        let (cy, bottom, _, _) = staves[staff];
        let middle = bottom + 4; // middle line
        let y = cy - (step - middle) as f32 * line_gap / 2.0;
        let col = mark_color(i, INK);
        // ledger lines
        let mut s = middle + 6;
        while s <= step {
            let ly = cy - (s - middle) as f32 * line_gap / 2.0;
            painter.line_segment(
                [Pos2::new(x - 9.0, ly), Pos2::new(x + 9.0, ly)],
                Stroke::new(1.0_f32, DIM),
            );
            s += 2;
        }
        let mut s = middle - 6;
        while s >= step {
            let ly = cy - (s - middle) as f32 * line_gap / 2.0;
            painter.line_segment(
                [Pos2::new(x - 9.0, ly), Pos2::new(x + 9.0, ly)],
                Stroke::new(1.0_f32, DIM),
            );
            s -= 2;
        }
        let x_end = x_of(n.end).min(area.right());
        painter.line_segment(
            [Pos2::new(x, y), Pos2::new(x_end, y)],
            Stroke::new(line_gap * 0.5, col.gamma_multiply(0.2)),
        );
        painter.add(egui::Shape::ellipse_filled(
            Pos2::new(x, y),
            Vec2::new(line_gap * 0.62, line_gap * 0.45),
            col,
        ));
        if sharp {
            painter.text(
                Pos2::new(x - line_gap * 1.1, y),
                Align2::RIGHT_CENTER,
                "#",
                FontId::proportional(line_gap * 1.4),
                col,
            );
        }
        if line_gap > 8.0 {
            painter.text(
                Pos2::new(x, y + line_gap * 0.9),
                Align2::CENTER_TOP,
                note_name(written.clamp(0, 127) as u8),
                FontId::proportional(9.0),
                DIM,
            );
        }
    }
}

// ---------------------------------------------------------------- metronome

fn metronome_tab(ui: &mut egui::Ui, sh: &Arc<Shared>, st: &mut Ui) {
    use egui::Key;
    let now = st.started.elapsed().as_secs_f64();
    let mut toggle_play = false;
    let mut tap = false;
    let mut nudge = 0.0;
    if !ui.ctx().wants_keyboard_input() {
        ui.input(|i| {
            toggle_play = i.key_pressed(Key::Space);
            // holding T down mustn't count as tapping
            tap = i.events.iter().any(|e| {
                matches!(e, egui::Event::Key { key: Key::T, pressed: true, repeat: false, .. })
            });
            nudge = i.num_presses(Key::ArrowUp) as f64 - i.num_presses(Key::ArrowDown) as f64;
        });
    }

    // work on a copy, so drawing never keeps the audio thread waiting
    let (mut m, playing, beat) = {
        let p = sh.player.lock();
        (p.s.metronome.clone(), p.metronome.playing(), p.metronome.beat())
    };
    let before = m.clone();
    let gap = ui.spacing().item_spacing.x;
    // at big interface sizes, keep Start in view without scrolling
    let fit = (ui.clip_rect().height() / 420.0).clamp(0.4, 1.0);
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        beat_lights(ui, m.beats, m.accent, beat, 84.0 * fit);
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new(format!("{:.0}", m.bpm))
                    .size(88.0 * fit)
                    .strong()
                    .color(INK),
            );
            let what = match m.unit {
                8 => "eighth-note clicks a minute",
                _ => "beats a minute (BPM)",
            };
            ui.label(RichText::new(what).size(16.0).color(INK));
        });
        ui.add_space(8.0);
        let w = (ui.available_width() - gap) / 2.0;
        ui.horizontal(|ui| {
            let (label, fill) = if playing {
                ("⏹ Stop", LYRE)
            } else {
                ("▶ Start", GOLD)
            };
            toggle_play |= big_button(ui, label, fill, w).clicked();
            // a tap counts when the button goes down, not when it's let go
            let r = big_button(ui, "Tap tempo", GOOD, w)
                .on_hover_text("Click along with the music, or press T, to set the tempo");
            tap |= r.contains_pointer() && ui.input(|i| i.pointer.primary_pressed());
        });
        ui.add_space(8.0);
        let w = (ui.available_width() - 3.0 * gap) / 4.0;
        ui.horizontal(|ui| {
            for d in [-5.0, -1.0, 1.0, 5.0] {
                let label = if d < 0.0 {
                    format!("− {}", -d)
                } else {
                    format!("+ {d}")
                };
                if big_button(ui, &label, CELL, w).clicked() {
                    nudge += d;
                }
            }
        });
        ui.add_space(8.0);
        ui.spacing_mut().slider_width = ui.available_width() - 2.0 * gap;
        let mut bpm = m.bpm;
        let slider = egui::Slider::new(&mut bpm, MIN_BPM..=MAX_BPM).show_value(false);
        if ui.add(slider).changed() {
            m.set_bpm(bpm);
        }
    });
    ui.add_space(6.0);
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("TIME SIGNATURE").strong().color(GOLD));
        ui.horizontal_wrapped(|ui| {
            for (beats, unit) in SIGNATURES {
                let on = (m.beats, m.unit) == (beats, unit);
                let text = RichText::new(format!("{beats}/{unit}"))
                    .size(18.0)
                    .color(if on { Color32::BLACK } else { INK });
                let b = egui::Button::new(text)
                    .fill(if on { GOLD } else { CELL })
                    .min_size(Vec2::new(62.0, 36.0));
                if ui.add(b).clicked() {
                    (m.beats, m.unit) = (beats, unit);
                }
            }
        });
        ui.add_space(6.0);
        ui.checkbox(&mut m.accent, RichText::new("Accent beat 1").size(16.0).color(INK));
        ui.horizontal(|ui| {
            ui.label(RichText::new("Volume").size(16.0).color(INK));
            ui.spacing_mut().slider_width = (ui.available_width() - 2.0 * gap).min(300.0);
            ui.add(egui::Slider::new(&mut m.gain, 0.0..=1.0).show_value(false));
        });
    });

    if nudge != 0.0 {
        m.set_bpm(m.bpm + nudge);
    }
    if tap {
        if let Some(bpm) = st.taps.tap(now) {
            m.set_bpm(bpm);
        }
    }
    if m != before || toggle_play {
        let mut p = sh.player.lock();
        p.s.metronome = m;
        if toggle_play {
            if playing {
                p.metronome.stop();
            } else {
                p.start_metronome();
            }
        }
    }
}

fn big_button(ui: &mut egui::Ui, text: &str, fill: Color32, width: f32) -> egui::Response {
    let ink = if fill == CELL { INK } else { Color32::BLACK };
    ui.add(
        egui::Button::new(RichText::new(text).size(20.0).color(ink))
            .fill(fill)
            .min_size(Vec2::new(width, 48.0)),
    )
}

/// A numbered light for each beat of the bar; the one sounding is lit.
fn beat_lights(ui: &mut egui::Ui, beats: u32, accent: bool, now: Option<u32>, size: f32) {
    let w = ui.available_width();
    let step = (w / beats as f32).min(size);
    let r = step * 0.42;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 2.0 * r + 8.0), Sense::hover());
    let left = rect.center().x - step * (beats as f32 - 1.0) / 2.0;
    for i in 0..beats {
        let c = Pos2::new(left + step * i as f32, rect.center().y);
        let lit = now == Some(i);
        let strong = accent && i == 0;
        let color = if strong { GOLD } else { LYRE };
        ui.painter()
            .circle_filled(c, r, if lit { color } else { CELL });
        if strong {
            ui.painter().circle_stroke(c, r, Stroke::new(3.0_f32, GOLD));
        }
        ui.painter().text(
            c,
            Align2::CENTER_CENTER,
            i + 1,
            FontId::proportional(r),
            if lit { Color32::BLACK } else { INK },
        );
    }
}

// ---------------------------------------------------------------- tuner

fn tuner_tab(ui: &mut egui::Ui, sh: &Arc<Shared>, st: &mut Ui) {
    let (mut inst, mut tuning, mut a4) = {
        let a = sh.app.lock();
        (a.tuner_instrument, a.tuner_tuning.clone(), a.a4)
    };
    ui.horizontal(|ui| {
        ui.label("Instrument");
        let name = inst.map(|i| i.name()).unwrap_or("Chromatic");
        egui::ComboBox::from_id_salt("tinst")
            .width(200.0)
            .selected_text(name)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut inst, None, "Chromatic");
                for i in Instrument::ALL {
                    if i != Instrument::Drums && i != Instrument::Vocals {
                        ui.selectable_value(&mut inst, Some(i), i.name());
                    }
                }
            });
        if let Some(i) = inst.filter(|i| i.is_fretted()) {
            ui.label("Tuning");
            let current = i
                .tunings()
                .into_iter()
                .find(|t| t.1 == tuning)
                .map(|t| t.0)
                .unwrap_or("Standard");
            egui::ComboBox::from_id_salt("ttune")
                .width(180.0)
                .selected_text(current)
                .show_ui(ui, |ui| {
                    for (n, t) in i.tunings() {
                        ui.selectable_value(&mut tuning, t, n);
                    }
                });
        }
        ui.separator();
        ui.label("A4 =");
        ui.add(
            egui::DragValue::new(&mut a4)
                .range(415.0..=466.0)
                .speed(0.1)
                .suffix(" Hz"),
        );
    });
    {
        let mut a = sh.app.lock();
        if a.tuner_instrument != inst {
            tuning = inst.map(|i| i.tuner_notes()).unwrap_or_default();
        }
        if let Some(i) = inst.filter(|i| !i.is_fretted()) {
            tuning = i.tuner_notes();
        }
        a.tuner_instrument = inst;
        a.tuner_tuning = tuning.clone();
        a.a4 = a4;
    }
    ui.add_space(20.0);
    let reading = st.reading.clone();
    let w = ui.available_width().min(760.0);
    ui.vertical_centered(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 260.0), Sense::hover());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, CornerRadius::same(10), CARD);
        let c = Pos2::new(rect.center().x, rect.bottom() - 30.0);
        let r = rect.height() - 70.0;
        // scale: −50 … +50 cents over ±60°
        for k in -10..=10 {
            let cents = k as f32 * 5.0;
            let a = (cents / 50.0) * 60f32.to_radians();
            let (s, co) = a.sin_cos();
            let len = if k % 2 == 0 { 18.0 } else { 9.0 };
            let col = if k == 0 { GOOD } else { DIM };
            p.line_segment(
                [
                    Pos2::new(c.x + s * r, c.y - co * r),
                    Pos2::new(c.x + s * (r - len), c.y - co * (r - len)),
                ],
                Stroke::new(if k == 0 { 3.0_f32 } else { 1.5 }, col),
            );
        }
        match &reading {
            Some(d) => {
                let cents = st.smooth_cents.clamp(-50.0, 50.0);
                let in_tune = cents.abs() < 3.0;
                let a = (cents / 50.0) * 60f32.to_radians();
                let (s, co) = a.sin_cos();
                let col = if in_tune {
                    GOOD
                } else if cents.abs() < 15.0 {
                    GOLD
                } else {
                    BAD
                };
                p.line_segment(
                    [c, Pos2::new(c.x + s * (r - 6.0), c.y - co * (r - 6.0))],
                    Stroke::new(4.0_f32, col),
                );
                p.circle_filled(c, 8.0, col);
                p.text(
                    Pos2::new(rect.center().x, c.y - 95.0),
                    Align2::CENTER_CENTER,
                    &d.note,
                    FontId::proportional(56.0),
                    col,
                );
                p.text(
                    Pos2::new(rect.center().x, rect.bottom() - 12.0),
                    Align2::CENTER_BOTTOM,
                    format!(
                        "{:+.0} ¢   {:.2} Hz  (target {:.2} Hz)",
                        d.cents, d.hz, d.target_hz
                    ),
                    FontId::monospace(13.0),
                    INK,
                );
                if in_tune {
                    p.text(
                        Pos2::new(rect.right() - 20.0, rect.top() + 20.0),
                        Align2::RIGHT_TOP,
                        "IN TUNE",
                        FontId::proportional(16.0),
                        GOOD,
                    );
                }
            }
            None => {
                p.text(
                    Pos2::new(rect.center().x, c.y - 80.0),
                    Align2::CENTER_CENTER,
                    "Play a note",
                    FontId::proportional(26.0),
                    DIM,
                );
            }
        }
        ui.add_space(10.0);
        // strings
        if !tuning.is_empty() {
            ui.horizontal(|ui| {
                let total = tuning.len() as f32 * 68.0
                    + (tuning.len().saturating_sub(1)) as f32 * ui.spacing().item_spacing.x;
                ui.add_space((ui.available_width() - total).max(0.0) / 2.0);
                for (i, &n) in tuning.iter().enumerate() {
                    let active = reading.as_ref().and_then(|d| d.string) == Some(i);
                    let txt = RichText::new(note_name(n)).size(18.0).color(if active {
                        Color32::BLACK
                    } else {
                        INK
                    });
                    ui.add(
                        egui::Button::new(txt)
                            .fill(if active { GOOD } else { CELL })
                            .min_size(Vec2::new(68.0, 40.0)),
                    );
                }
            });
        }
    });
    ui.add_space(10.0);
    if !crate::STANDALONE.load(Ordering::Relaxed) {
        ui.label(RichText::new("The tuner listens to this track's input.").color(DIM));
    } else {
        let pick = if cfg!(target_os = "macos") {
            "Pick another in System Settings > Sound, then reopen Orpheus."
        } else if cfg!(windows) {
            "Pick another in Settings > System > Sound, then reopen Orpheus."
        } else {
            "Use qpwgraph, or start with --connect-jack-inputs, to pick another."
        };
        ui.label(RichText::new(format!("The tuner listens to the default input. {pick}")).color(DIM));
    }
}

// ---------------------------------------------------------------- settings

fn settings(ui: &mut egui::Ui, sh: &Arc<Shared>) {
    let engine = sh.engine.lock().clone();
    let job = sh.job.lock().clone();
    card(ui, |ui| {
        ui.label(RichText::new("INTERFACE SIZE").strong().color(GOLD));
        ui.label("Makes all the text, buttons, tab and notation bigger or smaller.");
        ui.horizontal(|ui| {
            // While dragging, hold the new size until release, so the
            // slider doesn't rescale under the pointer.
            let id = egui::Id::new("orpheus-size-drag");
            let saved = sh.app.lock().ui_scale * 100.0;
            let mut pct = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(saved);
            let r = ui.add(
                egui::Slider::new(&mut pct, MIN_SCALE * 100.0..=MAX_SCALE * 100.0)
                    .step_by(5.0)
                    .suffix("%"),
            );
            if r.dragged() {
                ui.data_mut(|d| d.insert_temp(id, pct));
            } else {
                ui.data_mut(|d| d.remove::<f32>(id));
                if r.changed() || r.drag_stopped() {
                    set_scale(sh, pct / 100.0);
                }
            }
            ui.separator();
            size_buttons(ui, sh, false);
        });
        let mut fit = sh.app.lock().ui_fit;
        if ui
            .checkbox(&mut fit, "Grow with the window")
            .on_hover_text("When the window is bigger than the normal layout (maximized or full screen), make everything bigger to fill it, rather than just adding empty space.")
            .changed()
        {
            sh.app.lock().ui_fit = fit;
        }
        ui.label(RichText::new("Shortcuts: Ctrl + and Ctrl − anywhere, Ctrl 0 for 100%.").color(DIM).small());
    });
    ui.add_space(6.0);
    card(ui, |ui| {
        ui.label(RichText::new("STEM SEPARATION").strong().color(GOLD));
        ui.label("Orpheus splits songs with Demucs (htdemucs), running on this computer. It lives in its own Python environment, which Orpheus sets up once (a 1–3 GB download).");
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("Status:");
            if engine.ok {
                ui.label(
                    RichText::new(format!(
                        "Ready on {}",
                        engine.gpu.clone().unwrap_or(engine.device.clone())
                    ))
                    .color(GOOD),
                );
                ui.label(RichText::new(&engine.detail).color(DIM));
            } else {
                ui.label(RichText::new(&engine.detail).color(GOLD));
            }
            if ui.small_button("Check again").clicked() {
                sh.request(Request::CheckEngine);
            }
        });
        let mut accel = sh.app.lock().accel;
        if !Accel::choices().contains(&accel) {
            accel = Accel::Cpu;
        }
        ui.horizontal(|ui| {
            ui.label("Run it on");
            for &a in Accel::choices() {
                ui.radio_value(&mut accel, a, a.label());
            }
        });
        sh.app.lock().accel = accel;
        ui.horizontal(|ui| {
            let label = if engine.ok {
                "Reinstall"
            } else {
                "Set up stem separation"
            };
            if ui
                .add_enabled(
                    !job.running,
                    egui::Button::new(RichText::new(label).color(Color32::BLACK)).fill(GOLD),
                )
                .clicked()
            {
                sh.request(Request::SetupEngine(accel));
            }
            ui.label(
                RichText::new(format!(
                    "in {}",
                    crate::analysis::stems::venv_dir().display()
                ))
                .color(DIM)
                .small(),
            );
        });
        if job.title.starts_with("Setting up") {
            egui::ScrollArea::vertical()
                .max_height(140.0)
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    for l in &job.log {
                        ui.label(RichText::new(l).monospace().small().color(DIM));
                    }
                });
        }
    });
    ui.add_space(6.0);
    card(ui, |ui| {
        ui.label(RichText::new("IMPORTING").strong().color(GOLD));
        let mut a = sh.app.lock();
        ui.checkbox(&mut a.separate, "Separate stems when importing");
        ui.horizontal(|ui| {
            ui.label("Model");
            for m in [Model::SixStem, Model::FourStemFine] {
                ui.radio_value(&mut a.model, m, m.label());
            }
        });
        ui.horizontal(|ui| {
            ui.label("Quality passes");
            ui.add(egui::DragValue::new(&mut a.shifts).range(1..=5))
                .on_hover_text(
                    "Demucs shifts: 2 or more is a little cleaner and takes that many times longer",
                );
        });
        ui.label(
            RichText::new(format!(
                "Songs are kept in {}",
                crate::project::library_dir().display()
            ))
            .color(DIM)
            .small(),
        );
    });
}
