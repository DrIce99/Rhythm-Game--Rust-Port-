//! Decodifica dei file audio. Lo stesso decoder serve sia all'analisi sia alla
//! riproduzione, quindi il tempo 0 dei livelli coincide sempre con quello del brano.

use crate::names::Tags;
use std::path::Path;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::{MetadataOptions, MetadataRevision, StandardTagKey};
use symphonia::core::probe::{Hint, ProbeResult};

pub const AUDIO_EXT: [&str; 5] = ["mp3", "wav", "flac", "ogg", "m4a"];

pub struct Track {
    pub sr: u32,
    pub frames: Vec<[f32; 2]>,
}

impl Track {
    pub fn duration(&self) -> f64 {
        self.frames.len() as f64 / self.sr as f64
    }
}

pub fn is_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| AUDIO_EXT.contains(&e.to_lowercase().as_str()))
        .unwrap_or(false)
}

fn probe(path: &Path) -> Result<ProbeResult, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("Non riesco ad aprire il file: {e}"))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions { enable_gapless: true, ..Default::default() },
            &MetadataOptions::default(),
        )
        .map_err(|e| format!("Formato audio non riconosciuto: {e}"))
}

/// Titolo e autore salvati nel file, senza decodificare l'audio.
pub fn tags(path: &Path) -> Tags {
    let mut out = Tags::default();
    let Ok(mut p) = probe(path) else { return out };
    let mut read = |rev: &MetadataRevision| {
        let get = |key: StandardTagKey| {
            let mut v: Vec<String> = Vec::new();
            for t in rev.tags().iter().filter(|t| t.std_key == Some(key)) {
                let s = t.value.to_string().trim().to_string();
                if !s.is_empty() && !v.contains(&s) {
                    v.push(s);
                }
            }
            (!v.is_empty()).then(|| v.join(", "))
        };
        out.title = out.title.take().or_else(|| get(StandardTagKey::TrackTitle));
        out.artist = out.artist.take().or_else(|| get(StandardTagKey::Artist)).or_else(|| get(StandardTagKey::AlbumArtist));
    };
    // i dettagli possono stare nel contenitore (mp4, flac) o davanti all'audio (ID3 degli mp3)
    if let Some(r) = p.format.metadata().skip_to_latest() {
        read(r);
    }
    if let Some(r) = p.metadata.get().as_mut().and_then(|m| m.skip_to_latest()) {
        read(r);
    }
    out
}

pub fn load(path: &Path) -> Result<Track, String> {
    let mut format = probe(path)?.format;
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.sample_rate.is_some())
        .ok_or("Nessuna traccia audio nel file")?;
    let id = track.id;
    let mut sr = track.codec_params.sample_rate.unwrap_or(44100);
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| format!("Codec non supportato: {e}"))?;

    let mut frames: Vec<[f32; 2]> = Vec::new();
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(_) => break, // fine del file
        };
        if packet.track_id() != id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(buf) => {
                let spec = *buf.spec();
                sr = spec.rate;
                let ch = spec.channels.count().max(1);
                let mut sb = SampleBuffer::<f32>::new(buf.capacity() as u64, spec);
                sb.copy_interleaved_ref(buf);
                for s in sb.samples().chunks_exact(ch) {
                    frames.push(if ch == 1 { [s[0], s[0]] } else { [s[0], s[1]] });
                }
            }
            Err(Error::DecodeError(_)) => continue, // pacchetto rovinato: si salta
            Err(_) => break,
        }
    }
    if frames.len() < sr as usize {
        return Err("Il file audio è vuoto o troppo corto".into());
    }
    Ok(Track { sr, frames })
}
