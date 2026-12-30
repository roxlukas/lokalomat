//! Media half of the backends: the phone's speech, images, songs and
//! gallery ([`MediaPhone`]) and the local server's media endpoints, pipelines and
//! MCP access ([`MediaServer`]). Built with the `pro` feature.

use std::path::PathBuf;
use std::sync::Arc;

use lokalsi_core::catalog::{Modality, ModelRef};
use lokalsi_core::jobs::{Job, JobFilter, Jobs};
use lokalsi_core::voices::Voices;
use lokalsi_engines::modes::{ModeError, ModelResolver};
use lokalsi_engines::queue::output_files;
use lokalsi_engines_media::automation::AutomationRunner;
use lokalsi_engines_media::media_modes::{ImageOptions, MediaModes, SongOptions, SpeechOptions};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::media_routes::MediaBackend;
use crate::media_server::ProServerBackend;
use lokalsi_api_gateway::api::{
    GalleryItem, ImageRequest, JobView, ModelOption, MusicJobRequest, Segment, SpeechRequest,
    Transcription, Voice, model_id, split_model_id,
};
use lokalsi_api_gateway::backend::{
    api_err, available, detached, device_source, gallery_files, job_view, model_ref, models_in,
    served, server_err, source,
};
use lokalsi_api_gateway::server::{ApiError, BoxFut};

/// Media modes the phone may use, with their model kind.
fn media_mode_list() -> [(Modality, &'static str); 4] {
    [
        (Modality::Stt, "stt"),
        (Modality::Tts, "tts"),
        (Modality::Image, "image"),
        (Modality::Music, "music"),
    ]
}

/// The media phone backend: speech, transcription, images, songs, voices and the
/// gallery on top of the media modes. Join it to the gateway with
/// [`Self::extension`].
pub struct MediaPhone {
    modes: Arc<MediaModes>,
    resolver: Arc<dyn ModelResolver>,
}

impl MediaPhone {
    pub fn new(modes: Arc<MediaModes>, resolver: Arc<dyn ModelResolver>) -> Arc<Self> {
        Arc::new(MediaPhone { modes, resolver })
    }

    /// The media phone routes and modes as a gateway extension.
    pub fn extension(self: &Arc<Self>) -> Arc<dyn lokalsi_api_gateway::server::GatewayExtension> {
        let media: Arc<dyn MediaBackend> = self.clone();
        Arc::new(crate::media_routes::MediaExtension(media))
    }

    /// [`Self::extension`] with the computer's MCP tools for the phone (ADR 0051).
    pub fn extension_with_tools(
        self: &Arc<Self>,
        tools: Arc<dyn lokalsi_engines::tools::ToolHost>,
    ) -> Arc<dyn lokalsi_api_gateway::server::GatewayExtension> {
        Arc::new(crate::tool_proxy::WithTools {
            inner: self.extension(),
            host: tools,
        })
    }
}

/// The Workshop's image settings from a phone request (ADR 0037).
fn image_options(r: &ImageRequest) -> ImageOptions {
    ImageOptions {
        negative_prompt: r.negative_prompt.clone(),
        count: r.count,
        seed: r.seed,
        steps: r.steps,
        cfg_scale: r.cfg_scale,
        size: r.size,
    }
}

/// Speech settings from a phone request; `create_speech` clamps them to their ranges.
fn speech_options(r: &SpeechRequest, model: Option<ModelRef>) -> SpeechOptions {
    let settings = [
        ("speed", r.speed),
        ("exaggeration", r.exaggeration),
        ("cfg_weight", r.cfg_weight),
        ("temperature", r.temperature),
    ]
    .into_iter()
    .filter_map(|(k, v)| Some((k.to_owned(), v?)))
    .collect();
    SpeechOptions {
        language: r.language.clone(),
        voice_id: r.voice_id,
        model,
        settings,
    }
}

/// The settings for the phone's "Użyj ponownie" (ADR 0037): the stored ones, plus
/// the whole spoken text or lyrics (the gallery's `text` is cut short) and the model.
fn reuse_params(job: &Job) -> serde_json::Value {
    let mut params = job.params.clone();
    if let Some(map) = params.as_object_mut() {
        if matches!(job.kind.as_str(), "tts" | "music") {
            map.insert("text".into(), json!(job.text));
        }
        if let (Some(m), Some(v)) = (&job.model_id, &job.variant_id) {
            map.insert("model".into(), json!(model_id(m, v)));
        }
    }
    params
}

fn files_with(job: &Job, ext: &str) -> Vec<PathBuf> {
    output_files(job)
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e == ext))
        .collect()
}

impl MediaBackend for MediaPhone {
    fn modes(&self) -> Vec<String> {
        available(self.resolver.as_ref(), media_mode_list().to_vec())
    }

