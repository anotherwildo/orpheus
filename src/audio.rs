//! Reading songs (anything Symphonia decodes: MP3, FLAC, WAV, AIFF, Ogg,
//! Opus-in-Ogg excepted, AAC/ALAC in M4A), resampling, and WAV I/O.

use rubato::{FftFixedIn, Resampler};
use std::path::Path;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::{MetadataOptions, StandardTagKey};
use symphonia::core::probe::Hint;

/// The rate everything is stored and analyzed at (what Demucs expects).
pub const SR: u32 = 44100;

#[derive(Clone, Debug, Default)]
pub struct Stereo {
    pub l: Vec<f32>,
    pub r: Vec<f32>,
}

impl Stereo {
    pub fn len(&self) -> usize {
        self.l.len()
    }

    pub fn is_empty(&self) -> bool {
        self.l.is_empty()
    }

    pub fn mono(&self) -> Vec<f32> {
        crate::analysis::mono(&self.l, &self.r)
    }

    pub fn silent(n: usize) -> Self {
        Self {
            l: vec![0.0; n],
            r: vec![0.0; n],
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Tags {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
}

/// Decode a file to stereo at 44.1 kHz.
pub fn decode(path: &Path) -> Result<(Stereo, Tags), String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let mut probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| format!("Can't read this file: {e}"))?;
    let mut tags = Tags::default();
    let mut take_tags = |rev: &symphonia::core::meta::MetadataRevision| {
        for t in rev.tags() {
            match t.std_key {
                Some(StandardTagKey::TrackTitle) => tags.title = Some(t.value.to_string()),
                Some(StandardTagKey::Artist) => tags.artist = Some(t.value.to_string()),
                Some(StandardTagKey::Album) => tags.album = Some(t.value.to_string()),
                _ => {}
            }
        }
    };
    if let Some(m) = probed.metadata.get() {
        if let Some(rev) = m.current() {
            take_tags(rev);
        }
    }
    let mut format = probed.format;
    if let Some(rev) = format.metadata().current() {
        take_tags(rev);
    }
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != symphonia::core::codecs::CODEC_TYPE_NULL)
        .ok_or("No audio track in this file")?;
    let track_id = track.id;
    let sr = track
        .codec_params
        .sample_rate
        .ok_or("Unknown sample rate")?;
    let mut dec = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| format!("Unsupported codec: {e}"))?;
    let mut l = Vec::new();
    let mut r = Vec::new();
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(symphonia::core::errors::Error::IoError(e))
                if e.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break
            }
            Err(symphonia::core::errors::Error::ResetRequired) => break,
            Err(e) => return Err(e.to_string()),
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match dec.decode(&packet) {
            Ok(d) => d,
            Err(symphonia::core::errors::Error::DecodeError(_)) => continue,
            Err(e) => return Err(e.to_string()),
        };
        let spec = *decoded.spec();
        let ch = spec.channels.count().max(1);
        let mut buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        buf.copy_interleaved_ref(decoded);
        for frame in buf.samples().chunks(ch) {
            l.push(frame[0]);
            r.push(if ch > 1 { frame[1] } else { frame[0] });
        }
    }
    if l.is_empty() {
        return Err("The file has no audio".into());
    }
    let audio = if sr != SR {
        let mut v = resample_channels(&[l, r], sr as f64, SR as f64);
        let r = v.pop().unwrap();
        let l = v.pop().unwrap();
        Stereo { l, r }
    } else {
        Stereo { l, r }
    };
    if tags.title.is_none() {
        tags.title = path.file_stem().map(|s| s.to_string_lossy().into_owned());
    }
    Ok((audio, tags))
}

