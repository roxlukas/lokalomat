//! IPC for M3: transcription and image jobs, the Gallery (V3) and the
//! memory meter (VRAM scheduler). Logic lives in `lokalsi_engines_media::media`.

use std::path::PathBuf;
use std::sync::Arc;

use lokalsi_core::catalog::Modality;
use lokalsi_core::jobs::{Job, JobKind, Jobs};
use lokalsi_core::transcript::{self, Segment};
use lokalsi_engines_media::media::{self, ImageRequest, MediaService, TranscribeRequest};
use lokalsi_engines_media::sdcpp::{self, ImageParams};
use serde::Deserialize;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_opener::OpenerExt;

use super::StudioAccess;
use crate::AppState;
use crate::models::CmdError;
use crate::resolve::resolve;

type Res<T> = Result<T, CmdError>;

fn err(e: impl std::fmt::Display) -> CmdError {
    CmdError::new("error", e.to_string())
}

fn media(state: &AppState) -> Arc<MediaService> {
    Arc::clone(&state.studio().media)
}

// --- jobs -------------------------------------------------------------------------

#[tauri::command]
pub fn transcribe(
    path: String,
    language: Option<String>,
    model_id: Option<String>,
    variant_id: Option<String>,
    translate: Option<bool>,
    state: State<'_, AppState>,
) -> Res<Job> {
    tracing::debug!(command = "transcribe", ?language, ?model_id, ?translate);
    let input = PathBuf::from(&path);
    if !input.is_file() {
        return Err(CmdError::new("not_found", "audio file"));
    }
    let (model, variant, files) = resolve(&state, Modality::Stt, model_id.zip(variant_id))?;
    let model_path = files
        .iter()
        .find(|(role, _)| role == "model")
        .or(files.first())
        .map(|(_, p)| p.clone())
        .ok_or_else(|| CmdError::new("no_model", "variant without files"))?;
    let req = TranscribeRequest {
        model_id: model.id.clone(),
        variant_id: variant.id.clone(),
        model_name: format!("{} {}", model.name, variant.label),
        model_path,
        memory_estimate_mb: variant.memory_estimate_mb,
        input,
        language: language.unwrap_or_else(|| "auto".into()),
        translate: translate.unwrap_or(false),
    };
    let service = media(&state);
    let job = service.create_transcription(&req).map_err(err)?;
    let id = job.id;
    tauri::async_runtime::spawn(async move { service.run_transcription(id, req).await });
    Ok(job)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageForm {
    prompt: String,
    #[serde(default)]
    negative_prompt: String,
    #[serde(default = "default_aspect")]
    aspect: String,
    #[serde(default = "one")]
    count: u32,
    seed: Option<u64>,
    steps: Option<u32>,
    cfg_scale: Option<f32>,
    /// Long side in pixels (Expert); `None` = the model's own size.
    size: Option<u32>,
    /// Expert engine options (ADR 0052).
    #[serde(default)]
    sd: sdcpp::SdOptions,
    model_id: Option<String>,
    variant_id: Option<String>,
}

fn default_aspect() -> String {
    "1:1".into()
}

fn one() -> u32 {
    1
}

fn random_seed() -> u64 {
    let mut b = [0u8; 4];
    if getrandom::fill(&mut b).is_err() {
        return lokalsi_core::db::now_secs().unsigned_abs() & 0xffff_ffff;
    }
    u64::from(u32::from_le_bytes(b))
}

#[tauri::command]
pub fn generate_image(form: ImageForm, state: State<'_, AppState>) -> Res<Job> {
    let prompt = form.prompt.trim().to_owned();
    tracing::debug!(command = "generate_image", aspect = %form.aspect, count = form.count, chars = prompt.chars().count());
    if prompt.is_empty() {
        return Err(CmdError::new("empty", "empty prompt"));
    }
    let (model, variant, files) = resolve(
        &state,
        Modality::Image,
        form.model_id.clone().zip(form.variant_id.clone()),
    )?;
    let long_side = form
        .size
        .unwrap_or_else(|| sdcpp::native_long_side(&model.id));
    let (width, height) = sdcpp::size_for(&form.aspect, long_side);
    tracing::debug!(command = "generate_image", width, height, size = ?form.size);
    let req = ImageRequest {
        model_id: model.id.clone(),
        variant_id: variant.id.clone(),
        model_name: format!("{} {}", model.name, variant.label),
        license: model.license.name.clone(),
        files,
        memory_estimate_mb: variant.memory_estimate_mb,
        params: ImageParams {
            prompt,
            negative_prompt: form.negative_prompt,
            width,
            height,
            seed: form.seed.unwrap_or_else(random_seed),
            count: form.count.clamp(1, 4),
            steps: form.steps,
            cfg_scale: form.cfg_scale,
            sd: form.sd,
        },
        aspect: form.aspect,
    };
    let service = media(&state);
    let job = service.create_image(&req).map_err(err)?;
    let id = job.id;
    tauri::async_runtime::spawn(async move { service.run_image(id, req).await });
    Ok(job)
}

fn job(state: &AppState, id: i64) -> Res<Job> {
    Jobs::new(&state.db)
        .get(id)
        .map_err(err)?
        .ok_or_else(|| CmdError::new("not_found", "job"))
}

fn segments(job: &Job) -> Vec<Segment> {
    serde_json::from_value(job.outputs["segments"].clone()).unwrap_or_default()
}

/// Writes the transcript of `id` as TXT/SRT/VTT/JSON to `dest` (chosen in a save dialog).
#[tauri::command]
pub fn export_transcript(
    id: i64,
    format: String,
    dest: String,
    state: State<'_, AppState>,
) -> Res<()> {
    tracing::debug!(command = "export_transcript", id, %format);
    let format =
        transcript::Format::parse(&format).ok_or_else(|| CmdError::new("error", "format"))?;
    let job = job(&state, id)?;
    if job.kind != JobKind::Stt {
        return Err(CmdError::new("error", "not a transcription"));
    }
    let text = transcript::render(format, &segments(&job), job.outputs["language"].as_str());
    std::fs::write(&dest, text).map_err(err)?;
    tracing::info!(id, format = format.extension(), "transcript exported");
    Ok(())
}

/// Copies image `index` of job `id` to `dest`.
#[tauri::command]
pub fn export_image(id: i64, index: usize, dest: String, state: State<'_, AppState>) -> Res<()> {
    tracing::debug!(command = "export_image", id, index);
    let job = job(&state, id)?;
    let file = media::output_files(&job)
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e == "png"))
        .nth(index)
        .ok_or_else(|| CmdError::new("not_found", "image"))?;
    std::fs::copy(file, dest).map_err(err)?;
    Ok(())
}