    fn models(&self, mode: &str) -> Option<Vec<ModelOption>> {
        models_in(self.resolver.as_ref(), media_mode_list().to_vec(), mode)
    }

    fn transcribe(
        &self,
        audio: PathBuf,
        language: Option<String>,
        model: Option<String>,
    ) -> BoxFut<'_, Result<Transcription, ApiError>> {
        let modes = Arc::clone(&self.modes);
        let model = match model_ref(model) {
            Ok(m) => m,
            Err(e) => return Box::pin(async { Err(e) }),
        };
        Box::pin(detached(move |cancel| {
            Box::pin(async move {
                let job = modes
                    .transcribe(
                        audio,
                        language,
                        model.as_ref(),
                        Some(&source()),
                        &mut (),
                        &cancel,
                    )
                    .await?;
                let segments: Vec<lokalsi_core::transcript::Segment> =
                    serde_json::from_value(job.outputs["segments"].clone()).unwrap_or_default();
                Ok(Transcription {
                    text: job.text.clone(),
                    language: job.outputs["language"].as_str().map(str::to_owned),
                    segments: segments
                        .into_iter()
                        .map(|s| Segment {
                            start_ms: s.start_ms,
                            end_ms: s.end_ms,
                            text: s.text,
                        })
                        .collect(),
                    job_id: Some(job.id),
                })
            })
        }))
    }

    fn speak(&self, req: SpeechRequest) -> BoxFut<'_, Result<PathBuf, ApiError>> {
        let modes = Arc::clone(&self.modes);
        let model = match model_ref(req.model.clone()) {
            Ok(m) => m,
            Err(e) => return Box::pin(async { Err(e) }),
        };
        Box::pin(detached(move |cancel| {
            Box::pin(async move {
                let opts = speech_options(&req, model);
                let job = modes
                    .speak(&req.input, &opts, Some(&source()), &mut (), &cancel)
                    .await?;
                files_with(&job, "wav")
                    .into_iter()
                    .next()
                    .ok_or_else(|| ModeError::new("no_result", "no audio"))
            })
        }))
    }

    fn image(&self, req: ImageRequest) -> BoxFut<'_, Result<Vec<PathBuf>, ApiError>> {
        let modes = Arc::clone(&self.modes);
        let model = match model_ref(req.model.clone()) {
            Ok(m) => m,
            Err(e) => return Box::pin(async { Err(e) }),
        };
        Box::pin(detached(move |cancel| {
            Box::pin(async move {
                let (job, run) = modes.create_image_with(
                    &req.prompt,
                    req.aspect.as_deref(),
                    model.as_ref(),
                    &image_options(&req),
                    Some(&source()),
                )?;
                let media = Arc::clone(modes.media());
                let job = modes
                    .wait_job(job.id, media.run_image(job.id, run), &cancel)
                    .await?;
                Ok(files_with(&job, "png"))
            })
        }))
    }

    fn start_image(&self, device: &str, r: ImageRequest) -> Result<JobView, ApiError> {
        let src = device_source(device);
        let media = Arc::clone(self.modes.media());
        let model = model_ref(r.model.clone())?;
        let (job, req) = self
            .modes
            .create_image_with(
                &r.prompt,
                r.aspect.as_deref(),
                model.as_ref(),
                &image_options(&r),
                Some(&src),
            )
            .map_err(api_err)?;
        let id = job.id;
        tokio::spawn(async move { media.run_image(id, req).await });
        Ok(job_view(&job))
    }

    fn start_music(&self, device: &str, r: MusicJobRequest) -> Result<JobView, ApiError> {
        let src = device_source(device);
        let media = Arc::clone(self.modes.media());
        let song = SongOptions {
            caption: r.caption,
            lyrics: r.lyrics,
            language: r.language,
            duration: r.duration,
            model: model_ref(r.model)?,
            seed: r.seed,
        };
        let (job, req) = self
            .modes
            .create_music(&song, Some(&src))
            .map_err(api_err)?;
        let id = job.id;
        tokio::spawn(async move { media.run_music(id, req).await });
        Ok(job_view(&job))
    }

    fn start_speech(&self, device: &str, r: SpeechRequest) -> Result<JobView, ApiError> {
        let src = device_source(device);
        let media = Arc::clone(self.modes.media());
        let opts = speech_options(&r, model_ref(r.model.clone())?);
        let (job, req) = self
            .modes
            .create_speech(&r.input, &opts, Some(&src))
            .map_err(api_err)?;
        let id = job.id;
        tokio::spawn(async move { media.run_tts(id, req).await });
        Ok(job_view(&job))
    }

    fn voices(&self) -> Vec<Voice> {
        Voices::new(self.modes.db())
            .list()
            .unwrap_or_default()
            .into_iter()
            .map(|v| Voice {
                id: v.id,
                name: v.name,
                language: v.language,
            })
            .collect()
    }

    fn gallery(&self, limit: u32) -> Vec<GalleryItem> {
        Jobs::new(self.modes.db())
            .list(&JobFilter {
                done_only: true,
                media_only: true,
                limit: Some(limit),
                ..Default::default()
            })
            .unwrap_or_default()
            .into_iter()
            .map(|j| GalleryItem {
                job_id: j.id,
                kind: j.kind.as_str().to_owned(),
                files: gallery_files(&j).len(),
                text: j.text.chars().take(500).collect(),
                params: reuse_params(&j),
                model: j.model_name,
                created_at: j.created_at,
            })
            .collect()
    }

    fn gallery_file(&self, job_id: i64, index: usize) -> Option<PathBuf> {
        let job = Jobs::new(self.modes.db()).get(job_id).ok()??;
        let root = self.modes.media().outputs_root();
        gallery_files(&job)
            .into_iter()
            .nth(index)
            .filter(|p| p.starts_with(&root))
    }

    fn delete_gallery_item(&self, job_id: i64) -> Result<bool, ApiError> {
        // Only what the gallery shows (finished media results), never a running job.
        let shown = Jobs::new(self.modes.db())
            .list(&JobFilter {
                done_only: true,
                media_only: true,
                ..Default::default()
            })
            .map_err(|e| ApiError::new(500, "error", e.to_string()))?
            .iter()
            .any(|j| j.id == job_id);
        if !shown {
            return Ok(false);
        }
        self.modes
            .media()
            .delete(job_id)
            .map_err(|e| ApiError::new(500, "error", e.to_string()))
    }

    fn upload_dir(&self) -> PathBuf {
        self.modes.media().data_dir().join("tmp").join("phone")
    }

    fn thumb_dir(&self) -> PathBuf {
        self.modes.media().data_dir().join("cache").join("thumbs")
    }
}

