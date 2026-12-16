#!/bin/sh
rm -f "$HOME/.local/bin/orpheus" "$HOME/.clap/Orpheus.clap" \
    "$HOME/.local/share/applications/orpheus.desktop" \
    "$HOME/.local/share/icons/hicolor/scalable/apps/orpheus.svg"
rm -rf "$HOME/.vst3/Orpheus.vst3"
echo "Orpheus removed. Your songs and the stem separation engine are still in ~/.local/share/orpheus (delete that folder to free the space)."
