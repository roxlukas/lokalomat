//! The media modes (transcription, image, speech, songs) on top of the
//! generic [`ModeRunner`]: [`MediaModes`] adds them to a runner and
//! derefs to it, so chat and decision calls work on it as well.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use lokalsi_core::catalog::{Modality, ModelRef};
use lokalsi_core::jobs::Job;
use lokalsi_core::voices::{self, Voices};
use tokio_util::sync::CancellationToken;

use crate::media::{
    ImageRequest, MediaService, MusicRequest, TranscribeRequest, TtsRequest, VoiceRef,
};
use crate::sdcpp::{self, ImageParams};
use lokalsi_core::db::Db;
use lokalsi_engines::modes::{ModeError, ModeRunner, ModelResolver, Progress, has_cloning};
use lokalsi_engines::service::EngineService;

/// Longest text spoken in one job (same as the Workshop).
pub const MAX_SPEECH_CHARS: usize = 20_000;
/// Longest song style description and lyrics (same as the Workshop).
pub const MAX_CAPTION_CHARS: usize = 2_000;
pub const MAX_LYRICS_CHARS: usize = 10_000;

/// Speech settings of one request.
#[derive(Debug, Clone, Default)]
pub struct SpeechOptions {
    pub language: Option<String>,
    pub voice_id: Option<i64>,
    pub model: Option<ModelRef>,
    /// Engine settings as in the Workshop: `speed` (Piper), `exaggeration`,
    /// `cfg_weight`, `temperature` (Chatterbox). Values are clamped to their ranges.
    pub settings: BTreeMap<String, f32>,
}

/// Ranges of the speech settings (the same as the Workshop's).
const SPEECH_SETTINGS: [(&str, f32, f32); 4] = [
    ("speed", 0.5, 2.0),
    ("exaggeration", 0.0, 2.0),
    ("cfg_weight", 0.0, 1.0),
    ("temperature", 0.05, 2.0),
];

/// Image settings beyond the prompt and aspect, as in the Workshop (ADR 0037).
#[derive(Debug, Clone, Default)]
pub struct ImageOptions {
    pub negative_prompt: String,
    /// 1–4; `None` = 1.
    pub count: Option<u32>,
    /// `None` = random.
    pub seed: Option<u64>,
    pub steps: Option<u32>,
    pub cfg_scale: Option<f32>,
    /// Long side in px; `None` = the model's own ([`sdcpp::native_long_side`]).
    pub size: Option<u32>,
}

/// One song: style description, lyrics (empty = instrumental), language of
/// the lyrics (`None` = Polish) and length in seconds (`None` = the model decides).
#[derive(Debug, Clone, Default)]
pub struct SongOptions {
    pub caption: String,
    pub lyrics: String,
    pub language: Option<String>,
    pub duration: Option<f32>,
    pub model: Option<ModelRef>,
    /// `None` = random.
    pub seed: Option<u64>,
}

/// A [`ModeRunner`] with the media engines attached.
pub struct MediaModes {
    modes: Arc<ModeRunner>,
    media: Arc<MediaService>,
}

impl std::ops::Deref for MediaModes {
    type Target = ModeRunner;
    fn deref(&self) -> &ModeRunner {
        &self.modes
    }
}

impl MediaModes {
    pub fn new(modes: Arc<ModeRunner>, media: Arc<MediaService>) -> Arc<Self> {
        Arc::new(MediaModes { modes, media })
    }

    /// A runner on the media service's job queue plus the media modes.
    pub fn with_media(
        db: Arc<Db>,
        media: Arc<MediaService>,
        llm: Arc<EngineService>,
        resolver: Arc<dyn ModelResolver>,
    ) -> Arc<Self> {
        let modes = ModeRunner::new(db, Arc::clone(media.queue()), llm, resolver);
        Self::new(modes, media)
    }

    pub fn modes(&self) -> &Arc<ModeRunner> {
        &self.modes
    }

    pub fn media(&self) -> &Arc<MediaService> {
        &self.media
    }

    // --- transcription -------------------------------------------------------------

    pub async fn transcribe(
        &self,
        input: PathBuf,
        language: Option<String>,
        model: Option<&ModelRef>,
        source: Option<&serde_json::Value>,
        progress: &mut dyn Progress,
        cancel: &CancellationToken,
    ) -> Result<Job, ModeError> {
        if !input.is_file() {
            return Err(ModeError::new("not_found", "audio file"));
        }
        let r = self.modes.resolver().resolve(Modality::Stt, model, false)?;
        let model_path = r
            .main_file()
            .ok_or_else(|| ModeError::new("no_model", "variant without files"))?;
        let req = TranscribeRequest {
            model_id: r.model.id.clone(),
            variant_id: r.variant.id.clone(),
            model_name: r.display_name(),
            model_path,
            memory_estimate_mb: r.variant.memory_estimate_mb,
            input,
            language: language
                .filter(|l| !l.trim().is_empty())
                .unwrap_or_else(|| "auto".into()),
            translate: false,
        };
        let job = self
            .media
            .create_transcription(&req)
            .map_err(|e| ModeError::new("error", e.to_string()))?;
        self.tag(job.id, source);
        progress.job(job.id);
        let media = Arc::clone(&self.media);
        self.wait_job(job.id, media.run_transcription(job.id, req), cancel)
            .await
    }

