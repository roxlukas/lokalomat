//! Phone routes of the media modes: transcription, speech, images,
//! songs, voices and the gallery. They are mounted into the gateway through
//! [`MediaExtension`] (a [`GatewayExtension`]).

use std::path::PathBuf;
use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Extension, Path, Query, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use base64::Engine as _;
use serde::Deserialize;

use lokalsi_api_gateway::api::{
    GalleryItem, ImageData, ImageRequest, ImageResponse, JobView, ModelOption, MusicJobRequest,
    SpeechRequest, Transcription, Voice, content_type_of,
};
use lokalsi_api_gateway::pairing;
use lokalsi_api_gateway::server::{
    ApiError, BoxFut, DeviceId, GatewayExtension, MAX_UPLOAD, file_response, hex, json_body,
};

/// What the media routes do. The app implements it with its modes
/// ([`lokalsi_api_gateway::backend::ModesBackend`]).
pub trait MediaBackend: Send + Sync + 'static {
    /// Extra modes available now (`stt`, `tts`, `image`, `music`).
    fn modes(&self) -> Vec<String>;
    /// Installed models for one of those modes; `None` for any other mode.
    fn models(&self, mode: &str) -> Option<Vec<ModelOption>>;
    fn transcribe(
        &self,
        audio: PathBuf,
        language: Option<String>,
        model: Option<String>,
    ) -> BoxFut<'_, Result<Transcription, ApiError>>;
    /// Path of the WAV file.
    fn speak(&self, req: SpeechRequest) -> BoxFut<'_, Result<PathBuf, ApiError>>;
    /// Paths of the PNG files.
    fn image(&self, req: ImageRequest) -> BoxFut<'_, Result<Vec<PathBuf>, ApiError>>;
    /// Creates an image job for `device` and starts it in the background.
    fn start_image(&self, device: &str, req: ImageRequest) -> Result<JobView, ApiError>;
    /// Creates a song job for `device` and starts it in the background.
    fn start_music(&self, device: &str, req: MusicJobRequest) -> Result<JobView, ApiError>;
    /// Creates a speech job for `device` and starts it in the background (ADR 0037).
    fn start_speech(&self, device: &str, req: SpeechRequest) -> Result<JobView, ApiError>;
    fn voices(&self) -> Vec<Voice>;
    fn gallery(&self, limit: u32) -> Vec<GalleryItem>;
    fn gallery_file(&self, job_id: i64, index: usize) -> Option<PathBuf>;
    /// Deletes a finished result the gallery shows, with its files; `false`
    /// when there is no such result (ADR 0037).
    fn delete_gallery_item(&self, job_id: i64) -> Result<bool, ApiError>;
    /// Where uploaded recordings are stored before they are transcribed.
    fn upload_dir(&self) -> PathBuf;
    /// Where gallery thumbnails are cached.
    fn thumb_dir(&self) -> PathBuf;
}

/// Adds the media phone routes and modes to the gateway.
pub struct MediaExtension(pub Arc<dyn MediaBackend>);

impl GatewayExtension for MediaExtension {
    fn modes(&self) -> Vec<String> {
        self.0.modes()
    }

    fn models(&self, mode: &str) -> Option<Vec<ModelOption>> {
        self.0.models(mode)
    }

    fn routes(&self) -> Router {
        Router::new()
            .route(
                "/audio/transcriptions",
                post(transcribe).layer(DefaultBodyLimit::max(MAX_UPLOAD)),
            )
            .route("/audio/speech", post(speech))
            .route("/images/generations", post(images))
            .route("/jobs/image", post(start_image))
            .route("/jobs/music", post(start_music))
            .route("/jobs/speech", post(start_speech))
            .route("/voices", get(voices))
            .route("/gallery", get(gallery))
            .route("/gallery/{job_id}", delete(delete_gallery_item))
            .route("/gallery/{job_id}/files/{index}", get(gallery_file))
            .route("/gallery/{job_id}/files/{index}/thumb", get(gallery_thumb))
            .with_state(Arc::clone(&self.0))
    }
}

#[derive(Deserialize)]
struct TranscribeQuery {
    language: Option<String>,
    /// File extension of the upload (`m4a`, `webm`, `wav`…), helps decoding.
    ext: Option<String>,
    /// A [`ModelOption::id`]; missing = the default speech-to-text model.
    model: Option<String>,
}

