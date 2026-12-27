# Orpheus: the app plus the CLAP and VST3 plugins. Built on Fedora Copr from
# a source RPM made by .copr/Makefile. The build downloads the Rust crates
# pinned in Cargo.lock, so it runs with networking on (copr-cli --enable-net on):
# nih-plug pins two revisions of baseview, which `cargo vendor` can't bundle.
%global fallback_version 0.4.0
%global debug_package %{nil}

Name:           orpheus
Version:        %{?pkg_version}%{!?pkg_version:%{fallback_version}}
Release:        1%{?dist}
Summary:        Learn songs by ear: stems, slow-down, tab and sheet music, jam-along and tuner

License:        GPL-3.0-or-later
URL:            https://github.com/anotherwildo/orpheus
Source0:        %{name}-%{version}.tar.gz

ExclusiveArch:  x86_64
BuildRequires:  cargo
BuildRequires:  rust
BuildRequires:  gcc
BuildRequires:  gcc-c++
BuildRequires:  clang-devel
BuildRequires:  pkgconfig(alsa)
BuildRequires:  pkgconfig(jack)
BuildRequires:  pkgconfig(x11)
BuildRequires:  pkgconfig(x11-xcb)
BuildRequires:  pkgconfig(xcb)
BuildRequires:  pkgconfig(gl)
BuildRequires:  pkgconfig(wayland-client)
BuildRequires:  desktop-file-utils
Requires:       pipewire-jack-audio-connection-kit
Recommends:     python3
# python3 is for the one-time stem separation setup (Demucs in its own venv)

%description
Orpheus helps you learn songs by ear. Import a song and it splits it into
stems (vocals, drums, bass, guitar, piano, other) with Demucs on your own
computer, transcribes each part, and works out the beat, key and chords.
Practice with tab for 6/7-string guitar and 4/5-string bass, notation for
keys and horns, and drum notation; slow down without changing pitch, loop
with a count-in and speed trainer, mute your part and play along with
scoring, jam over a generated backing band, and tune up. Exports MusicXML,
MIDI and chord charts. Works as an app and as CLAP and VST3 plugins.

%prep
%autosetup -n %{name}-%{version}

%build
export CARGO_HOME=$PWD/.cargo-home
cargo build --release --locked

%install
install -Dpm 0755 target/release/orpheus %{buildroot}%{_bindir}/orpheus
install -Dpm 0755 target/release/liborpheus.so %{buildroot}%{_prefix}/lib/clap/Orpheus.clap
mkdir -p %{buildroot}%{_prefix}/lib/vst3/Orpheus.vst3/Contents/x86_64-linux
ln -s ../../../../clap/Orpheus.clap \
    %{buildroot}%{_prefix}/lib/vst3/Orpheus.vst3/Contents/x86_64-linux/Orpheus.so
install -Dpm 0644 data/orpheus.svg %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/orpheus.svg
desktop-file-install --dir=%{buildroot}%{_datadir}/applications data/orpheus.desktop

%check
export CARGO_HOME=$PWD/.cargo-home
cargo test --release --locked --lib

%files
%license LICENSE
%doc README.md
%{_bindir}/orpheus
%dir %{_prefix}/lib/clap
%{_prefix}/lib/clap/Orpheus.clap
%dir %{_prefix}/lib/vst3
%{_prefix}/lib/vst3/Orpheus.vst3
%{_datadir}/applications/orpheus.desktop
%{_datadir}/icons/hicolor/scalable/apps/orpheus.svg

%changelog
* Sun Dec 27 2026 anotherwildo - 0.4.0-1
- Metronome tab: tempo, tap tempo, time signature and accent, no song needed
- Fixed the app being silent when JACK or PipeWire uses blocks over 512 samples
- The tabs and song title no longer run into the size buttons at big interface sizes

* Sun Dec 27 2026 anotherwildo - 0.3.0-1
- Orpheus for Windows, and fixes on macOS

* Sun Dec 20 2026 anotherwildo - 0.2.0-1
- Ask the Tutor (Help tab, standalone app): learn Orpheus with a local AI tutor
  through Ollama, answering from its manual (optional: needs Ollama running)

* Sat Dec 19 2026 anotherwildo - 0.1.2-1
- macOS version (Apple Silicon and Intel): the app, CLAP and VST3

* Sat Dec 19 2026 anotherwildo - 0.1.1-1
- Interface size: zoom everything (A-/A+, Ctrl +/-, Settings slider, grows with the window)
- install.sh builds the VST3 bundle from the CLAP library
- Help: Support Wildo's World

* Wed Dec 16 2026 anotherwildo - 0.1.0-1
- First release