/// High-quality FFT resampling of whole channels, compensating the delay.
pub fn resample_channels(ch: &[Vec<f32>], from: f64, to: f64) -> Vec<Vec<f32>> {
    let n = ch.first().map_or(0, |c| c.len());
    if n == 0 || (from - to).abs() < 0.5 {
        return ch.to_vec();
    }
    let chunk = 1024;
    let mut rs = match FftFixedIn::<f32>::new(
        from.round() as usize,
        to.round() as usize,
        chunk,
        2,
        ch.len(),
    ) {
        Ok(r) => r,
        Err(_) => return ch.to_vec(),
    };
    let delay = rs.output_delay();
    let want = (n as f64 * to / from).round() as usize;
    let mut out: Vec<Vec<f32>> = vec![Vec::with_capacity(want + delay + chunk); ch.len()];
    let mut pos = 0;
    while pos + chunk <= n {
        let block: Vec<&[f32]> = ch.iter().map(|c| &c[pos..pos + chunk]).collect();
        if let Ok(o) = rs.process(&block, None) {
            for (d, s) in out.iter_mut().zip(o) {
                d.extend(s);
            }
        }
        pos += chunk;
    }
    let rest: Vec<&[f32]> = ch.iter().map(|c| &c[pos..]).collect();
    if let Ok(o) = rs.process_partial(Some(&rest), None) {
        for (d, s) in out.iter_mut().zip(o) {
            d.extend(s);
        }
    }
    // flush
    while out[0].len() < want + delay {
        match rs.process_partial::<&[f32]>(None, None) {
            Ok(o) if !o[0].is_empty() => {
                for (d, s) in out.iter_mut().zip(o) {
                    d.extend(s);
                }
            }
            _ => break,
        }
    }
    for c in out.iter_mut() {
        let end = (delay + want).min(c.len());
        *c = c[delay.min(end)..end].to_vec();
        c.resize(want, 0.0);
    }
    out
}

pub fn write_wav(path: &Path, a: &Stereo, sr: u32) -> Result<(), String> {
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: sr,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut w = hound::WavWriter::create(path, spec).map_err(|e| e.to_string())?;
    for (l, r) in a.l.iter().zip(&a.r) {
        w.write_sample(*l).map_err(|e| e.to_string())?;
        w.write_sample(*r).map_err(|e| e.to_string())?;
    }
    w.finalize().map_err(|e| e.to_string())
}

pub fn read_wav(path: &Path) -> Result<Stereo, String> {
    let mut rd = hound::WavReader::open(path).map_err(|e| e.to_string())?;
    let spec = rd.spec();
    let ch = spec.channels.max(1) as usize;
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => rd.samples::<f32>().map(|s| s.unwrap_or(0.0)).collect(),
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1i64 << (spec.bits_per_sample - 1)) as f32;
            rd.samples::<i32>()
                .map(|s| s.unwrap_or(0) as f32 * scale)
                .collect()
        }
    };
    let mut a = Stereo::default();
    for f in samples.chunks(ch) {
        a.l.push(f[0]);
        a.r.push(if ch > 1 { f[1] } else { f[0] });
    }
    if spec.sample_rate != SR {
        let mut v = resample_channels(
            &[std::mem::take(&mut a.l), std::mem::take(&mut a.r)],
            spec.sample_rate as f64,
            SR as f64,
        );
        a.r = v.pop().unwrap();
        a.l = v.pop().unwrap();
    }
    Ok(a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resample_keeps_length_and_pitch() {
        let x: Vec<f32> = (0..48000)
            .map(|i| (std::f32::consts::TAU * 1000.0 * i as f32 / 48000.0).sin())
            .collect();
        let y = resample_channels(&[x], 48000.0, 44100.0).pop().unwrap();
        assert_eq!(y.len(), 44100);
        // zero crossings ≈ 2000 per second
        let zc = y[100..44000]
            .windows(2)
            .filter(|w| w[0] <= 0.0 && w[1] > 0.0)
            .count();
        assert!((zc as i32 - 993).abs() < 5, "{zc}");
    }

    #[test]
    fn wav_roundtrip() {
        let dir = std::env::temp_dir().join("orpheus-wav-test");
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t.wav");
        let a = Stereo {
            l: vec![0.1, 0.2, -0.3],
            r: vec![0.0, 0.5, 1.0],
        };
        write_wav(&p, &a, SR).unwrap();
        let b = read_wav(&p).unwrap();
        assert_eq!(a.l, b.l);
        assert_eq!(a.r, b.r);
    }
}
