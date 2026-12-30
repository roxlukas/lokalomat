//! Audio input: decodes common formats (WAV, MP3, FLAC, OGG/Vorbis, M4A/AAC,
//! ALAC, MKV audio) with `symphonia` into mono at the source sample rate –
//! a 16-bit WAV for transcription (`whisper-cli` resamples it to 16 kHz) or
//! samples in memory for voice recordings (V6: trim, waveform, quality).

use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::Path;

use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("unsupported or damaged audio file: {0}")]
    Unsupported(String),
    #[error("the file has no audio")]
    Empty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioInfo {
    pub duration_ms: u64,
    pub sample_rate: u32,
    pub channels: usize,
}

/// Receives the mono samples of one packet and the sample rate; returns false
/// to stop decoding.
type OnMono<'a> = dyn FnMut(&[f32], u32) -> Result<bool, AudioError> + 'a;

/// Decodes `input` and calls `on_mono(samples, rate)` with the mono samples of
/// every packet. Returns `(rate, channels)`.
fn decode_frames(input: &Path, on_mono: &mut OnMono<'_>) -> Result<(u32, usize), AudioError> {
    let file = File::open(input)?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = input.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| AudioError::Unsupported(e.to_string()))?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or(AudioError::Empty)?;
    let track_id = track.id;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or(AudioError::Empty)?
        .clone();
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(&params, &AudioDecoderOptions::default())
        .map_err(|e| AudioError::Unsupported(e.to_string()))?;

    let mut rate = params.sample_rate.unwrap_or(0);
    let mut channels = 0usize;
    let mut interleaved: Vec<f32> = Vec::new();
    let mut mono: Vec<f32> = Vec::new();
    loop {
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(AudioError::Unsupported(e.to_string())),
        };
        if packet.track_id != track_id {
            continue;
        }
        let buf = match decoder.decode(&packet) {
            Ok(b) => b,
            // A damaged frame is skipped, like players do.
            Err(SymError::DecodeError(_)) => continue,
            Err(e) => return Err(AudioError::Unsupported(e.to_string())),
        };
        let spec = buf.spec();
        rate = spec.rate();
        let ch = spec.channels().count().max(1);
        channels = ch;
        interleaved.resize(buf.samples_interleaved(), 0.0);
        buf.copy_to_slice_interleaved(&mut interleaved);
        mono.clear();
        mono.extend(
            interleaved
                .chunks_exact(ch)
                .map(|frame| (frame.iter().sum::<f32>() / ch as f32).clamp(-1.0, 1.0)),
        );
        if !on_mono(&mono, rate)? {
            break;
        }
    }
    Ok((rate, channels))
}

/// Decodes `input` into a mono PCM WAV at `output`.
pub fn decode_to_wav(input: &Path, output: &Path) -> Result<AudioInfo, AudioError> {
    let mut out = BufWriter::new(File::create(output)?);
    write_header(&mut out, 0, 16_000)?; // patched at the end
    let mut frames: u64 = 0;
    let decoded = decode_frames(input, &mut |mono, _| {
        for s in mono {
            out.write_all(&((s * i16::MAX as f32) as i16).to_le_bytes())?;
        }
        frames += mono.len() as u64;
        Ok(true)
    });
    let (rate, channels) = match decoded {
        Ok(r) => r,
        Err(e) => {
            drop(out);
            let _ = std::fs::remove_file(output);
            return Err(e);
        }
    };
    if frames == 0 || rate == 0 {
        drop(out);
        let _ = std::fs::remove_file(output);
        return Err(AudioError::Empty);
    }
    let mut file = out.into_inner().map_err(|e| e.into_error())?;
    file.seek(SeekFrom::Start(0))?;
    write_header(&mut file, frames * 2, rate)?;
    file.flush()?;
    Ok(AudioInfo {
        duration_ms: frames * 1000 / u64::from(rate),
        sample_rate: rate,
        channels,
    })
}

// --- voice samples (V6) ------------------------------------------------------------