async fn transcribe(
    State(s): State<Arc<dyn MediaBackend>>,
    Query(q): Query<TranscribeQuery>,
    body: Bytes,
) -> Result<Json<Transcription>, ApiError> {
    if body.is_empty() {
        return Err(ApiError::new(400, "bad_request", "empty upload"));
    }
    let ext = q
        .ext
        .filter(|e| e.len() <= 5 && e.chars().all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or_else(|| "audio".into());
    let dir = s.upload_dir();
    let path = dir.join(format!(
        "phone-{}.{ext}",
        hex(&pairing::random_bytes::<6>())
    ));
    let write = {
        let path = path.clone();
        tokio::task::spawn_blocking(move || {
            std::fs::create_dir_all(&dir)?;
            std::fs::write(&path, &body)
        })
    };
    write
        .await
        .map_err(|e| ApiError::new(500, "error", e.to_string()))?
        .map_err(|e| ApiError::new(500, "error", e.to_string()))?;
    let result = s.transcribe(path.clone(), q.language, q.model).await;
    let _ = tokio::fs::remove_file(&path).await;
    Ok(Json(result?))
}

async fn speech(State(s): State<Arc<dyn MediaBackend>>, body: Bytes) -> Result<Response, ApiError> {
    let req: SpeechRequest = json_body(&body)?;
    let wav = s.speak(req).await?;
    file_response(wav, "audio/wav").await
}

async fn images(
    State(s): State<Arc<dyn MediaBackend>>,
    body: Bytes,
) -> Result<Json<ImageResponse>, ApiError> {
    let req: ImageRequest = json_body(&body)?;
    let files = s.image(req).await?;
    let mut data = Vec::new();
    for f in files {
        let bytes = tokio::fs::read(&f)
            .await
            .map_err(|e| ApiError::new(500, "error", e.to_string()))?;
        data.push(ImageData {
            b64_json: base64::engine::general_purpose::STANDARD.encode(bytes),
        });
    }
    Ok(Json(ImageResponse { data }))
}

async fn start_image(
    State(s): State<Arc<dyn MediaBackend>>,
    Extension(DeviceId(device)): Extension<DeviceId>,
    body: Bytes,
) -> Result<Json<JobView>, ApiError> {
    let view = s.start_image(&device, json_body(&body)?)?;
    tracing::info!(device = %device, kind = "image", job_id = view.job_id, "job started by a phone");
    Ok(Json(view))
}

async fn start_music(
    State(s): State<Arc<dyn MediaBackend>>,
    Extension(DeviceId(device)): Extension<DeviceId>,
    body: Bytes,
) -> Result<Json<JobView>, ApiError> {
    let view = s.start_music(&device, json_body(&body)?)?;
    tracing::info!(device = %device, kind = "music", job_id = view.job_id, "job started by a phone");
    Ok(Json(view))
}

async fn start_speech(
    State(s): State<Arc<dyn MediaBackend>>,
    Extension(DeviceId(device)): Extension<DeviceId>,
    body: Bytes,
) -> Result<Json<JobView>, ApiError> {
    let view = s.start_speech(&device, json_body(&body)?)?;
    tracing::info!(device = %device, kind = "tts", job_id = view.job_id, "job started by a phone");
    Ok(Json(view))
}

async fn delete_gallery_item(
    State(s): State<Arc<dyn MediaBackend>>,
    Extension(DeviceId(device)): Extension<DeviceId>,
    Path(job_id): Path<i64>,
) -> Result<axum::http::StatusCode, ApiError> {
    if !s.delete_gallery_item(job_id)? {
        return Err(ApiError::new(404, "not_found", ""));
    }
    tracing::info!(device = %device, job_id, "gallery item deleted by a phone");
    Ok(axum::http::StatusCode::NO_CONTENT)
}

async fn voices(State(s): State<Arc<dyn MediaBackend>>) -> Json<Vec<Voice>> {
    Json(s.voices())
}

#[derive(Deserialize)]
struct GalleryQuery {
    limit: Option<u32>,
}

async fn gallery(
    State(s): State<Arc<dyn MediaBackend>>,
    Query(q): Query<GalleryQuery>,
) -> Json<Vec<GalleryItem>> {
    Json(s.gallery(q.limit.unwrap_or(30).min(100)))
}

async fn gallery_file(
    State(s): State<Arc<dyn MediaBackend>>,
    Path((job_id, index)): Path<(i64, usize)>,
) -> Result<Response, ApiError> {
    let path = s
        .gallery_file(job_id, index)
        .ok_or_else(|| ApiError::new(404, "not_found", ""))?;
    let ct = content_type_of(
        path.extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default(),
    );
    file_response(path, ct).await
}

async fn gallery_thumb(
    State(s): State<Arc<dyn MediaBackend>>,
    Path((job_id, index)): Path<(i64, usize)>,
) -> Result<Response, ApiError> {
    let path = s
        .gallery_file(job_id, index)
        .ok_or_else(|| ApiError::new(404, "not_found", ""))?;
    let cache = s.thumb_dir();
    let bytes = tokio::task::spawn_blocking(move || {
        crate::thumbs::thumbnail(&path, &cache, crate::thumbs::THUMB_SIZE)
    })
    .await
    .map_err(|e| ApiError::new(500, "error", e.to_string()))?
    .map_err(|e| match e {
        crate::thumbs::ThumbError::NotImage => ApiError::new(404, "not_found", "not an image"),
        other => {
            tracing::warn!(job_id, index, error = %other, "cannot make a thumbnail");
            ApiError::new(500, "error", other.to_string())
        }
    })?;
    Ok(([(header::CONTENT_TYPE, "image/jpeg")], Body::from(bytes)).into_response())
}
