//! IPC for M4: speech jobs (Workshop, Głos mode) and the voice library (V6).
//! Logic lives in `lokalsi_engines::{media, python, audio}` and `lokalsi_core::voices`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use lokalsi_core::catalog::Modality;
use lokalsi_core::jobs::{Job, JobKind, Jobs};
use lokalsi_core::library::Library;
use lokalsi_core::voices::{self, NewVoice, Voice, VoiceError, Voices};
use lokalsi_engines_media::audio::{self, Mono, SampleQuality};
use lokalsi_engines_media::media::{self, TtsRequest, VoiceRef};
use lokalsi_engines_media::python::PyEnv;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};

use super::StudioAccess;
use crate::AppState;
use crate::models::CmdError;
use crate::resolve::resolve_tts;

type Res<T> = Result<T, CmdError>;

/// Longest text spoken in one job (the worker refuses more).
const MAX_TEXT_CHARS: usize = 20_000;
/// Shortest reference recording accepted for a voice.
const MIN_SAMPLE_MS: u64 = 3_000;
/// Largest recording accepted from the WebView.
const MAX_RECORDING_BYTES: usize = 64 << 20;

fn err(e: impl std::fmt::Display) -> CmdError {
    CmdError::new("error", e.to_string())
}

fn voice_err(e: VoiceError) -> CmdError {
    match e {
        VoiceError::ConsentRequired => CmdError::new("consent_required", e.to_string()),
        VoiceError::NoName => CmdError::new("no_name", e.to_string()),
        VoiceError::NotFound => CmdError::new("not_found", e.to_string()),
        VoiceError::Invalid(_) => CmdError::new("invalid_voice", e.to_string()),
        other => err(other),
    }
}

fn audio_err(e: audio::AudioError) -> CmdError {
    CmdError::new("audio_unsupported", e.to_string())
}

fn data_dir(state: &AppState) -> PathBuf {
    state.studio().media.data_dir()
}

// --- speech ------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechForm {
    text: String,
    language: Option<String>,
    voice_id: Option<i64>,
    model_id: Option<String>,
    variant_id: Option<String>,
    /// Piper: speaking rate (0.5–2).
    speed: Option<f32>,
    /// Chatterbox (Expert): emotion intensity, CFG weight, temperature.
    exaggeration: Option<f32>,
    cfg_weight: Option<f32>,
    temperature: Option<f32>,
}

#[tauri::command]
pub fn synthesize(form: SpeechForm, state: State<'_, AppState>) -> Res<Job> {
    let text = form.text.trim().to_owned();
    tracing::debug!(command = "synthesize", chars = text.chars().count(), voice = ?form.voice_id, model = ?form.model_id);
    if text.is_empty() {
        return Err(CmdError::new("empty", "empty text"));
    }
    if text.chars().count() > MAX_TEXT_CHARS {
        return Err(CmdError::new("text_too_long", MAX_TEXT_CHARS.to_string()));
    }
    let voice = match form.voice_id {
        Some(id) => Some(
            Voices::new(&state.db)
                .get(id)
                .map_err(voice_err)?
                .ok_or_else(|| CmdError::new("not_found", "voice"))?,
        ),
        None => None,
    };
    let (model, variant, files) = resolve_tts(
        &state,
        form.model_id.clone().zip(form.variant_id.clone()),
        voice.is_some(),
    )?;
    let mut params = BTreeMap::new();
    let mut put = |key: &str, value: Option<f32>, (lo, hi): (f32, f32)| {
        if let Some(v) = value.filter(|v| v.is_finite()) {
            params.insert(key.to_owned(), v.clamp(lo, hi));
        }
    };
    put("speed", form.speed, (0.5, 2.0));
    put("exaggeration", form.exaggeration, (0.0, 2.0));
    put("cfg_weight", form.cfg_weight, (0.0, 1.0));
    put("temperature", form.temperature, (0.05, 2.0));
    let language = form
        .language
        .or_else(|| voice.as_ref().map(|v| v.language.clone()))
        .unwrap_or_else(|| "pl".into());
    let data = data_dir(&state);
    let req = TtsRequest {
        model_id: model.id.clone(),
        variant_id: variant.id.clone(),
        model_name: format!("{} {}", model.name, variant.label),
        license: model.license.name.clone(),
        engine: model.engine.clone(),
        files,
        memory_estimate_mb: variant.memory_estimate_mb,
        text,
        language,
        voice: voice.map(|v| VoiceRef {
            id: v.id,
            sample: voices::sample_path(&data, &v),
            name: v.name,
        }),
        params,
    };
    let service = Arc::clone(&state.studio().media);
    let job = service.create_tts(&req).map_err(err)?;
    let id = job.id;
    tauri::async_runtime::spawn(async move { service.run_tts(id, req).await });
    Ok(job)
}

