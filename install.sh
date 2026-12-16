#!/bin/sh
# Install Orpheus for your user:
#   the app         ~/.local/bin/orpheus (+ menu entry and icon)
#   the plugins     ~/.clap/Orpheus.clap and ~/.vst3/Orpheus.vst3
# Run it from the unzipped release, or from the source folder (it builds first).
set -e
cd "$(dirname "$0")"
if [ -e Orpheus.clap ]; then
    src=.
else
    command -v cargo >/dev/null || { echo "Rust isn't installed: sudo dnf install cargo gcc-c++ clang-devel alsa-lib-devel jack-audio-connection-kit-devel"; exit 1; }
    cargo xtask bundle orpheus --release
    src=target/bundled
fi
mkdir -p "$HOME/.local/bin" "$HOME/.clap" "$HOME/.vst3" \
    "$HOME/.local/share/applications" "$HOME/.local/share/icons/hicolor/scalable/apps"
install -m 0755 "$src/Orpheus" "$HOME/.local/bin/orpheus"
cp -f "$src/Orpheus.clap" "$HOME/.clap/"
rm -rf "$HOME/.vst3/Orpheus.vst3"
if [ -d "$src/Orpheus.vst3" ]; then
    cp -r "$src/Orpheus.vst3" "$HOME/.vst3/"
else
    # the release zip ships the plugin library once; the VST3 bundle is the same file
    mkdir -p "$HOME/.vst3/Orpheus.vst3/Contents/x86_64-linux"
    cp -f "$src/Orpheus.clap" "$HOME/.vst3/Orpheus.vst3/Contents/x86_64-linux/Orpheus.so"
fi
d=data; [ -e orpheus.desktop ] && d=.
cp -f "$d/orpheus.desktop" "$HOME/.local/share/applications/"
cp -f "$d/orpheus.svg" "$HOME/.local/share/icons/hicolor/scalable/apps/"
command -v update-desktop-database >/dev/null && update-desktop-database -q "$HOME/.local/share/applications" || true
echo "Installed. Open Orpheus from your app menu, or restart Bitwig (or rescan plug-ins) and add it to an audio track. To split songs into stems, open Settings in Orpheus once and press \"Set up stem separation\"."