/// Asks the user whether an MCP client may use Lokalomat.
pub trait ConsentPrompt: Send + Sync + 'static {
    /// `true` when the user allowed it. Waits for the answer.
    fn ask(
        &self,
        caller: &lokalsi_api_gateway::openai::Caller,
        client: &crate::media_server::McpClientInfo,
    ) -> BoxFut<'_, bool>;
}

/// The media endpoints of the local server on top of the app's media modes
/// ([`ProServerBackend`]); join it to the server with [`Self::extension`].
pub struct MediaServer {
    pub(crate) modes: Arc<MediaModes>,
    pub(crate) resolver: Arc<dyn ModelResolver>,
    /// The saved automations the MCP tool `run_pipeline` runs (ADR 0033, 0057).
    pub(crate) pipelines: Option<Arc<AutomationRunner>>,
    /// Asks the user about a new MCP client (ADR 0034); without it every key may use MCP.
    pub(crate) consent: Option<Arc<dyn ConsentPrompt>>,
}

impl MediaServer {
    pub fn new(modes: Arc<MediaModes>, resolver: Arc<dyn ModelResolver>) -> Arc<Self> {
        Arc::new(MediaServer {
            modes,
            resolver,
            pipelines: None,
            consent: None,
        })
    }

    /// [`Self::new`] with pipelines for MCP clients.
    pub fn with_pipelines(
        modes: Arc<MediaModes>,
        resolver: Arc<dyn ModelResolver>,
        pipelines: Arc<AutomationRunner>,
    ) -> Arc<Self> {
        Arc::new(MediaServer {
            modes,
            resolver,
            pipelines: Some(pipelines),
            consent: None,
        })
    }

    /// [`Self::with_pipelines`] where a new MCP client has to be allowed by the user.
    pub fn with_consent(
        modes: Arc<MediaModes>,
        resolver: Arc<dyn ModelResolver>,
        pipelines: Arc<AutomationRunner>,
        consent: Arc<dyn ConsentPrompt>,
    ) -> Arc<Self> {
        Arc::new(MediaServer {
            modes,
            resolver,
            pipelines: Some(pipelines),
            consent: Some(consent),
        })
    }

    /// The media endpoints, models and MCP as a server extension.
    pub fn extension(self: &Arc<Self>) -> Arc<dyn lokalsi_api_gateway::openai::ServerExtension> {
        let backend: Arc<dyn ProServerBackend> = self.clone();
        crate::media_server::MediaServerExtension::new(backend)
    }

    /// Every model the server lists, built-in slots and media slots.
    fn all_models(&self) -> Vec<lokalsi_api_gateway::openai::ServedModel> {
        use lokalsi_api_gateway::openai::Slot;
        let r = self.resolver.as_ref();
        let mut all = served(r, Modality::Llm, Slot::Chat);
        all.extend(served(r, Modality::Decision, Slot::Decision));
        all.extend(ProServerBackend::models(self));
        all
    }
}