/// "Zapisz jako" on a speech card: copies the WAV or MP3 to `dest`.
#[tauri::command]
pub fn export_audio(id: i64, format: String, dest: String, state: State<'_, AppState>) -> Res<()> {
    tracing::debug!(command = "export_audio", id, %format);
    let job = Jobs::new(&state.db)
        .get(id)
        .map_err(err)?
        .ok_or_else(|| CmdError::new("not_found", "job"))?;
    if !matches!(job.kind, JobKind::Tts | JobKind::Music) {
        return Err(CmdError::new("error", "not an audio job"));
    }
    let ext = if format == "mp3" { "mp3" } else { "wav" };
    let file = media::output_files(&job)
        .into_iter()
        .find(|p| p.extension().is_some_and(|e| e == ext))
        .ok_or_else(|| CmdError::new("not_found", ext))?;
    std::fs::copy(file, dest).map_err(err)?;
    tracing::info!(id, format = ext, "speech exported");
    Ok(())
}

// --- voice library --------------------------------------------------------------------

#[derive(Debug, Serialize)]
pub struct VoiceView {
    #[serde(flatten)]
    voice: Voice,
    /// Absolute path of the recording (played through the asset protocol).
    sample_path: PathBuf,
    sample_exists: bool,
}

fn view(state: &AppState, voice: Voice) -> VoiceView {
    let sample_path = voices::sample_path(&data_dir(state), &voice);
    VoiceView {
        sample_exists: sample_path.is_file(),
        sample_path,
        voice,
    }
}

#[tauri::command]
pub fn list_voices(state: State<'_, AppState>) -> Res<Vec<VoiceView>> {
    tracing::trace!(command = "list_voices");
    Ok(Voices::new(&state.db)
        .list()
        .map_err(voice_err)?
        .into_iter()
        .map(|v| view(&state, v))
        .collect())
}

/// A recording opened for trimming: waveform and quality of the whole file.
#[derive(Debug, Serialize)]
pub struct SampleInfo {
    path: PathBuf,
    duration_ms: u64,
    sample_rate: u32,
    /// Waveform: peak of each of 800 equal parts (0–1).
    peaks: Vec<f32>,
    quality: SampleQuality,
}

const PEAKS: usize = 800;

async fn decode(path: PathBuf) -> Res<Mono> {
    tauri::async_runtime::spawn_blocking(move || audio::decode_mono(&path))
        .await
        .map_err(err)?
        .map_err(audio_err)
}

#[tauri::command]
pub async fn inspect_sample(path: String) -> Res<SampleInfo> {
    tracing::debug!(command = "inspect_sample");
    let path = PathBuf::from(path);
    let mono = decode(path.clone()).await?;
    Ok(SampleInfo {
        duration_ms: mono.duration_ms(),
        sample_rate: mono.rate,
        peaks: audio::peaks(&mono.samples, PEAKS),
        quality: audio::quality(&mono),
        path,
    })
}

fn recordings_dir(state: &AppState) -> PathBuf {
    data_dir(state).join("tmp").join("recordings")
}

/// Stores a microphone recording (a WAV made in the WebView, sent as raw
/// bytes) in a temporary folder and returns it like [`inspect_sample`].
#[tauri::command]
pub async fn save_recording(
    request: tauri::ipc::Request<'_>,
    state: State<'_, AppState>,
) -> Res<SampleInfo> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err(CmdError::new("error", "expected raw WAV bytes"));
    };
    tracing::debug!(command = "save_recording", bytes = bytes.len());
    if bytes.len() > MAX_RECORDING_BYTES
        || bytes.len() < 44
        || &bytes[..4] != b"RIFF"
        || &bytes[8..12] != b"WAVE"
    {
        return Err(CmdError::new("audio_unsupported", "not a WAV recording"));
    }
    let dir = recordings_dir(&state);
    std::fs::create_dir_all(&dir).map_err(err)?;
    let path = dir.join(voices::new_sample_file().replace("voice-", "rec-"));
    std::fs::write(&path, bytes).map_err(err)?;
    inspect_sample(path.to_string_lossy().into_owned()).await
}

