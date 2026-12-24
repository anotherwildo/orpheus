# Patches

`nih-plug-standalone-audio.patch` changes how nih-plug's standalone apps use sound on
macOS and Windows: `--input-device default` opens the default audio input, and any
sample rate, number of channels and block size works. It's only used for those apps;
`packaging/native-audio.sh` applies it. The same patch is in Ouroboros Synth, which also
uses its MIDI part.