    // --- images --------------------------------------------------------------------

    pub async fn image(
        &self,
        prompt: &str,
        aspect: Option<&str>,
        model: Option<&ModelRef>,
        source: Option<&serde_json::Value>,
        progress: &mut dyn Progress,
        cancel: &CancellationToken,
    ) -> Result<Job, ModeError> {
        let (job, req) = self.create_image(prompt, aspect, model, source)?;
        progress.job(job.id);
        let media = Arc::clone(&self.media);
        self.wait_job(job.id, media.run_image(job.id, req), cancel)
            .await
    }

    /// [`Self::image`] with Expert settings (automation nodes, ADR 0057).
    #[allow(clippy::too_many_arguments)]
    pub async fn image_with(
        &self,
        prompt: &str,
        aspect: Option<&str>,
        model: Option<&ModelRef>,
        opts: &ImageOptions,
        source: Option<&serde_json::Value>,
        progress: &mut dyn Progress,
        cancel: &CancellationToken,
    ) -> Result<Job, ModeError> {
        let (job, req) = self.create_image_with(prompt, aspect, model, opts, source)?;
        progress.job(job.id);
        let media = Arc::clone(&self.media);
        self.wait_job(job.id, media.run_image(job.id, req), cancel)
            .await
    }

    /// Creates an image job and returns it with its request; run it with
    /// [`MediaService::run_image`] (the phone starts it and polls the job).
    pub fn create_image(
        &self,
        prompt: &str,
        aspect: Option<&str>,
        model: Option<&ModelRef>,
        source: Option<&serde_json::Value>,
    ) -> Result<(Job, ImageRequest), ModeError> {
        self.create_image_with(prompt, aspect, model, &ImageOptions::default(), source)
    }

    /// [`Self::create_image`] with the Workshop's settings (the phone, ADR 0037).
    pub fn create_image_with(
        &self,
        prompt: &str,
        aspect: Option<&str>,
        model: Option<&ModelRef>,
        opts: &ImageOptions,
        source: Option<&serde_json::Value>,
    ) -> Result<(Job, ImageRequest), ModeError> {
        let prompt = prompt.trim();
        if prompt.is_empty() {
            return Err(ModeError::new("empty", "empty prompt"));
        }
        let r = self
            .modes
            .resolver()
            .resolve(Modality::Image, model, false)?;
        let aspect = aspect.unwrap_or("1:1").to_owned();
        let long_side = opts
            .size
            .unwrap_or_else(|| sdcpp::native_long_side(&r.model.id));
        let (width, height) = sdcpp::size_for(&aspect, long_side);
        let req = ImageRequest {
            model_id: r.model.id.clone(),
            variant_id: r.variant.id.clone(),
            model_name: r.display_name(),
            license: r.model.license.name.clone(),
            memory_estimate_mb: r.variant.memory_estimate_mb,
            files: r.files,
            params: ImageParams {
                prompt: prompt.to_owned(),
                negative_prompt: opts.negative_prompt.trim().to_owned(),
                width,
                height,
                seed: opts.seed.unwrap_or_else(random_seed),
                count: opts.count.unwrap_or(1).clamp(1, 4),
                steps: opts.steps.map(|s| s.clamp(1, 150)),
                cfg_scale: opts
                    .cfg_scale
                    .filter(|c| c.is_finite())
                    .map(|c| c.clamp(0.0, 30.0)),
                sd: sdcpp::SdOptions::default(),
            },
            aspect,
        };
        let job = self
            .media
            .create_image(&req)
            .map_err(|e| ModeError::new("error", e.to_string()))?;
        self.tag(job.id, source);
        Ok((job, req))
    }

    // --- songs (ADR 0022) -------------------------------------------------------------