#[tauri::command]
pub async fn sample_quality(path: String, start_ms: u64, end_ms: u64) -> Res<SampleQuality> {
    tracing::trace!(command = "sample_quality", start_ms, end_ms);
    let mono = decode(PathBuf::from(path)).await?;
    Ok(audio::quality(&mono.slice(start_ms, end_ms)))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceForm {
    path: String,
    #[serde(default)]
    start_ms: u64,
    #[serde(default)]
    end_ms: u64,
    name: String,
    #[serde(default = "polish")]
    language: String,
    model_id: Option<String>,
    /// The consent checkbox; saving is refused without it (PRD §11).
    consent: bool,
    consent_text: String,
    #[serde(default = "upload")]
    source: String,
}

fn polish() -> String {
    "pl".into()
}

fn upload() -> String {
    "upload".into()
}

/// Writes `mono` as a new recording in the voices folder; returns its file name.
fn store_sample(state: &AppState, mono: &Mono) -> Res<String> {
    let dir = voices::voices_dir(&data_dir(state));
    std::fs::create_dir_all(&dir).map_err(err)?;
    let file = voices::new_sample_file();
    audio::write_wav(&dir.join(&file), mono).map_err(audio_err)?;
    Ok(file)
}

fn is_temp_recording(state: &AppState, path: &Path) -> bool {
    media::is_inside(path, &recordings_dir(state))
}

#[tauri::command]
pub async fn create_voice(form: VoiceForm, state: State<'_, AppState>) -> Res<VoiceView> {
    tracing::debug!(command = "create_voice", start_ms = form.start_ms, end_ms = form.end_ms, source = %form.source);
    if !form.consent || form.consent_text.trim().is_empty() {
        return Err(CmdError::new("consent_required", "consent not confirmed"));
    }
    let source_path = PathBuf::from(&form.path);
    let mono = decode(source_path.clone())
        .await?
        .slice(form.start_ms, form.end_ms);
    if mono.duration_ms() < MIN_SAMPLE_MS {
        return Err(CmdError::new(
            "sample_too_short",
            mono.duration_ms().to_string(),
        ));
    }
    let quality = audio::quality(&mono);
    let file = store_sample(&state, &mono)?;
    let source = match form.source.as_str() {
        "recording" => "recording",
        _ => "upload",
    };
    let created = Voices::new(&state.db).create(&NewVoice {
        name: &form.name,
        language: &form.language,
        model_id: form.model_id.as_deref(),
        sample_file: &file,
        sample_ms: mono.duration_ms(),
        quality: serde_json::to_value(&quality).unwrap_or_default(),
        consent: form.consent,
        consent_text: &form.consent_text,
        source,
    });
    let voice = match created {
        Ok(v) => v,
        Err(e) => {
            voices::remove_sample(&data_dir(&state), &file);
            return Err(voice_err(e));
        }
    };
    if is_temp_recording(&state, &source_path) {
        let _ = std::fs::remove_file(&source_path);
    }
    Ok(view(&state, voice))
}

#[tauri::command]
pub fn update_voice(
    id: i64,
    name: String,
    language: String,
    state: State<'_, AppState>,
) -> Res<VoiceView> {
    tracing::debug!(command = "update_voice", id);
    let voice = Voices::new(&state.db)
        .update(id, &name, &language)
        .map_err(voice_err)?;
    Ok(view(&state, voice))
}

/// Trims the saved recording of a voice again.
#[tauri::command]
pub async fn trim_voice(
    id: i64,
    start_ms: u64,
    end_ms: u64,
    state: State<'_, AppState>,
) -> Res<VoiceView> {
    tracing::debug!(command = "trim_voice", id, start_ms, end_ms);
    let voices_db = Voices::new(&state.db);
    let voice = voices_db
        .get(id)
        .map_err(voice_err)?
        .ok_or_else(|| CmdError::new("not_found", "voice"))?;
    let path = voices::sample_path(&data_dir(&state), &voice);
    let mono = decode(path).await?.slice(start_ms, end_ms);
    if mono.duration_ms() < MIN_SAMPLE_MS {
        return Err(CmdError::new(
            "sample_too_short",
            mono.duration_ms().to_string(),
        ));
    }
    let quality = serde_json::to_value(audio::quality(&mono)).unwrap_or_default();
    let file = store_sample(&state, &mono)?;
    let old = voices_db
        .set_sample(id, &file, mono.duration_ms(), &quality)
        .map_err(voice_err)?;
    voices::remove_sample(&data_dir(&state), &old);
    let voice = voices_db
        .get(id)
        .map_err(voice_err)?
        .ok_or_else(|| CmdError::new("not_found", "voice"))?;
    Ok(view(&state, voice))
}

/// "Duplikuj": a copy with its own recording file and the same consent statement.
#[tauri::command]
pub fn duplicate_voice(id: i64, copy_suffix: String, state: State<'_, AppState>) -> Res<VoiceView> {
    tracing::debug!(command = "duplicate_voice", id);
    let voices_db = Voices::new(&state.db);
    let voice = voices_db
        .get(id)
        .map_err(voice_err)?
        .ok_or_else(|| CmdError::new("not_found", "voice"))?;
    let dir = voices::voices_dir(&data_dir(&state));
    let file = voices::new_sample_file();
    std::fs::copy(dir.join(&voice.sample_file), dir.join(&file)).map_err(err)?;
    let name = format!("{} {}", voice.name, copy_suffix.trim());
    let copy = voices_db
        .create(&NewVoice {
            name: &name,
            language: &voice.language,
            model_id: voice.model_id.as_deref(),
            sample_file: &file,
            sample_ms: voice.sample_ms,
            quality: voice.quality.clone(),
            consent: true,
            consent_text: &voice.consent_text,
            source: &voice.source,
        })
        .inspect_err(|_| voices::remove_sample(&data_dir(&state), &file))
        .map_err(voice_err)?;
    Ok(view(&state, copy))
}

#[tauri::command]
pub fn delete_voice(id: i64, state: State<'_, AppState>) -> Res<bool> {
    tracing::debug!(command = "delete_voice", id);
    Voices::new(&state.db)
        .delete(id, &data_dir(&state))
        .map_err(voice_err)
}

#[tauri::command]
pub fn export_voice(id: i64, dest: String, state: State<'_, AppState>) -> Res<()> {
    tracing::debug!(command = "export_voice", id);
    let voice = Voices::new(&state.db)
        .get(id)
        .map_err(voice_err)?
        .ok_or_else(|| CmdError::new("not_found", "voice"))?;
    let sample = voices::sample_path(&data_dir(&state), &voice);
    voices::export_zip(&voice, &sample, Path::new(&dest)).map_err(voice_err)
}

/// Imports an exported voice. The user confirms the consent statement again.
#[tauri::command]
pub async fn import_voice(
    path: String,
    consent: bool,
    consent_text: String,
    state: State<'_, AppState>,
) -> Res<VoiceView> {
    tracing::debug!(command = "import_voice");
    if !consent || consent_text.trim().is_empty() {
        return Err(CmdError::new("consent_required", "consent not confirmed"));
    }
    let (meta, wav) = voices::read_zip(Path::new(&path)).map_err(voice_err)?;
    let dir = voices::voices_dir(&data_dir(&state));
    std::fs::create_dir_all(&dir).map_err(err)?;
    let file = voices::new_sample_file();
    let target = dir.join(&file);
    std::fs::write(&target, &wav).map_err(err)?;
    let mono = match decode(target.clone()).await {
        Ok(m) => m,
        Err(e) => {
            voices::remove_sample(&data_dir(&state), &file);
            return Err(e);
        }
    };
    let quality = serde_json::to_value(audio::quality(&mono)).unwrap_or_default();
    let voice = Voices::new(&state.db)
        .create(&NewVoice {
            name: &meta.name,
            language: &meta.language,
            model_id: meta.model_id.as_deref(),
            sample_file: &file,
            sample_ms: mono.duration_ms(),
            quality,
            consent,
            consent_text: &consent_text,
            source: "import",
        })
        .inspect_err(|_| voices::remove_sample(&data_dir(&state), &file))
        .map_err(voice_err)?;
    tracing::info!(voice_id = voice.id, "voice imported");
    Ok(view(&state, voice))
}

// --- plug and play -------------------------------------------------------------------

/// Python environments needed by the downloaded TTS and music models.
pub fn installed_envs(state: &AppState) -> Vec<PyEnv> {
    let lib = Library::new(&state.catalog, &state.db);
    let Ok(models) = lib.all_models() else {
        return Vec::new();
    };
    let mut envs: Vec<PyEnv> = models
        .into_iter()
        .filter(|(m, _)| matches!(m.modality, Modality::Tts | Modality::Music))
        .filter(|(m, _)| {
            m.variants.iter().any(|v| {
                crate::resolve::resolve(state, m.modality, Some((m.id.clone(), v.id.clone())))
                    .is_ok()
            })
        })
        .filter_map(|(m, _)| PyEnv::from_engine(&m.engine))
        .collect();
    envs.dedup();
    envs
}

/// Prepares the environments of downloaded TTS models in the background
/// (plug and play): the first speech job then starts at once.
pub fn ensure_tts_engines(app: &AppHandle) {
    let state = app.state::<AppState>();
    let tts = Arc::clone(state.studio().media.tts_engine());
    tts.set_engines_dir(crate::chat::engines_dir(&state));
    for env in installed_envs(&state) {
        if tts.is_current(env) {
            continue;
        }
        let tts = Arc::clone(&tts);
        tauri::async_runtime::spawn(async move {
            if let Err(e) = tts.ensure_installed(env).await {
                tracing::warn!(engine = env.id(), error = %e, "automatic python environment setup failed");
            }
        });
    }
}