/// Longest recording read for a voice sample.
pub const MAX_SAMPLE_MS: u64 = 5 * 60 * 1000;
/// Recommended length of a reference recording (PRD V6: 10–30 s).
pub const RECOMMENDED_MS: (u64, u64) = (10_000, 30_000);

/// Mono samples in −1…1 at their own sample rate.
#[derive(Debug, Clone, PartialEq)]
pub struct Mono {
    pub samples: Vec<f32>,
    pub rate: u32,
}

impl Mono {
    pub fn duration_ms(&self) -> u64 {
        if self.rate == 0 {
            return 0;
        }
        self.samples.len() as u64 * 1000 / u64::from(self.rate)
    }

    /// `start_ms..end_ms` (clamped); `end_ms = 0` means the end.
    pub fn slice(&self, start_ms: u64, end_ms: u64) -> Mono {
        let at = |ms: u64| ((ms * u64::from(self.rate) / 1000) as usize).min(self.samples.len());
        let start = at(start_ms);
        let end = if end_ms == 0 {
            self.samples.len()
        } else {
            at(end_ms)
        };
        Mono {
            samples: self.samples[start..end.max(start)].to_vec(),
            rate: self.rate,
        }
    }
}

/// Decodes up to [`MAX_SAMPLE_MS`] of `input` into memory.
pub fn decode_mono(input: &Path) -> Result<Mono, AudioError> {
    let limit = |rate: u32| (MAX_SAMPLE_MS * u64::from(rate) / 1000) as usize;
    let mut samples: Vec<f32> = Vec::new();
    let (rate, _) = decode_frames(input, &mut |mono, rate| {
        samples.extend_from_slice(mono);
        Ok(samples.len() < limit(rate))
    })?;
    let max = limit(rate);
    samples.truncate(max);
    if samples.is_empty() || rate == 0 {
        return Err(AudioError::Empty);
    }
    Ok(Mono { samples, rate })
}

