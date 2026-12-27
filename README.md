# Orpheus

Learn songs by ear. Import a song and Orpheus splits it into stems, transcribes
each part to tab or notation, and works out the beat, key and chords. Then you
can practice it: slow it down without changing the pitch, loop the hard part
with a count-in and a speed trainer, mute your part and play along, get
scored, jam over a generated backing band, and tune up. There's also a
metronome for practicing without a song. It works as an
**app** and as a **CLAP / VST3 plugin** for Bitwig and other DAWs.

![Orpheus](docs/screenshot.png)

## What it does

- **Stems.** Splits a song into vocals, drums, bass, guitar, piano and other
  with [Demucs](https://github.com/facebookresearch/demucs) (htdemucs_6s), or
  into four cleaner stems (htdemucs_ft). This runs on your own computer, on an
  NVIDIA or AMD GPU if you have one and on the CPU if you don't. Each stem has
  mute, solo and level controls, so you can isolate one instrument or take
  one out.
- **Slow down, keep the pitch.** You can set the speed from 25 % to 150 % and
  transpose ±12 semitones with fine tuning in cents, using
  [Signalsmith Stretch](https://signalsmith-audio.co.uk/code/stretch/).
  Transposing is handy for songs in E♭ tuning, and fine tuning for recordings
  that aren't at A = 440.
- **Loops.** Drag across the overview to set a loop, or use set A/B, *bar* or
  *snap to beats*. A loop can have a one-bar count-in and a click that
  follows the song's own beat. The **speed trainer** starts the loop slow and
  speeds it up every few passes until it reaches your target.
- **Transcription.** Notes come from Spotify's
  [Basic Pitch](https://github.com/spotify/basic-pitch) model, run in Rust.
  Drum hits come from the drum stem (kick, snare, hi-hat open and closed,
  ride, crash, toms). Orpheus also finds the beat and downbeats, the chords
  and the key.
- **Tab and sheet music.**
  - **Guitar** (6- and 7-string) and **bass** (4- and 5-string) get tab, with
    fingerings chosen to keep your hand in one place. Alternate tunings and a
    capo are supported.
  - **Keys** get a grand staff and **drums** get a percussion staff.
  - **Horns** are written in their own key: trumpet, clarinet and tenor sax
    in B♭, alto and baritone sax in E♭, horn in F, plus trombone and flute.
  - Any part can be read on any instrument. For example, a sax player can
    read the vocal line.
  - The Practice screen scrolls the part along with the music. *Export →
    Sheet music + tab* writes MusicXML for printing from MuseScore, Guitar
    Pro, TuxGuitar or Dorico.
- **Jam along.**
  - *Mute my part* takes your stem out of the mix.
  - *Jam score* listens to your instrument on the input and colors each note
    green or red. It keeps a percentage and a streak, and it scores drums by
    timing.
  - *Backing band* plays drums, bass and pads generated from the song's
    chords, in straight, half-time, shuffle or ballad style.
- **Metronome.** A steady click that doesn't need a song: 20 to 300 BPM, tap
  tempo, time signatures from 2/4 to 12/8, an accent on beat 1 that you can
  turn off, and a light for each beat.
- **Tuner.** A chromatic tuner with presets for every instrument and tuning,
  including concert tuning notes for horns. You can set A4 from 415 to 466 Hz.
- **Export.** You can export:
  - MusicXML (notation and tab)
  - MIDI, which carries the song's real tempo map so it lines up with the
    recording in Bitwig
  - a chord chart
  - the audio as you have it mixed, for example a backing track without your
    part

## Install

**Fedora** (Copr): `sudo dnf copr enable anotherwildo/apps && sudo dnf install orpheus`

**Debian 13 / Ubuntu 26.04** (after adding the
[apt repository](https://github.com/anotherwildo/Packages#install)): `sudo apt install orpheus`

**Arch** (AUR): `yay -S orpheus`

These packages update with the rest of your system. You can also use the
[release zip](https://github.com/anotherwildo/orpheus/releases): unzip it and
run `./install.sh`. To install from the source, run `./install.sh`, which
builds first. Building needs
`sudo dnf install cargo gcc-c++ clang-devel alsa-lib-devel jack-audio-connection-kit-devel`.

This installs:

- the app, as **Orpheus** in your app menu (`~/.local/bin/orpheus`)
- `Orpheus.clap` in `~/.clap` and `Orpheus.vst3` in `~/.vst3`

### Stem separation, once

Open **Settings** and choose what Demucs runs on: NVIDIA, AMD or CPU only.
Then press **Set up stem separation**. Orpheus makes a Python environment in
`~/.local/share/orpheus/engine` and installs PyTorch and Demucs there. That's
a 1 GB download for CPU only and about 3 GB with GPU support. The first
separation also downloads the model, which is 80–300 MB. After that,
everything runs offline. From a terminal you can do the same with
`orpheus --setup-stems cpu` (or `nvidia`, or `amd`).

Without the engine, songs still import as one track, and you still get
transcription, chords, slow-down, looping and the tuner. For AMD on ROCm, if
PyTorch has moved its wheels to a newer ROCm, set `ORPHEUS_TORCH_INDEX` to
the index URL from pytorch.org before setting up.

## Using it

1. **Library → Import songs.** Choose one or more MP3, FLAC, WAV, AIFF, Ogg
   or M4A files. A 4-minute song takes about a minute on a GPU and a few
   minutes on the CPU.
2. **Practice.**
   - Pick **My part** and the instrument you'll **play it on** (for example
     the guitar stem on a 7-string in drop A).
   - Press **Space** to play or stop. **L** turns the loop on and off, and
     **[** and **]** set the loop's start and end at the playhead.
   - Turn on **Mute my part** and **Jam score**, and play along.
3. **Metronome.**
   - Press **Space** to start or stop. Set the tempo with the slider, the
     **−** and **+** buttons or the **Up** and **Down** arrows, or press
     **T** (or **Tap tempo**) along with the music.
   - The tempo counts clicks, so in 6/8 it's the number of eighth notes a
     minute.
   - It keeps going when you switch pages, so you can use it with the tuner.
     Playing a song stops it, and starting it stops the song.
   - In Bitwig it runs at its own tempo and doesn't follow the transport.
4. **Tuner.** Plug in through your interface or your Waza and tune up.

In the **app**, audio goes through JACK, which PipeWire provides on Fedora.
Your instrument comes in on the default input; to use another input, run
`orpheus --connect-jack-inputs 'device:capture_1'` or connect it in qpwgraph.
In **Bitwig**, put Orpheus on an audio track with your instrument as the
track's input. The tuner and scoring listen to that input, and Orpheus starts
and stops with Bitwig's transport.

### Command line

```
orpheus --import song.flac [--no-stems] [--musicxml out.musicxml] [--midi out.mid]
orpheus --setup-stems cpu|nvidia|amd
```

## On a Mac

The app plays your default input and output (System Settings > Sound) and asks to use the
microphone the first time.

The macOS build (Apple Silicon and Intel) is on the
[releases page](https://github.com/anotherwildo/orpheus/releases): the app, the
CLAP and the VST3. Drag **Orpheus.app** to Applications; it isn't notarized, so
the first time, open it once, then go to **System Settings > Privacy & Security** and click **Open Anyway**. The plugins go in
`~/Library/Audio/Plug-Ins/CLAP` and `~/Library/Audio/Plug-Ins/VST3`.

Stem separation needs Python 3 (from python.org, or `brew install python`); set
it up from the app as on Linux. On Apple Silicon, Demucs runs on the GPU.

## On Windows

For Windows 10 or 11, run `Orpheus-…-Windows-Setup.exe` from the
[releases page](https://github.com/anotherwildo/orpheus/releases). It installs the app
and, if you leave them ticked, the CLAP and VST3 plugins. Until it's signed, Windows
warns you: click **More info**, then **Run anyway**.

- **Stem separation** needs [Python](https://www.python.org/downloads/) 3.10 or newer; 3.12
  is a good choice. Then set it up from **Settings** in Orpheus. It can run on an NVIDIA
  card or the CPU (PyTorch has no AMD version for Windows).
- **Sound:** the app uses Windows's default input and output. That adds some delay to what
  you play, so if you play along through Orpheus, use the plugin in a DAW with your
  interface's ASIO driver, or start [JACK](https://jackaudio.org) before the app.
- Your songs and the stem engine are in `%LOCALAPPDATA%\orpheus`, with a `log.txt` that says
  which devices were opened. Uninstalling leaves that folder, so your songs are safe;
  delete it yourself if you don't want them.

## How good is the transcription?

It's a starting point, not a finished chart. Basic Pitch is a strong
general-purpose model. It does best on clean, isolated stems such as bass,
lead lines and keys, and it is weaker on dense distorted rhythm guitar. The
drum transcription is signal processing, not a neural model: it gets the
groove (kick, snare, hats) far more often than it gets fills. Chords are
detected per beat from the harmonic stems. Use your ears, and change the
instrument or tuning if the tab looks awkward.

## Building

```
cargo xtask bundle orpheus --release   # target/bundled: Orpheus (app), Orpheus.clap, Orpheus.vst3
cargo test --lib
```

Windows and macOS builds need Rust, a C++ compiler and LLVM (for the
Signalsmith Stretch bindings). Stem separation there uses the same Python
setup (`py` on Windows, `python3` on macOS, where Apple GPUs are used through
MPS).

## License

GPL-3.0-or-later. Basic Pitch's model is Apache-2.0 (Spotify). Signalsmith
Stretch is MIT. Demucs is MIT (Meta), installed separately at setup.
