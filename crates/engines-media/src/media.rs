//! Transcription, image, speech and song jobs (Workshop modes Transkrypcja /
//! Obraz from M3, Głos from M4, Muzyka from M5d).
//!
//! A job: wait for its engine (one job per engine at a time) → install the
//! engine if missing (plug and play) → prepare inputs → lease GPU memory from
//! the scheduler → run the engine process → store results. Cancelling kills
//! the process; a crash fails only that job.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use lokalsi_core::db::Db;
use lokalsi_core::jobs::{Job, JobKind, JobStatus, Jobs, NewJob};
use lokalsi_core::transcript;
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::audio;
use crate::python::{PyEnv, PythonEngine, SynthRequest, SynthUpdate};
use crate::sdcpp::{self, ImageParams, ProgressTracker};
use crate::whisper::{self, WhisperParams};
use lokalsi_engines::cli::{self, CliJob, JobDir};
use lokalsi_engines::install;
use lokalsi_engines::scheduler::Scheduler;
use lokalsi_engines::service::{EngineError, EngineService, error_codes};

pub use lokalsi_engines::queue::{
    DecisionRequest, JobQueue, JobResult, MediaEvents, is_inside, output_files, year_month,
};
use lokalsi_engines::queue::{cli_err, io_err, wait_turn};
pub use lokalsi_engines::service::job_errors;

#[derive(Debug, Clone)]
pub struct TranscribeRequest {
    pub model_id: String,
    pub variant_id: String,
    pub model_name: String,
    pub model_path: PathBuf,
    pub memory_estimate_mb: u64,
    pub input: PathBuf,
    pub language: String,
    pub translate: bool,
}

#[derive(Debug, Clone)]
pub struct ImageRequest {
    pub model_id: String,
    pub variant_id: String,
    pub model_name: String,
    pub license: String,
    /// `(role, path)` of every file of the variant.
    pub files: Vec<(String, PathBuf)>,
    pub memory_estimate_mb: u64,
    pub params: ImageParams,
    pub aspect: String,
}

/// A voice from the library (V6) used for cloning.
#[derive(Debug, Clone)]
pub struct VoiceRef {
    pub id: i64,
    pub name: String,
    pub sample: PathBuf,
}

#[derive(Debug, Clone)]
pub struct TtsRequest {
    pub model_id: String,
    pub variant_id: String,
    pub model_name: String,
    pub license: String,
    /// Catalog engine (`piper`, `chatterbox`).
    pub engine: String,
    pub files: Vec<(String, PathBuf)>,
    pub memory_estimate_mb: u64,
    pub text: String,
    pub language: String,
    pub voice: Option<VoiceRef>,
    pub params: BTreeMap<String, f32>,
}

/// One song (ADR 0022): style description, lyrics (empty = instrumental),
/// length and seed in `params` (`duration`, `seed`, `bpm`).
#[derive(Debug, Clone)]
pub struct MusicRequest {
    pub model_id: String,
    pub variant_id: String,
    pub model_name: String,
    pub license: String,
    pub engine: String,
    pub files: Vec<(String, PathBuf)>,
    pub memory_estimate_mb: u64,
    pub caption: String,
    pub lyrics: String,
    pub language: String,
    pub params: BTreeMap<String, f32>,
}

/// Image, speech, transcription and song jobs. The generic job queue
/// (bookkeeping, cancelling, decisions) lives in [`JobQueue`] and is reached
/// through `Deref`.
pub struct MediaService {
    queue: Arc<JobQueue>,
    stt: Arc<EngineService>,
    image: Arc<EngineService>,
    tts: Arc<PythonEngine>,
    stt_lock: tokio::sync::Mutex<()>,
    pub(crate) image_lock: tokio::sync::Mutex<()>,
    tts_lock: tokio::sync::Mutex<()>,
    music_lock: tokio::sync::Mutex<()>,
}

impl std::ops::Deref for MediaService {
    type Target = JobQueue;
    fn deref(&self) -> &JobQueue {
        &self.queue
    }
}