/// Writes mono 16-bit PCM.
pub fn write_wav(path: &Path, audio: &Mono) -> Result<(), AudioError> {
    let tmp = path.with_extension("partial");
    {
        let mut out = BufWriter::new(File::create(&tmp)?);
        write_header(&mut out, audio.samples.len() as u64 * 2, audio.rate)?;
        for s in &audio.samples {
            out.write_all(&((s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16).to_le_bytes())?;
        }
        out.flush()?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Largest absolute value of each of `n` equal parts (waveform drawing).
pub fn peaks(samples: &[f32], n: usize) -> Vec<f32> {
    if samples.is_empty() || n == 0 {
        return Vec::new();
    }
    let n = n.min(samples.len());
    (0..n)
        .map(|i| {
            let a = i * samples.len() / n;
            let b = ((i + 1) * samples.len() / n).max(a + 1);
            samples[a..b].iter().fold(0f32, |m, s| m.max(s.abs()))
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QualityLevel {
    Good,
    Fair,
    Poor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QualityIssue {
    TooShort,
    TooLong,
    Noisy,
    Clipping,
    Quiet,
}

/// Sample-quality indicator of V6: noise, clipping, loudness and length.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SampleQuality {
    pub level: QualityLevel,
    pub issues: Vec<QualityIssue>,
    pub duration_ms: u64,
    /// Peak level, dBFS.
    pub peak_db: f32,
    /// Loudness of speech (90th percentile of 50 ms frames), dBFS.
    pub speech_db: f32,
    /// Background noise (10th percentile of 50 ms frames), dBFS.
    pub noise_db: f32,
    /// Share of samples at full scale.
    pub clipped: f32,
}

fn db(v: f32) -> f32 {
    if v <= 1e-6 { -120.0 } else { 20.0 * v.log10() }
}

/// Rates a reference recording. Thresholds are deliberately simple: clear
/// speech at least 20 dB above the background, no clipping, 10–30 s.
pub fn quality(audio: &Mono) -> SampleQuality {
    let duration_ms = audio.duration_ms();
    let frame = (audio.rate as usize / 20).max(1);
    let mut levels: Vec<f32> = audio
        .samples
        .chunks(frame)
        .filter(|c| c.len() * 2 >= frame)
        .map(|c| (c.iter().map(|s| s * s).sum::<f32>() / c.len() as f32).sqrt())
        .collect();
    levels.sort_by(f32::total_cmp);
    let pct = |p: f32| -> f32 {
        if levels.is_empty() {
            return 0.0;
        }
        levels[((levels.len() - 1) as f32 * p) as usize]
    };
    let (noise, speech) = (pct(0.10), pct(0.90));
    let peak = audio.samples.iter().fold(0f32, |m, s| m.max(s.abs()));
    let clipped = if audio.samples.is_empty() {
        0.0
    } else {
        audio.samples.iter().filter(|s| s.abs() >= 0.99).count() as f32 / audio.samples.len() as f32
    };
    let (noise_db, speech_db) = (db(noise), db(speech));
    let snr = speech_db - noise_db;

    let mut issues = Vec::new();
    let mut level = QualityLevel::Good;
    let mut lower = |to: QualityLevel| {
        if (to as u8) > (level as u8) {
            level = to;
        }
    };
    if duration_ms < RECOMMENDED_MS.0 {
        issues.push(QualityIssue::TooShort);
        lower(if duration_ms < 5_000 {
            QualityLevel::Poor
        } else {
            QualityLevel::Fair
        });
    } else if duration_ms > RECOMMENDED_MS.1 {
        issues.push(QualityIssue::TooLong);
        lower(QualityLevel::Fair);
    }
    if snr < 20.0 {
        issues.push(QualityIssue::Noisy);
        lower(if snr < 10.0 {
            QualityLevel::Poor
        } else {
            QualityLevel::Fair
        });
    }
    if clipped > 0.001 {
        issues.push(QualityIssue::Clipping);
        lower(if clipped > 0.01 {
            QualityLevel::Poor
        } else {
            QualityLevel::Fair
        });
    }
    if speech_db < -35.0 {
        issues.push(QualityIssue::Quiet);
        lower(if speech_db < -45.0 {
            QualityLevel::Poor
        } else {
            QualityLevel::Fair
        });
    }
    SampleQuality {
        level,
        issues,
        duration_ms,
        peak_db: db(peak),
        speech_db,
        noise_db,
        clipped,
    }
}

/// 44-byte RIFF header for mono 16-bit PCM.
fn write_header(w: &mut impl Write, data_bytes: u64, rate: u32) -> std::io::Result<()> {
    let data = u32::try_from(data_bytes).unwrap_or(u32::MAX - 36);
    w.write_all(b"RIFF")?;
    w.write_all(&(36 + data).to_le_bytes())?;
    w.write_all(b"WAVEfmt ")?;
    w.write_all(&16u32.to_le_bytes())?;
    w.write_all(&1u16.to_le_bytes())?; // PCM
    w.write_all(&1u16.to_le_bytes())?; // mono
    w.write_all(&rate.to_le_bytes())?;
    w.write_all(&(rate * 2).to_le_bytes())?;
    w.write_all(&2u16.to_le_bytes())?;
    w.write_all(&16u16.to_le_bytes())?;
    w.write_all(b"data")?;
    w.write_all(&data.to_le_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes a stereo 16-bit WAV with `secs` seconds of a 440 Hz tone.
    pub(crate) fn stereo_wav(path: &Path, secs: u32, rate: u32) {
        let mut f = BufWriter::new(File::create(path).unwrap());
        let frames = secs * rate;
        let data = frames * 4;
        f.write_all(b"RIFF").unwrap();
        f.write_all(&(36 + data).to_le_bytes()).unwrap();
        f.write_all(b"WAVEfmt ").unwrap();
        f.write_all(&16u32.to_le_bytes()).unwrap();
        f.write_all(&1u16.to_le_bytes()).unwrap();
        f.write_all(&2u16.to_le_bytes()).unwrap();
        f.write_all(&rate.to_le_bytes()).unwrap();
        f.write_all(&(rate * 4).to_le_bytes()).unwrap();
        f.write_all(&4u16.to_le_bytes()).unwrap();
        f.write_all(&16u16.to_le_bytes()).unwrap();
        f.write_all(b"data").unwrap();
        f.write_all(&data.to_le_bytes()).unwrap();
        for i in 0..frames {
            let v =
                ((i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 8000.0) as i16;
            f.write_all(&v.to_le_bytes()).unwrap();
            f.write_all(&v.to_le_bytes()).unwrap();
        }
    }

    #[test]
    fn decodes_stereo_wav_to_mono() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in.wav");
        stereo_wav(&input, 2, 44_100);
        let out = dir.path().join("out.wav");
        let info = decode_to_wav(&input, &out).unwrap();
        assert_eq!(info.sample_rate, 44_100);
        assert_eq!(info.channels, 2);
        assert_eq!(info.duration_ms, 2_000);
        let bytes = std::fs::read(&out).unwrap();
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(u16::from_le_bytes([bytes[22], bytes[23]]), 1, "mono");
        assert_eq!(bytes.len(), 44 + 2 * 44_100 * 2);
    }

    fn speech_like(secs: f32, rate: u32, noise: f32, amp: f32) -> Mono {
        // 300 ms bursts of a tone with 200 ms pauses, over a noise floor.
        let n = (secs * rate as f32) as usize;
        let mut seed = 1u32;
        let samples = (0..n)
            .map(|i| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                let rnd = (seed >> 16) as f32 / 32_768.0 - 1.0;
                let t = i as f32 / rate as f32;
                let on = (t % 0.5) < 0.3;
                let tone = if on {
                    (t * 220.0 * std::f32::consts::TAU).sin() * amp
                } else {
                    0.0
                };
                tone + rnd * noise
            })
            .collect();
        Mono { samples, rate }
    }

    #[test]
    fn rates_voice_samples() {
        let good = quality(&speech_like(20.0, 16_000, 0.001, 0.3));
        assert_eq!(good.level, QualityLevel::Good, "{good:?}");
        assert!(good.issues.is_empty());

        let short = quality(&speech_like(4.0, 16_000, 0.001, 0.3));
        assert_eq!(short.level, QualityLevel::Poor);
        assert!(short.issues.contains(&QualityIssue::TooShort));

        let noisy = quality(&speech_like(20.0, 16_000, 0.08, 0.3));
        assert!(noisy.issues.contains(&QualityIssue::Noisy), "{noisy:?}");

        let loud = quality(&speech_like(20.0, 16_000, 0.001, 1.6));
        assert!(loud.issues.contains(&QualityIssue::Clipping), "{loud:?}");
        assert_eq!(loud.level, QualityLevel::Poor);

        let quiet = quality(&speech_like(20.0, 16_000, 0.0001, 0.005));
        assert!(quiet.issues.contains(&QualityIssue::Quiet), "{quiet:?}");
    }

    #[test]
    fn trims_writes_and_draws_samples() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("in.wav");
        stereo_wav(&input, 3, 22_050);
        let mono = decode_mono(&input).unwrap();
        assert_eq!(mono.duration_ms(), 3_000);
        let cut = mono.slice(500, 2_500);
        assert_eq!(cut.duration_ms(), 2_000);
        assert_eq!(mono.slice(2_000, 0).duration_ms(), 1_000);
        assert!(mono.slice(5_000, 6_000).samples.is_empty());
        let out = dir.path().join("cut.wav");
        write_wav(&out, &cut).unwrap();
        let back = decode_mono(&out).unwrap();
        assert_eq!(back.rate, 22_050);
        assert_eq!(back.samples.len(), cut.samples.len());
        let p = peaks(&back.samples, 100);
        assert_eq!(p.len(), 100);
        assert!(p.iter().all(|v| (0.2..0.3).contains(v)), "{:?}", &p[..3]);
    }

    #[test]
    fn rejects_non_audio() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("notes.txt");
        std::fs::write(&input, "not audio at all").unwrap();
        assert!(decode_to_wav(&input, &dir.path().join("o.wav")).is_err());
    }
}