    /// Creates a song job and returns it with its request; run it with
    /// [`MediaService::run_music`]. Same limits as the Workshop.
    pub fn create_music(
        &self,
        song: &SongOptions,
        source: Option<&serde_json::Value>,
    ) -> Result<(Job, MusicRequest), ModeError> {
        let caption = song.caption.trim();
        let lyrics = song.lyrics.trim();
        if caption.is_empty() && lyrics.is_empty() {
            return Err(ModeError::new("empty", "empty description"));
        }
        if caption.chars().count() > MAX_CAPTION_CHARS {
            return Err(ModeError::new(
                "text_too_long",
                MAX_CAPTION_CHARS.to_string(),
            ));
        }
        if lyrics.chars().count() > MAX_LYRICS_CHARS {
            return Err(ModeError::new(
                "text_too_long",
                MAX_LYRICS_CHARS.to_string(),
            ));
        }
        let r = self
            .resolver()
            .resolve(Modality::Music, song.model.as_ref(), false)?;
        let mut params = BTreeMap::new();
        if let Some(d) = song.duration.filter(|d| d.is_finite() && *d > 0.0) {
            params.insert("duration".to_owned(), d.clamp(10.0, 600.0));
        }
        if let Some(s) = song.seed {
            // Settings travel as f32: keep the seed exact (below 2^24), as the Workshop does.
            params.insert("seed".to_owned(), (s % (1 << 24)) as f32);
        }
        let req = MusicRequest {
            model_id: r.model.id.clone(),
            variant_id: r.variant.id.clone(),
            model_name: r.display_name(),
            license: r.model.license.name.clone(),
            engine: r.model.engine.clone(),
            memory_estimate_mb: r.variant.memory_estimate_mb,
            files: r.files,
            caption: caption.to_owned(),
            lyrics: lyrics.to_owned(),
            language: song
                .language
                .clone()
                .filter(|l| !l.trim().is_empty())
                .unwrap_or_else(|| "pl".into()),
            params,
        };
        let job = self
            .media
            .create_music(&req)
            .map_err(|e| ModeError::new("error", e.to_string()))?;
        self.tag(job.id, source);
        Ok((job, req))
    }

    /// Makes a song and waits for it (the local server, ADR 0033).
    pub async fn music(
        &self,
        song: &SongOptions,
        source: Option<&serde_json::Value>,
        progress: &mut dyn Progress,
        cancel: &CancellationToken,
    ) -> Result<Job, ModeError> {
        let (job, req) = self.create_music(song, source)?;
        progress.job(job.id);
        let media = Arc::clone(&self.media);
        self.wait_job(job.id, media.run_music(job.id, req), cancel)
            .await
    }

    // --- speech --------------------------------------------------------------------

    pub async fn speak(
        &self,
        text: &str,
        opts: &SpeechOptions,
        source: Option<&serde_json::Value>,
        progress: &mut dyn Progress,
        cancel: &CancellationToken,
    ) -> Result<Job, ModeError> {
        let (job, req) = self.create_speech(text, opts, source)?;
        progress.job(job.id);
        let media = Arc::clone(&self.media);
        self.wait_job(job.id, media.run_tts(job.id, req), cancel)
            .await
    }

    /// Creates a speech job and returns it with its request; run it with
    /// [`MediaService::run_tts`] (the phone's speech job, ADR 0037).
    pub fn create_speech(
        &self,
        text: &str,
        opts: &SpeechOptions,
        source: Option<&serde_json::Value>,
    ) -> Result<(Job, TtsRequest), ModeError> {
        let text = text.trim();
        if text.is_empty() {
            return Err(ModeError::new("empty", "empty text"));
        }
        if text.chars().count() > MAX_SPEECH_CHARS {
            return Err(ModeError::new(
                "text_too_long",
                MAX_SPEECH_CHARS.to_string(),
            ));
        }
        let voice = match opts.voice_id {
            Some(id) => Some(
                Voices::new(self.modes.db())
                    .get(id)
                    .map_err(|e| ModeError::new("error", e.to_string()))?
                    .ok_or_else(|| ModeError::new("not_found", "voice"))?,
            ),
            None => None,
        };
        let r = self
            .resolver()
            .resolve(Modality::Tts, opts.model.as_ref(), voice.is_some())?;
        if voice.is_some() && !has_cloning(&r.model) {
            return Err(ModeError::new("voice_unsupported", r.model.name.clone()));
        }
        let language = opts
            .language
            .clone()
            .filter(|l| !l.trim().is_empty() && l != "auto")
            .or_else(|| voice.as_ref().map(|v| v.language.clone()))
            .unwrap_or_else(|| "pl".into());
        let data = self.media.data_dir();
        let req = TtsRequest {
            model_id: r.model.id.clone(),
            variant_id: r.variant.id.clone(),
            model_name: r.display_name(),
            license: r.model.license.name.clone(),
            engine: r.model.engine.clone(),
            memory_estimate_mb: r.variant.memory_estimate_mb,
            files: r.files,
            text: text.to_owned(),
            language,
            voice: voice.map(|v| VoiceRef {
                id: v.id,
                sample: voices::sample_path(&data, &v),
                name: v.name,
            }),
            params: SPEECH_SETTINGS
                .iter()
                .filter_map(|(key, lo, hi)| {
                    let v = opts.settings.get(*key).copied().filter(|v| v.is_finite())?;
                    Some(((*key).to_owned(), v.clamp(*lo, *hi)))
                })
                .collect(),
        };
        let job = self
            .media
            .create_tts(&req)
            .map_err(|e| ModeError::new("error", e.to_string()))?;
        self.tag(job.id, source);
        Ok((job, req))
    }
}

fn random_seed() -> u64 {
    let mut b = [0u8; 4];
    if getrandom::fill(&mut b).is_err() {
        return lokalsi_core::db::now_secs().unsigned_abs() & 0xffff_ffff;
    }
    u64::from(u32::from_le_bytes(b))
}