/// Cancels a pipeline run when the request that started it goes away.
struct CancelRun(Arc<AutomationRunner>, i64);

impl Drop for CancelRun {
    fn drop(&mut self) {
        self.0.cancel(self.1);
    }
}

fn kind_name(kind: lokalsi_automations::NodeKind) -> String {
    serde_json::to_value(kind)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn type_name(ty: lokalsi_automations::SocketType) -> String {
    serde_json::to_value(ty)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// Values of the input nodes from an MCP call: `inputs` by node id or label,
/// then `text` for the first text input and `file` for the first audio input
/// that are still empty.
fn call_inputs(
    automation: &lokalsi_automations::Automation,
    call: &crate::media_server::PipelineCall,
) -> std::collections::BTreeMap<String, lokalsi_automations::InputValue> {
    use lokalsi_automations::{InputValue, NodeKind};
    let mut out = std::collections::BTreeMap::new();
    for node in automation.graph.inputs() {
        let given = call.inputs.iter().find(|(k, _)| {
            *k == &node.id
                || node
                    .label
                    .as_deref()
                    .is_some_and(|l| l.trim().eq_ignore_ascii_case(k.trim()))
        });
        if let Some((_, v)) = given {
            let value = match (node.kind, v) {
                (NodeKind::InputNumber, v) => InputValue {
                    number: v.as_f64().or_else(|| v.as_str()?.trim().parse().ok()),
                    ..InputValue::default()
                },
                (_, serde_json::Value::String(t)) => InputValue {
                    text: Some(t.clone()),
                    ..InputValue::default()
                },
                (_, v) => InputValue {
                    text: Some(v.to_string()),
                    ..InputValue::default()
                },
            };
            out.insert(node.id.clone(), value);
        }
    }
    let first_free = |kind: NodeKind, out: &std::collections::BTreeMap<String, InputValue>| {
        automation
            .graph
            .inputs()
            .into_iter()
            .find(|n| n.kind == kind && !out.contains_key(&n.id))
            .map(|n| n.id.clone())
    };
    if let Some(text) = &call.text
        && let Some(id) = first_free(NodeKind::InputText, &out)
    {
        out.insert(
            id,
            InputValue {
                text: Some(text.clone()),
                ..InputValue::default()
            },
        );
    }
    if let Some(file) = &call.file
        && let Some(id) = first_free(NodeKind::InputAudio, &out)
    {
        out.insert(
            id,
            InputValue {
                file: Some(file.clone()),
                ..InputValue::default()
            },
        );
    }
    out
}

/// Runs `work` in its own task (the job is cancelled when the client goes away).
async fn detached_oa<T: Send + 'static>(
    work: impl FnOnce(CancellationToken) -> BoxFut<'static, Result<T, ModeError>> + Send + 'static,
) -> Result<T, lokalsi_api_gateway::openai::OaError> {
    let token = CancellationToken::new();
    let _guard = token.clone().drop_guard();
    tokio::spawn(work(token))
        .await
        .map_err(|e| {
            lokalsi_api_gateway::openai::OaError::new(500, "api_error", "error", e.to_string())
        })?
        .map_err(server_err)
}

/// A model id from a request as a reference; an unknown one is a 404 that
/// names the valid ones.
fn requested_ref(
    known: &[lokalsi_api_gateway::openai::ServedModel],
    slot: lokalsi_api_gateway::openai::Slot,
    id: Option<String>,
) -> Result<Option<ModelRef>, lokalsi_api_gateway::openai::OaError> {
    let Some(id) = id else { return Ok(None) };
    match split_model_id(&id) {
        Some((model_id, variant_id)) if known.iter().any(|m| m.id == id && m.slot == slot) => {
            Ok(Some(ModelRef {
                model_id,
                variant_id,
            }))
        }
        _ => Err(lokalsi_api_gateway::openai::OaError::new(
            404,
            "invalid_request_error",
            "model_not_found",
            format!("No model \"{id}\" here. See GET /v1/models."),
        )),
    }
}

fn server_source() -> serde_json::Value {
    json!({ "server": true })
}

impl ProServerBackend for MediaServer {
    fn models(&self) -> Vec<lokalsi_api_gateway::openai::ServedModel> {
        use lokalsi_api_gateway::openai::Slot;
        let r = self.resolver.as_ref();
        let mut all = served(r, Modality::Image, Slot::Image);
        all.extend(served(r, Modality::Stt, Slot::Stt));
        all.extend(served(r, Modality::Tts, Slot::Tts));
        all.extend(served(r, Modality::Music, Slot::Music));
        all
    }

    fn image(
        &self,
        params: crate::media_server::ImageParams,
    ) -> BoxFut<'_, Result<Vec<PathBuf>, lokalsi_api_gateway::openai::OaError>> {
        let modes = Arc::clone(&self.modes);
        let model = requested_ref(
            &self.all_models(),
            lokalsi_api_gateway::openai::Slot::Image,
            params.model.clone(),
        );
        Box::pin(async move {
            let model = model?;
            detached_oa(move |cancel| {
                Box::pin(async move {
                    let job = modes
                        .image(
                            &params.prompt,
                            params.aspect.as_deref(),
                            model.as_ref(),
                            Some(&server_source()),
                            &mut (),
                            &cancel,
                        )
                        .await?;
                    Ok(files_with(&job, "png"))
                })
            })
            .await
        })
    }

    fn speak(
        &self,
        params: crate::media_server::SpeechParams,
    ) -> BoxFut<'_, Result<PathBuf, lokalsi_api_gateway::openai::OaError>> {
        let modes = Arc::clone(&self.modes);
        let model = requested_ref(
            &self.all_models(),
            lokalsi_api_gateway::openai::Slot::Tts,
            params.model.clone(),
        );
        // A voice by id or name; the OpenAI names (`alloy`...) match nothing: default voice.
        let voice_id = params.voice.as_deref().and_then(|v| {
            let voices = Voices::new(modes.db()).list().unwrap_or_default();
            v.parse::<i64>()
                .ok()
                .and_then(|id| voices.iter().find(|x| x.id == id))
                .or_else(|| voices.iter().find(|x| x.name.eq_ignore_ascii_case(v)))
                .map(|x| x.id)
        });
        Box::pin(async move {
            let model = model?;
            detached_oa(move |cancel| {
                Box::pin(async move {
                    let opts = SpeechOptions {
                        language: params.language,
                        voice_id,
                        model,
                        ..Default::default()
                    };
                    let job = modes
                        .speak(
                            &params.input,
                            &opts,
                            Some(&server_source()),
                            &mut (),
                            &cancel,
                        )
                        .await?;
                    files_with(&job, "wav")
                        .into_iter()
                        .next()
                        .ok_or_else(|| ModeError::new("no_result", "no audio"))
                })
            })
            .await
        })
    }

    fn transcribe(
        &self,
        params: crate::media_server::TranscribeParams,
    ) -> BoxFut<'_, Result<Transcription, lokalsi_api_gateway::openai::OaError>> {
        let modes = Arc::clone(&self.modes);
        let model = requested_ref(
            &self.all_models(),
            lokalsi_api_gateway::openai::Slot::Stt,
            params.model.clone(),
        );
        Box::pin(async move {
            let model = model?;
            detached_oa(move |cancel| {
                Box::pin(async move {
                    let job = modes
                        .transcribe(
                            params.path,
                            params.language,
                            model.as_ref(),
                            Some(&server_source()),
                            &mut (),
                            &cancel,
                        )
                        .await?;
                    let segments: Vec<lokalsi_core::transcript::Segment> =
                        serde_json::from_value(job.outputs["segments"].clone()).unwrap_or_default();
                    Ok(Transcription {
                        text: job.text.clone(),
                        language: job.outputs["language"].as_str().map(str::to_owned),
                        segments: segments
                            .into_iter()
                            .map(|s| Segment {
                                start_ms: s.start_ms,
                                end_ms: s.end_ms,
                                text: s.text,
                            })
                            .collect(),
                        job_id: Some(job.id),
                    })
                })
            })
            .await
        })
    }

    fn mcp_access(
        &self,
        caller: &lokalsi_api_gateway::openai::Caller,
        client: Option<crate::media_server::McpClientInfo>,
    ) -> BoxFut<'_, crate::media_server::McpAccess> {
        use crate::media_server::McpAccess;
        let caller = caller.clone();
        Box::pin(async move {
            let Some(prompt) = self.consent.as_ref() else {
                return McpAccess::Allowed;
            };
            let clients = lokalsi_core::mcp_clients::McpClients::new(self.modes.db());
            let Some(client) = client else {
                return match clients.has_access(&caller.key_id) {
                    Ok(true) => {
                        let _ = clients.seen(&caller.key_id);
                        McpAccess::Allowed
                    }
                    _ => McpAccess::Denied(
                        "No permission. Connect again and allow it in Lubito.".into(),
                    ),
                };
            };
            if clients
                .is_known(&caller.key_id, &client.name)
                .unwrap_or(false)
            {
                let _ = clients.allow(&caller.key_id, &client.name, client.version.as_deref());
                return McpAccess::Allowed;
            }
            if prompt.ask(&caller, &client).await {
                match clients.allow(&caller.key_id, &client.name, client.version.as_deref()) {
                    Ok(()) => McpAccess::Allowed,
                    Err(e) => {
                        tracing::error!(error = %e, "cannot remember an allowed MCP client");
                        McpAccess::Denied("Lubito could not save the permission.".into())
                    }
                }
            } else {
                McpAccess::Denied("The user did not allow this program in Lubito.".into())
            }
        })
    }

    fn music(
        &self,
        params: crate::media_server::MusicParams,
    ) -> BoxFut<'_, Result<Vec<PathBuf>, lokalsi_api_gateway::openai::OaError>> {
        let modes = Arc::clone(&self.modes);
        let model = requested_ref(
            &self.all_models(),
            lokalsi_api_gateway::openai::Slot::Music,
            params.model.clone(),
        );
        Box::pin(async move {
            let model = model?;
            detached_oa(move |cancel| {
                Box::pin(async move {
                    let song = SongOptions {
                        caption: params.caption,
                        lyrics: params.lyrics,
                        language: params.language,
                        duration: params.duration,
                        model,
                        seed: None,
                    };
                    let job = modes
                        .music(&song, Some(&server_source()), &mut (), &cancel)
                        .await?;
                    Ok(gallery_files(&job))
                })
            })
            .await
        })
    }

    fn decide(
        &self,
        params: crate::media_server::DecideParams,
    ) -> BoxFut<'_, Result<serde_json::Value, lokalsi_api_gateway::openai::OaError>> {
        let modes = Arc::clone(&self.modes);
        let model = requested_ref(
            &self.all_models(),
            lokalsi_api_gateway::openai::Slot::Decision,
            params.model.clone(),
        );
        Box::pin(async move {
            let model = model?;
            let questions: Vec<lokalsi_core::decisions::Question> =
                serde_json::from_value(params.questions).map_err(|e| {
                    lokalsi_api_gateway::openai::OaError::new(
                        400,
                        "invalid_request_error",
                        "invalid_questions",
                        format!("The questions are not valid: {e}."),
                    )
                })?;
            detached_oa(move |cancel| {
                Box::pin(async move {
                    let (_job, decision) = modes
                        .decide(&params.state, questions, model.as_ref(), &mut (), &cancel)
                        .await?;
                    Ok(serde_json::to_value(decision).unwrap_or_default())
                })
            })
            .await
        })
    }

    fn pipelines(&self) -> Vec<crate::media_server::PipelineInfo> {
        use lokalsi_automations::{Automations, input_sockets, order, output_socket};
        if self.pipelines.is_none() {
            return Vec::new();
        }
        Automations::new(self.modes.db())
            .list()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|a| {
                let g = &a.graph;
                let inputs: Vec<crate::media_server::PipelineInput> = g
                    .inputs()
                    .into_iter()
                    .filter_map(|n| {
                        Some(crate::media_server::PipelineInput {
                            id: n.id.clone(),
                            name: n.label.clone().unwrap_or_else(|| n.id.clone()),
                            r#type: type_name(output_socket(n.kind)?.ty),
                        })
                    })
                    .collect();
                let join = |v: Vec<String>, none: &str| {
                    if v.is_empty() {
                        none.to_owned()
                    } else {
                        v.join("+")
                    }
                };
                let steps = order(g)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|i| &g.nodes[i])
                    .filter(|n| !n.kind.is_input())
                    .map(|n| {
                        let extra = input_sockets(n).len() > 1
                            && g.wires.iter().filter(|w| w.to.node == n.id).count() > 1;
                        let name = kind_name(n.kind);
                        if extra { format!("{name}*") } else { name }
                    })
                    .collect();
                Some(crate::media_server::PipelineInfo {
                    id: a.id?,
                    input: join(inputs.iter().map(|i| i.r#type.clone()).collect(), "none"),
                    output: join(
                        g.results()
                            .iter()
                            .filter_map(|n| output_socket(n.kind).map(|s| type_name(s.ty)))
                            .collect(),
                        "",
                    ),
                    steps,
                    inputs,
                    name: a.name,
                })
            })
            .collect()
    }

    fn run_pipeline(
        &self,
        call: crate::media_server::PipelineCall,
    ) -> BoxFut<
        '_,
        Result<crate::media_server::PipelineOutcome, lokalsi_api_gateway::openai::OaError>,
    > {
        use lokalsi_api_gateway::openai::OaError;
        use lokalsi_automations::{AutomationRuns, Automations};
        use lokalsi_core::chats::MessageStatus as Status;
        Box::pin(async move {
            let runner = self.pipelines.clone().ok_or_else(|| {
                OaError::new(
                    501,
                    "api_error",
                    "not_supported",
                    "Pipelines are not available here.",
                )
            })?;
            let all = Automations::new(self.modes.db()).list().unwrap_or_default();
            let wanted = call.pipeline.trim();
            let automation = all
                .into_iter()
                .find(|p| {
                    p.id.is_some_and(|id| id.to_string() == wanted)
                        || p.name.eq_ignore_ascii_case(wanted)
                })
                .ok_or_else(|| {
                    OaError::new(
                        404,
                        "invalid_request_error",
                        "pipeline_not_found",
                        format!("No pipeline \"{wanted}\". Use list_pipelines."),
                    )
                })?;
            let inputs = call_inputs(&automation, &call);
            let run = runner
                .start(&automation, inputs)
                .map_err(|e| match e.code.as_str() {
                    "pipeline_invalid" | "pipeline_missing_input" => OaError::new(
                        400,
                        "invalid_request_error",
                        &e.code,
                        format!("The pipeline cannot start ({}).", e.detail),
                    ),
                    _ => server_err(e),
                })?;
            let _cancel_on_drop = CancelRun(Arc::clone(&runner), run.id);
            while runner.is_running(run.id) {
                tokio::time::sleep(std::time::Duration::from_millis(400)).await;
            }
            let run = AutomationRuns::new(self.modes.db())
                .get(run.id)
                .ok()
                .flatten()
                .ok_or_else(|| {
                    OaError::new(500, "api_error", "run_lost", "The pipeline run was lost.")
                })?;
            let gate_stopped = run.nodes.values().any(|s| s.skipped);
            match run.status {
                Status::Done => {}
                Status::Cancelled => {
                    return Err(OaError::new(499, "api_error", "cancelled", "Cancelled."));
                }
                _ => {
                    let reason = run
                        .nodes
                        .values()
                        .find_map(|s| s.error.clone())
                        .or(run.error.clone())
                        .unwrap_or_default();
                    return Err(OaError::new(
                        500,
                        "api_error",
                        "pipeline_step_failed",
                        format!("The pipeline failed ({reason})."),
                    ));
                }
            }
            // Results: the outputs of the nodes no wire reads, in run order.
            let graph = &run.definition.graph;
            let results: Vec<_> = lokalsi_automations::order(graph)
                .unwrap_or_default()
                .into_iter()
                .map(|i| &graph.nodes[i])
                .filter(|n| graph.results().iter().any(|r| r.id == n.id))
                .filter_map(|n| run.nodes.get(&n.id)?.output.as_ref())
                .collect();
            Ok(crate::media_server::PipelineOutcome {
                text: results
                    .iter()
                    .map(|o| o.text.trim())
                    .filter(|t| !t.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n\n"),
                files: results.iter().flat_map(|o| o.files.clone()).collect(),
                completed: !gate_stopped,
            })
        })
    }

    fn upload_dir(&self) -> PathBuf {
        self.modes.media().data_dir().join("tmp").join("server")
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use lokalsi_api_gateway::api::{ImageRequest, MusicJobRequest};
    use lokalsi_api_gateway::openai::Caller;
    use lokalsi_core::db::Db;
    use lokalsi_engines::manifest::EngineManifest;
    use lokalsi_engines::modes::Resolved;
    use lokalsi_engines::queue::MediaEvents;
    use lokalsi_engines::scheduler::Scheduler;
    use lokalsi_engines::service::{EngineEvents, EngineService};
    use lokalsi_engines_media::media::MediaService;
    use lokalsi_engines_media::python::PythonEngine;

    use super::*;

    struct NoEvents;
    impl EngineEvents for NoEvents {}
    impl MediaEvents for NoEvents {}

    /// Nothing is installed.
    struct Empty;
    impl ModelResolver for Empty {
        fn resolve(
            &self,
            _: Modality,
            _: Option<&ModelRef>,
            _: bool,
        ) -> Result<Resolved, ModeError> {
            Err(ModeError::new("no_media_model", "none"))
        }
    }

    fn runner(dir: &Path) -> Arc<MediaModes> {
        let db = Arc::new(Db::open(&dir.join("app.db")).unwrap());
        let mk = |m: EngineManifest| {
            EngineService::new(
                m,
                db.clone(),
                reqwest::Client::new(),
                "windows-x64".into(),
                dir.join("engines"),
                &dir.join("logs"),
                Arc::new(NoEvents),
            )
        };
        let media = MediaService::new(
            db.clone(),
            mk(EngineManifest::whisper_cpp()),
            mk(EngineManifest::sd_cpp()),
            PythonEngine::new(
                db.clone(),
                reqwest::Client::new(),
                "windows-x64".into(),
                dir.join("engines"),
                &dir.join("logs"),
                Arc::new(NoEvents),
            ),
            Scheduler::new(),
            Arc::new(NoEvents),
            dir.to_path_buf(),
            dir.join("logs"),
        );
        MediaModes::with_media(
            db.clone(),
            media,
            mk(EngineManifest::llama_cpp()),
            Arc::new(Empty),
        )
    }

    /// Answers every question about a new MCP client the same way and counts them.
    struct Scripted {
        answer: bool,
        asked: std::sync::Mutex<Vec<String>>,
    }

    impl ConsentPrompt for Scripted {
        fn ask(&self, _: &Caller, client: &crate::media_server::McpClientInfo) -> BoxFut<'_, bool> {
            self.asked.lock().unwrap().push(client.name.clone());
            let answer = self.answer;
            Box::pin(async move { answer })
        }
    }

    #[tokio::test]
    async fn a_new_mcp_client_is_asked_about_once() {
        use crate::media_server::{McpAccess, McpClientInfo, ProServerBackend};
        let dir = tempfile::tempdir().unwrap();
        let modes = runner(dir.path());
        let (key, _) = lokalsi_core::api_keys::ApiKeys::new(modes.db())
            .create("Laptop", None)
            .unwrap();
        let caller = Caller {
            key_id: key.id.clone(),
            name: "Laptop".into(),
        };
        let info = |name: &str| McpClientInfo {
            name: name.into(),
            version: Some("1".into()),
        };
        let yes = Arc::new(Scripted {
            answer: true,
            asked: Default::default(),
        });
        let server = MediaServer {
            modes: Arc::clone(&modes),
            resolver: Arc::new(Empty),
            pipelines: None,
            consent: Some(yes.clone()),
        };
        // Nothing is allowed yet: later requests are refused, and nobody is asked for them.
        assert!(matches!(
            server.mcp_access(&caller, None).await,
            McpAccess::Denied(_)
        ));
        assert!(yes.asked.lock().unwrap().is_empty());
        // The first `initialize` asks; the next ones do not.
        assert_eq!(
            server.mcp_access(&caller, Some(info("claude-code"))).await,
            McpAccess::Allowed
        );
        assert_eq!(
            server.mcp_access(&caller, Some(info("claude-code"))).await,
            McpAccess::Allowed
        );
        assert_eq!(server.mcp_access(&caller, None).await, McpAccess::Allowed);
        assert_eq!(yes.asked.lock().unwrap().as_slice(), ["claude-code"]);
        // Another program with the same key is a new client.
        assert_eq!(
            server.mcp_access(&caller, Some(info("cursor"))).await,
            McpAccess::Allowed
        );
        assert_eq!(yes.asked.lock().unwrap().len(), 2);
        // Revoked: refused until it is asked about and allowed again.
        let clients = lokalsi_core::mcp_clients::McpClients::new(modes.db());
        clients.revoke(&key.id, "claude-code").unwrap();
        clients.revoke(&key.id, "cursor").unwrap();
        assert!(matches!(
            server.mcp_access(&caller, None).await,
            McpAccess::Denied(_)
        ));
        assert_eq!(
            server.mcp_access(&caller, Some(info("claude-code"))).await,
            McpAccess::Allowed
        );
        assert_eq!(yes.asked.lock().unwrap().len(), 3);

        // A "no" is refused and not remembered.
        let no = Arc::new(Scripted {
            answer: false,
            asked: Default::default(),
        });
        let server = MediaServer {
            modes: Arc::clone(&modes),
            resolver: Arc::new(Empty),
            pipelines: None,
            consent: Some(no.clone()),
        };
        clients.revoke(&key.id, "claude-code").unwrap();
        assert!(matches!(
            server.mcp_access(&caller, Some(info("claude-code"))).await,
            McpAccess::Denied(_)
        ));
        assert!(clients.list().unwrap().is_empty());
        // Without a prompt (the examples) everything is allowed.
        let open = MediaServer {
            modes,
            resolver: Arc::new(Empty),
            pipelines: None,
            consent: None,
        };
        assert_eq!(
            open.mcp_access(&caller, Some(info("x"))).await,
            McpAccess::Allowed
        );
    }

    #[tokio::test]
    async fn empty_requests_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let b = MediaPhone::new(runner(dir.path()), Arc::new(Empty));
        let e = b
            .start_music("phone", MusicJobRequest::default())
            .unwrap_err();
        assert_eq!((e.status, e.code.as_str()), (400, "empty"));
        let e = b
            .start_image(
                "phone",
                ImageRequest {
                    prompt: "  ".into(),
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert_eq!((e.status, e.code.as_str()), (400, "empty"));
        let e = b
            .start_music(
                "phone",
                MusicJobRequest {
                    caption: "x".repeat(2_001),
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert_eq!(e.code, "text_too_long");
        let e = b
            .start_speech(
                "phone",
                SpeechRequest {
                    input: " ".into(),
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert_eq!((e.status, e.code.as_str()), (400, "empty"));
        // Nothing to delete: the phone gets 404, no file is touched.
        assert!(!b.delete_gallery_item(12345).unwrap());
    }
}