impl MediaService {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        db: Arc<Db>,
        stt: Arc<EngineService>,
        image: Arc<EngineService>,
        tts: Arc<PythonEngine>,
        scheduler: Arc<Scheduler>,
        events: Arc<dyn MediaEvents>,
        data_dir: PathBuf,
        logs_dir: PathBuf,
    ) -> Arc<Self> {
        Self::with_queue(
            JobQueue::new(db, scheduler, events, data_dir, logs_dir),
            stt,
            image,
            tts,
        )
    }

    /// Media jobs on a job queue the app already has (decisions run on it too).
    pub fn with_queue(
        queue: Arc<JobQueue>,
        stt: Arc<EngineService>,
        image: Arc<EngineService>,
        tts: Arc<PythonEngine>,
    ) -> Arc<Self> {
        Arc::new(MediaService {
            queue,
            stt,
            image,
            tts,
            stt_lock: tokio::sync::Mutex::new(()),
            image_lock: tokio::sync::Mutex::new(()),
            tts_lock: tokio::sync::Mutex::new(()),
            music_lock: tokio::sync::Mutex::new(()),
        })
    }

    /// The generic job queue (decisions run on it too).
    pub fn queue(&self) -> &Arc<JobQueue> {
        &self.queue
    }

    /// Runs a decision job in `decider` (the second llama.cpp slot).
    pub async fn run_decision(
        self: Arc<Self>,
        job_id: i64,
        decider: Arc<EngineService>,
        req: DecisionRequest,
    ) {
        Arc::clone(&self.queue)
            .run_decision(job_id, decider, req)
            .await
    }

    pub fn stt_engine(&self) -> &Arc<EngineService> {
        &self.stt
    }

    pub fn image_engine(&self) -> &Arc<EngineService> {
        &self.image
    }

    pub fn tts_engine(&self) -> &Arc<PythonEngine> {
        &self.tts
    }

    // --- transcription ----------------------------------------------------------------

    pub fn create_transcription(
        &self,
        req: &TranscribeRequest,
    ) -> Result<Job, lokalsi_core::db::DbError> {
        let file_name = req
            .input
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let job = Jobs::new(&self.db).create(
            JobKind::Stt,
            &NewJob {
                model_id: Some(&req.model_id),
                variant_id: Some(&req.variant_id),
                model_name: &req.model_name,
                engine: &self.stt.manifest().id,
                params: json!({ "language": req.language, "translate": req.translate }),
                inputs: json!({ "file_name": file_name }),
                text: "",
            },
        )?;
        tracing::info!(job_id = job.id, model = %req.model_id, "transcription job created");
        Ok(job)
    }

    pub async fn run_transcription(self: Arc<Self>, job_id: i64, req: TranscribeRequest) {
        let cancel = self.register(job_id);
        let started = Instant::now();
        let result = self.transcribe(job_id, &req, &cancel).await;
        self.finish(job_id, result, &cancel, started);
    }

    async fn transcribe(
        &self,
        job_id: i64,
        req: &TranscribeRequest,
        cancel: &CancellationToken,
    ) -> JobResult {
        let _turn = wait_turn(&self.stt_lock, cancel).await?;
        self.ensure_engine(job_id, &self.stt, cancel).await?;
        let installed = self
            .stt
            .installed()
            .ok()
            .flatten()
            .ok_or((job_errors::ENGINE_MISSING, String::new()))?;
        let binary = install::find_binary(&installed.dir, &self.stt.manifest().launch.cmd)
            .ok_or((job_errors::ENGINE_MISSING, "whisper-cli not found".into()))?;
        if !req.model_path.is_file() {
            return Err((
                job_errors::MODEL_FILES,
                req.model_path.display().to_string(),
            ));
        }

        // Inputs: keep a copy of the recording with the result (player, gallery).
        let outputs = self.outputs_dir().map_err(io_err)?;
        let ext = req
            .input
            .extension()
            .and_then(|e| e.to_str())
            .filter(|e| e.len() <= 5 && e.chars().all(|c| c.is_ascii_alphanumeric()))
            .unwrap_or("audio")
            .to_ascii_lowercase();
        let audio_copy = outputs.join(format!("audio-{job_id}.{ext}"));
        let (src, dst) = (req.input.clone(), audio_copy.clone());
        tokio::task::spawn_blocking(move || std::fs::copy(src, dst))
            .await
            .map_err(|e| (job_errors::ENGINE_ERROR, e.to_string()))?
            .map_err(io_err)?;

        let work = JobDir::create(&self.data_dir().join("tmp"), job_id).map_err(io_err)?;
        let wav = work.0.join(whisper::INPUT_WAV);
        let input = req.input.clone();
        let info = tokio::task::spawn_blocking(move || audio::decode_to_wav(&input, &wav))
            .await
            .map_err(|e| (job_errors::ENGINE_ERROR, e.to_string()))?
            .map_err(|e| (job_errors::AUDIO_UNSUPPORTED, e.to_string()))?;
        if cancel.is_cancelled() {
            return Err((error_codes::INTERRUPTED, "cancelled".into()));
        }
        tracing::info!(
            job_id,
            duration_ms = info.duration_ms,
            sample_rate = info.sample_rate,
            "audio decoded"
        );

        // CPU builds take no GPU memory, so they run next to anything.
        let gpu_mb = if installed.backend == "cpu" {
            0
        } else {
            req.memory_estimate_mb
        };
        self.update(job_id, JobStatus::LoadingModel, None);
        let _lease = self
            .scheduler
            .acquire(
                job_id,
                &self.stt.manifest().id,
                &req.model_name,
                gpu_mb,
                cancel,
            )
            .await
            .ok_or((error_codes::INTERRUPTED, "cancelled".into()))?;

        self.update(job_id, JobStatus::Running, None);
        let threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .min(8);
        let params = WhisperParams {
            language: req.language.clone(),
            threads,
            translate: req.translate,
        };
        let log = self.logs_dir.join("engine-whisper-cpp.log");
        let mut job = CliJob::new(
            &binary,
            whisper::args(&req.model_path, &params),
            &work.0,
            &log,
        );
        job.hide_line = whisper::is_content_line;
        let mut report = self.progress_reporter(job_id);
        cli::run(&job, cancel, &mut |line| {
            if let Some(p) = whisper::parse_progress(line) {
                report(p * 0.98);
            }
        })
        .await
        .map_err(cli_err)?;

        let bytes = std::fs::read(work.0.join(format!("{}.json", whisper::OUTPUT_BASE)))
            .map_err(|e| (job_errors::NO_RESULT, e.to_string()))?;
        let result = whisper::parse_json(&bytes).map_err(|e| (job_errors::NO_RESULT, e))?;
        let text = transcript::plain_text(&result.segments);
        tracing::info!(job_id, segments = result.segments.len(), language = ?result.language, "transcription finished");
        tracing::debug!(text = %lokalsi_core::logging::loggable_content(&text), "transcript");
        let outputs = json!({
            "segments": result.segments,
            "language": result.language,
            "audio": audio_copy,
            "audio_duration_ms": info.duration_ms,
        });
        Jobs::new(&self.db)
            .save_outputs(job_id, &outputs, Some(&text), None)
            .map_err(|e| (job_errors::ENGINE_ERROR, e.to_string()))?;
        Ok(())
    }

    // --- images -----------------------------------------------------------------------

    pub fn create_image(&self, req: &ImageRequest) -> Result<Job, lokalsi_core::db::DbError> {
        let p = &req.params;
        let job = Jobs::new(&self.db).create(
            JobKind::Image,
            &NewJob {
                model_id: Some(&req.model_id),
                variant_id: Some(&req.variant_id),
                model_name: &req.model_name,
                engine: &self.image.manifest().id,
                params: json!({
                    "prompt": p.prompt,
                    "negative_prompt": p.negative_prompt,
                    "width": p.width,
                    "height": p.height,
                    "seed": p.seed,
                    "count": p.count,
                    "steps": p.steps.unwrap_or(sdcpp::defaults_for(&req.model_id).steps),
                    "cfg_scale": p.cfg_scale.unwrap_or(sdcpp::defaults_for(&req.model_id).cfg_scale),
                    "aspect": req.aspect,
                    "sd": (!p.sd.is_empty()).then_some(&p.sd),
                }),
                inputs: json!({}),
                text: &p.prompt,
            },
        )?;
        tracing::info!(job_id = job.id, model = %req.model_id, width = p.width, height = p.height, count = p.count, "image job created");
        tracing::debug!(prompt = %lokalsi_core::logging::loggable_content(&p.prompt), "image prompt");
        Ok(job)
    }

    pub async fn run_image(self: Arc<Self>, job_id: i64, req: ImageRequest) {
        let cancel = self.register(job_id);
        let started = Instant::now();
        let result = self.generate(job_id, &req, &cancel).await;
        self.finish(job_id, result, &cancel, started);
    }

    async fn generate(
        &self,
        job_id: i64,
        req: &ImageRequest,
        cancel: &CancellationToken,
    ) -> JobResult {
        let _turn = wait_turn(&self.image_lock, cancel).await?;
        self.ensure_engine(job_id, &self.image, cancel).await?;
        let installed = self
            .image
            .installed()
            .ok()
            .flatten()
            .ok_or((job_errors::ENGINE_MISSING, String::new()))?;
        let binary = install::find_binary(&installed.dir, &self.image.manifest().launch.cmd)
            .ok_or((job_errors::ENGINE_MISSING, "sd-cli not found".into()))?;
        if let Some((_, missing)) = req.files.iter().find(|(_, p)| !p.is_file()) {
            return Err((job_errors::MODEL_FILES, missing.display().to_string()));
        }

        self.update(job_id, JobStatus::LoadingModel, None);
        let gpu_mb = if installed.backend == "cpu" {
            0
        } else {
            req.memory_estimate_mb
        };
        let lease = self
            .scheduler
            .acquire(
                job_id,
                &self.image.manifest().id,
                &req.model_name,
                gpu_mb,
                cancel,
            )
            .await
            .ok_or((error_codes::INTERRUPTED, "cancelled".into()))?;
        let tight = lease.placement.tight;

        self.update(job_id, JobStatus::Running, None);
        let work = JobDir::create(&self.data_dir().join("tmp"), job_id).map_err(io_err)?;
        let pattern = sdcpp::output_pattern(&work.0, job_id);
        let args = sdcpp::args(&req.model_id, &req.files, &req.params, &pattern, tight);
        let log = self.logs_dir.join("engine-sd-cpp.log");
        let mut job = CliJob::new(&binary, args, &work.0, &log);
        job.hide = vec![
            req.params.prompt.clone(),
            req.params.negative_prompt.clone(),
        ];
        let mut tracker = ProgressTracker::new(req.params.count);
        let mut report = self.progress_reporter(job_id);
        let run = cli::run(&job, cancel, &mut |line| {
            if let Some(step) = sdcpp::parse_step(line) {
                report(tracker.update(step));
            }
        })
        .await;
        drop(lease);
        run.map_err(cli_err)?;

        // Collect `img-<id>-<n>.png`, add our metadata, move into outputs.
        let mut produced: Vec<(u32, PathBuf)> = std::fs::read_dir(&work.0)
            .map_err(io_err)?
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                let idx = name
                    .strip_prefix(&format!("img-{job_id}-"))?
                    .strip_suffix(".png")?
                    .parse()
                    .ok()?;
                Some((idx, e.path()))
            })
            .collect();
        produced.sort();
        if produced.is_empty() {
            return Err((job_errors::NO_RESULT, "no image written".into()));
        }
        let outputs = self.outputs_dir().map_err(io_err)?;
        let version = env!("CARGO_PKG_VERSION");
        let mut files = Vec::new();
        let mut seeds = Vec::new();
        for (n, (idx, path)) in produced.iter().enumerate() {
            let seed = req.params.seed.wrapping_add(u64::from(*idx));
            let png = std::fs::read(path).map_err(io_err)?;
            let tagged = sdcpp::add_png_text(
                &png,
                &[
                    ("Software", &format!("Lubito AI Studio {version}")),
                    ("Model", &req.model_name),
                    ("License", &req.license),
                    ("Seed", &seed.to_string()),
                    ("Source", "Generated locally with AI"),
                ],
            )
            .unwrap_or(png);
            let dest = outputs.join(format!("img-{job_id}-{}.png", n + 1));
            std::fs::write(&dest, tagged).map_err(io_err)?;
            files.push(dest);
            seeds.push(seed);
        }
        tracing::info!(job_id, images = files.len(), tight, "images saved");
        let outputs = json!({
            "files": files,
            "seeds": seeds,
            "width": req.params.width,
            "height": req.params.height,
            "offload": req.params.sd.offload(tight),
        });
        Jobs::new(&self.db)
            .save_outputs(job_id, &outputs, None, None)
            .map_err(|e| (job_errors::ENGINE_ERROR, e.to_string()))?;
        Ok(())
    }

    // --- speech -------------------------------------------------------------------------

    pub fn create_tts(&self, req: &TtsRequest) -> Result<Job, lokalsi_core::db::DbError> {
        let job = Jobs::new(&self.db).create(
            JobKind::Tts,
            &NewJob {
                model_id: Some(&req.model_id),
                variant_id: Some(&req.variant_id),
                model_name: &req.model_name,
                engine: &req.engine,
                params: json!({
                    "language": req.language,
                    "voice_id": req.voice.as_ref().map(|v| v.id),
                    "voice_name": req.voice.as_ref().map(|v| v.name.clone()),
                    "settings": req.params,
                }),
                inputs: json!({ "chars": req.text.chars().count() }),
                text: &req.text,
            },
        )?;
        tracing::info!(job_id = job.id, model = %req.model_id, chars = req.text.chars().count(), cloned = req.voice.is_some(), "speech job created");
        tracing::debug!(text = %lokalsi_core::logging::loggable_content(&req.text), "speech text");
        Ok(job)
    }

    pub async fn run_tts(self: Arc<Self>, job_id: i64, req: TtsRequest) {
        let cancel = self.register(job_id);
        let started = Instant::now();
        let result = self.speak(job_id, &req, &cancel).await;
        self.finish(job_id, result, &cancel, started);
    }

    async fn speak(&self, job_id: i64, req: &TtsRequest, cancel: &CancellationToken) -> JobResult {
        let env = PyEnv::from_engine(&req.engine)
            .ok_or((job_errors::ENGINE_UNAVAILABLE, req.engine.clone()))?;
        if req.voice.is_some() && !env.uses_torch() {
            return Err((job_errors::VOICE_UNSUPPORTED, req.model_id.clone()));
        }
        if let Some(v) = &req.voice
            && !v.sample.is_file()
        {
            return Err((job_errors::VOICE_MISSING, v.name.clone()));
        }
        let _turn = wait_turn(&self.tts_lock, cancel).await?;
        if !self.tts.is_current(env) {
            self.update(job_id, JobStatus::Preparing, None);
            let installed = tokio::select! {
                r = self.tts.ensure_installed(env) => r,
                _ = cancel.cancelled() => {
                    self.tts.cancel_install(env);
                    return Err((error_codes::INTERRUPTED, "cancelled".into()));
                }
            };
            match installed {
                Ok(()) => {}
                Err(EngineError::NoBuild(name)) => {
                    return Err((job_errors::ENGINE_UNAVAILABLE, name));
                }
                Err(e) => return Err((job_errors::ENGINE_INSTALL, e.to_string())),
            }
        }
        if let Some((_, missing)) = req.files.iter().find(|(_, p)| !p.is_file()) {
            return Err((job_errors::MODEL_FILES, missing.display().to_string()));
        }
        let backend = self
            .tts
            .installed(env)
            .map(|i| i.backend)
            .unwrap_or_else(|| "cpu".into());
        let gpu_mb = if backend == "cpu" {
            0
        } else {
            req.memory_estimate_mb
        };

        self.update(job_id, JobStatus::LoadingModel, None);
        let outputs = self.outputs_dir().map_err(io_err)?;
        let wav = outputs.join(format!("tts-{job_id}.wav"));
        let mp3 = outputs.join(format!("tts-{job_id}.mp3"));
        let version = env!("CARGO_PKG_VERSION");
        let mut comment = format!(
            "Generated locally with AI. Model: {} ({})",
            req.model_name, req.license
        );
        if req.voice.is_some() {
            comment.push_str(". Cloned voice, consent recorded");
        }
        let synth = SynthRequest {
            model_key: format!("{}/{}", req.model_id, req.variant_id),
            files: req.files.iter().cloned().collect(),
            text: req.text.clone(),
            language: req.language.clone(),
            caption: String::new(),
            voice: req.voice.as_ref().map(|v| v.sample.clone()),
            output_wav: wav.clone(),
            output_mp3: Some(mp3.clone()),
            software: format!("Lubito AI Studio {version}"),
            comment,
            params: req.params.clone(),
        };
        let mut report = self.progress_reporter(job_id);
        let mut running = false;
        let result = self
            .tts
            .synthesize(env, &synth, &req.model_name, gpu_mb, cancel, &mut |u| {
                if let SynthUpdate::Progress(p) = u {
                    if !running {
                        running = true;
                        self.update(job_id, JobStatus::Running, None);
                    }
                    report(p);
                }
            })
            .await
            .inspect_err(|_| {
                let _ = std::fs::remove_file(&wav);
                let _ = std::fs::remove_file(&mp3);
            })?;
        tracing::info!(
            job_id,
            duration_ms = result.duration_ms,
            elapsed_ms = result.elapsed_ms,
            device = %result.device,
            "speech saved"
        );
        let mut files = vec![wav];
        if mp3.is_file() {
            files.push(mp3);
        }
        let outputs = json!({
            "files": files,
            "duration_ms": result.duration_ms,
            "sample_rate": result.sample_rate,
            "device": result.device,
            "voice_name": req.voice.as_ref().map(|v| v.name.clone()),
        });
        Jobs::new(&self.db)
            .save_outputs(job_id, &outputs, None, None)
            .map_err(|e| (job_errors::ENGINE_ERROR, e.to_string()))?;
        Ok(())
    }

    // --- songs ---------------------------------------------------------------------------

    pub fn create_music(&self, req: &MusicRequest) -> Result<Job, lokalsi_core::db::DbError> {
        let job = Jobs::new(&self.db).create(
            JobKind::Music,
            &NewJob {
                model_id: Some(&req.model_id),
                variant_id: Some(&req.variant_id),
                model_name: &req.model_name,
                engine: &req.engine,
                params: json!({
                    "caption": req.caption,
                    "language": req.language,
                    "instrumental": req.lyrics.trim().is_empty(),
                    "settings": req.params,
                }),
                inputs: json!({ "chars": req.lyrics.chars().count() }),
                text: &req.lyrics,
            },
        )?;
        tracing::info!(job_id = job.id, model = %req.model_id, caption_chars = req.caption.chars().count(), lyrics_chars = req.lyrics.chars().count(), "song job created");
        tracing::debug!(caption = %lokalsi_core::logging::loggable_content(&req.caption), lyrics = %lokalsi_core::logging::loggable_content(&req.lyrics), "song request");
        Ok(job)
    }

    pub async fn run_music(self: Arc<Self>, job_id: i64, req: MusicRequest) {
        let cancel = self.register(job_id);
        let started = Instant::now();
        let result = self.compose(job_id, &req, &cancel).await;
        self.finish(job_id, result, &cancel, started);
    }

    async fn compose(
        &self,
        job_id: i64,
        req: &MusicRequest,
        cancel: &CancellationToken,
    ) -> JobResult {
        let env = PyEnv::from_engine(&req.engine)
            .filter(|e| e.is_music())
            .ok_or((job_errors::ENGINE_UNAVAILABLE, req.engine.clone()))?;
        let _turn = wait_turn(&self.music_lock, cancel).await?;
        if !self.tts.is_current(env) {
            self.update(job_id, JobStatus::Preparing, None);
            let installed = tokio::select! {
                r = self.tts.ensure_installed(env) => r,
                _ = cancel.cancelled() => {
                    self.tts.cancel_install(env);
                    return Err((error_codes::INTERRUPTED, "cancelled".into()));
                }
            };
            match installed {
                Ok(()) => {}
                Err(EngineError::NoBuild(name)) => {
                    return Err((job_errors::ENGINE_UNAVAILABLE, name));
                }
                Err(e) => return Err((job_errors::ENGINE_INSTALL, e.to_string())),
            }
        }
        if let Some((_, missing)) = req.files.iter().find(|(_, p)| !p.is_file()) {
            return Err((job_errors::MODEL_FILES, missing.display().to_string()));
        }
        let backend = self
            .tts
            .installed(env)
            .map(|i| i.backend)
            .unwrap_or_else(|| "cpu".into());
        let gpu_mb = if backend == "cpu" {
            0
        } else {
            req.memory_estimate_mb
        };

        self.update(job_id, JobStatus::LoadingModel, None);
        let outputs = self.outputs_dir().map_err(io_err)?;
        let wav = outputs.join(format!("music-{job_id}.wav"));
        let mp3 = outputs.join(format!("music-{job_id}.mp3"));
        let version = env!("CARGO_PKG_VERSION");
        let synth = SynthRequest {
            model_key: format!("{}/{}", req.model_id, req.variant_id),
            files: req.files.iter().cloned().collect(),
            text: req.lyrics.clone(),
            language: req.language.clone(),
            caption: req.caption.clone(),
            voice: None,
            output_wav: wav.clone(),
            output_mp3: Some(mp3.clone()),
            software: format!("Lubito AI Studio {version}"),
            comment: format!(
                "Generated locally with AI. Model: {} ({})",
                req.model_name, req.license
            ),
            params: req.params.clone(),
        };
        let mut report = self.progress_reporter(job_id);
        let mut running = false;
        let result = self
            .tts
            .synthesize(env, &synth, &req.model_name, gpu_mb, cancel, &mut |u| {
                if let SynthUpdate::Progress(p) = u {
                    if !running {
                        running = true;
                        self.update(job_id, JobStatus::Running, None);
                    }
                    report(p);
                }
            })
            .await
            .inspect_err(|_| {
                let _ = std::fs::remove_file(&wav);
                let _ = std::fs::remove_file(&mp3);
            })?;
        tracing::info!(
            job_id,
            duration_ms = result.duration_ms,
            elapsed_ms = result.elapsed_ms,
            device = %result.device,
            "song saved"
        );
        let mut files = vec![wav];
        if mp3.is_file() {
            files.push(mp3);
        }
        let outputs = json!({
            "files": files,
            "duration_ms": result.duration_ms,
            "sample_rate": result.sample_rate,
            "device": result.device,
        });
        Jobs::new(&self.db)
            .save_outputs(job_id, &outputs, None, None)
            .map_err(|e| (job_errors::ENGINE_ERROR, e.to_string()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lokalsi_engines::manifest::EngineManifest;
    use lokalsi_engines::service::EngineEvents;
    use std::path::Path;
    use std::time::Duration;

    struct NoEvents;
    impl EngineEvents for NoEvents {}
    impl MediaEvents for NoEvents {}

    fn service(dir: &Path, platform: &str) -> Arc<MediaService> {
        let db = Arc::new(Db::open(&dir.join("app.db")).unwrap());
        let mk = |m: EngineManifest| {
            EngineService::new(
                m,
                db.clone(),
                reqwest::Client::new(),
                platform.into(),
                dir.join("engines"),
                &dir.join("logs"),
                Arc::new(NoEvents),
            )
        };
        MediaService::new(
            db.clone(),
            mk(EngineManifest::whisper_cpp()),
            mk(EngineManifest::sd_cpp()),
            PythonEngine::new(
                db.clone(),
                reqwest::Client::new(),
                platform.into(),
                dir.join("engines"),
                &dir.join("logs"),
                Arc::new(NoEvents),
            ),
            Scheduler::new(),
            Arc::new(NoEvents),
            dir.to_path_buf(),
            dir.join("logs"),
        )
    }

    #[test]
    fn folder_names() {
        assert_eq!(year_month(0), "1970-01");
        assert_eq!(year_month(1_794_400_000), "2026-11");
        assert_eq!(year_month(1_709_251_199), "2024-02");
    }

    #[tokio::test]
    async fn unavailable_engine_fails_the_job_with_a_clear_code() {
        let dir = tempfile::tempdir().unwrap();
        // No whisper.cpp build exists for macOS (ADR 0015).
        let s = service(dir.path(), "macos-arm64");
        let req = TranscribeRequest {
            model_id: "whisper-tiny".into(),
            variant_id: "q8_0".into(),
            model_name: "Whisper tiny".into(),
            model_path: dir.path().join("m.bin"),
            memory_estimate_mb: 300,
            input: dir.path().join("a.wav"),
            language: "pl".into(),
            translate: false,
        };
        let job = s.create_transcription(&req).unwrap();
        Arc::clone(&s).run_transcription(job.id, req).await;
        let job = Jobs::new(&s.db).get(job.id).unwrap().unwrap();
        assert_eq!(job.status, JobStatus::Failed);
        assert!(
            job.error
                .unwrap()
                .starts_with(job_errors::ENGINE_UNAVAILABLE)
        );
        assert!(job.duration_ms.is_some());
    }

    #[tokio::test]
    async fn cancelled_while_waiting_and_delete_removes_files() {
        let dir = tempfile::tempdir().unwrap();
        let s = service(dir.path(), "windows-x64");
        let req = ImageRequest {
            model_id: "z-image-turbo".into(),
            variant_id: "q4_k".into(),
            model_name: "Z".into(),
            license: "Apache-2.0".into(),
            files: vec![],
            memory_estimate_mb: 100,
            params: ImageParams {
                prompt: "fox".into(),
                negative_prompt: String::new(),
                width: 512,
                height: 512,
                seed: 1,
                count: 1,
                steps: None,
                cfg_scale: None,
                sd: sdcpp::SdOptions::default(),
            },
            aspect: "1:1".into(),
        };
        // Hold the image engine so the job waits for its turn, then cancel it.
        let turn = s.image_lock.lock().await;
        let job = s.create_image(&req).unwrap();
        let runner = tokio::spawn(Arc::clone(&s).run_image(job.id, req));
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(s.cancel(job.id));
        runner.await.unwrap();
        drop(turn);
        assert_eq!(
            Jobs::new(&s.db).get(job.id).unwrap().unwrap().status,
            JobStatus::Cancelled
        );

        let out = s.outputs_root().join("2026-11");
        std::fs::create_dir_all(&out).unwrap();
        let img = out.join("img.png");
        std::fs::write(&img, b"x").unwrap();
        Jobs::new(&s.db)
            .save_outputs(job.id, &json!({ "files": [img] }), None, None)
            .unwrap();
        assert!(s.delete(job.id).unwrap());
        assert!(!img.exists());
        assert!(is_inside(&out, &s.outputs_root()));
    }
}