/// Gallery: exports the results of `ids` into a ZIP archive at `dest`.
#[tauri::command]
pub async fn export_jobs(ids: Vec<i64>, dest: String, state: State<'_, AppState>) -> Res<usize> {
    tracing::debug!(command = "export_jobs", count = ids.len());
    let jobs: Vec<Job> = ids.iter().filter_map(|id| job(&state, *id).ok()).collect();
    let out = PathBuf::from(dest);
    tauri::async_runtime::spawn_blocking(move || write_zip(&jobs, &out))
        .await
        .map_err(err)?
        .map_err(err)
}

fn write_zip(jobs: &[Job], out: &std::path::Path) -> Result<usize, String> {
    use std::io::Write;
    let file = std::fs::File::create(out).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default();
    let mut n = 0;
    for job in jobs {
        for path in media::output_files(job) {
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            zip.start_file(name, opts).map_err(|e| e.to_string())?;
            zip.write_all(&bytes).map_err(|e| e.to_string())?;
            n += 1;
        }
        if job.kind == JobKind::Stt {
            let segs = segments(job);
            zip.start_file(format!("transcript-{}.srt", job.id), opts)
                .map_err(|e| e.to_string())?;
            zip.write_all(transcript::to_srt(&segs).as_bytes())
                .map_err(|e| e.to_string())?;
            n += 1;
        }
    }
    zip.finish().map_err(|e| e.to_string())?;
    Ok(n)
}

/// Opens the folder with the job's first file.
#[tauri::command]
pub fn reveal_job(id: i64, app: AppHandle, state: State<'_, AppState>) -> Res<()> {
    tracing::debug!(command = "reveal_job", id);
    let job = job(&state, id)?;
    let file = media::output_files(&job)
        .into_iter()
        .next()
        .ok_or_else(|| CmdError::new("not_found", "file"))?;
    app.opener().reveal_item_in_dir(file).map_err(err)
}

/// Text metadata stored in image `index` of job `id` (Gallery details).
#[tauri::command]
pub fn image_metadata(
    id: i64,
    index: usize,
    state: State<'_, AppState>,
) -> Res<Vec<(String, String)>> {
    tracing::trace!(command = "image_metadata", id, index);
    let job = job(&state, id)?;
    let file = media::output_files(&job)
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e == "png"))
        .nth(index)
        .ok_or_else(|| CmdError::new("not_found", "image"))?;
    let bytes = std::fs::read(file).map_err(err)?;
    Ok(sdcpp::read_png_text(&bytes))
}

/// Lets the WebView load result files (images, recordings, speech) and voice
/// samples via `asset:`.
pub fn allow_outputs(app: &AppHandle) {
    let state = app.state::<AppState>();
    let data = state.studio().media.data_dir();
    for dir in [
        state.studio().media.outputs_root(),
        lokalsi_core::voices::voices_dir(&data),
        data.join("tmp").join("recordings"),
    ] {
        let _ = std::fs::create_dir_all(&dir);
        if let Err(e) = app.asset_protocol_scope().allow_directory(&dir, true) {
            tracing::warn!(error = %e, dir = %dir.display(), "cannot allow a folder in the asset scope");
        }
    }
}
