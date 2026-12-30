//! Media parts of the local server: images, speech, transcription,
//! songs, pipelines and the MCP endpoint. They join the server through
//! [`MediaServerExtension`] (a [`ServerExtension`]).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Extension, Json, Router};
use base64::Engine as _;
use serde::Serialize;
use serde_json::{Value, json};

use crate::mcp_server::FileRegistry;
use lokalsi_api_gateway::openai::{
    BoxFut, Caller, OaError, ServedModel, ServerExtension, Shared, bad_request, finish, parse_json,
    requested_model, text_field,
};

/// `POST /v1/images/generations` (ADR 0032).
#[derive(Debug, Clone)]
pub struct ImageParams {
    pub prompt: String,
    /// `1:1`, `3:4`, `4:3`, `16:9` or `9:16`.
    pub aspect: Option<String>,
    pub model: Option<String>,
}

/// `POST /v1/audio/speech`.
#[derive(Debug, Clone)]
pub struct SpeechParams {
    pub input: String,
    /// A voice from the library by name or id; anything else (the OpenAI names
    /// such as `alloy`) means the default voice.
    pub voice: Option<String>,
    pub language: Option<String>,
    pub model: Option<String>,
}

/// `POST /v1/audio/transcriptions`: the upload is already a file.
#[derive(Debug, Clone)]
pub struct TranscribeParams {
    pub path: PathBuf,
    pub language: Option<String>,
    pub model: Option<String>,
}

/// A song for the MCP tool `generate_music` (ADR 0033).
#[derive(Debug, Clone)]
pub struct MusicParams {
    pub caption: String,
    pub lyrics: String,
    pub language: Option<String>,
    /// Seconds.
    pub duration: Option<f32>,
    pub model: Option<String>,
}

/// Questions about a text for the MCP tool `decide`; `questions` has the JSON
/// of `lokalsi_core::decisions::Question`.
#[derive(Debug, Clone)]
pub struct DecideParams {
    pub state: String,
    pub questions: Value,
    pub model: Option<String>,
}

/// A saved pipeline as the MCP tools list it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PipelineInfo {
    pub id: i64,
    pub name: String,
    /// Types of the inputs joined with `+` (`text`, `audio`, `text+number`), or `none`.
    pub input: String,
    /// Types of the results joined with `+` (`text`, `audio`, `image`, `subtitles`).
    pub output: String,
    /// Node kinds in run order.
    pub steps: Vec<String>,
    /// The input nodes (ADR 0057): pass values by `name` or `id` in `inputs`.
    pub inputs: Vec<PipelineInput>,
}

/// One input of a saved automation as MCP lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PipelineInput {
    pub id: String,
    pub name: String,
    pub r#type: String,
}

#[derive(Debug, Clone)]
pub struct PipelineCall {
    /// Id or name.
    pub pipeline: String,
    pub text: Option<String>,
    pub file: Option<PathBuf>,
    /// Values of named inputs (node id or label → text or number).
    pub inputs: std::collections::BTreeMap<String, Value>,
}

/// What a finished pipeline run made.
#[derive(Debug, Clone, Default)]
pub struct PipelineOutcome {
    pub text: String,
    pub files: Vec<PathBuf>,
    /// `false` when a decision gate stopped the run on purpose.
    pub completed: bool,
}

/// An MCP client as it introduces itself in `initialize`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpClientInfo {
    pub name: String,
    pub version: Option<String>,
}

/// Whether a key may use MCP (ADR 0034).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpAccess {
    Allowed,
    /// Not allowed; the text says why, for the client.
    Denied(String),
}

/// What the media endpoints need from the app.
pub trait ProServerBackend: Send + Sync + 'static {
    /// Models of the extra slots (image, stt, tts, music).
    fn models(&self) -> Vec<ServedModel>;

    /// May `caller` use MCP? `client` is set at `initialize` (the app may ask the
    /// user then); for every later request it is `None`. Plain REST calls do not
    /// go through this.
    fn mcp_access(&self, caller: &Caller, client: Option<McpClientInfo>) -> BoxFut<'_, McpAccess>;

    /// Images as PNG files (the model is loaded and the engine installed on demand).
    fn image(&self, params: ImageParams) -> BoxFut<'_, Result<Vec<PathBuf>, OaError>>;

    /// Speech as a WAV file.
    fn speak(&self, params: SpeechParams) -> BoxFut<'_, Result<PathBuf, OaError>>;

    fn transcribe(
        &self,
        params: TranscribeParams,
    ) -> BoxFut<'_, Result<lokalsi_api_gateway::api::Transcription, OaError>>;

    /// A song as audio files (WAV, MP3 when encoding worked).
    fn music(&self, params: MusicParams) -> BoxFut<'_, Result<Vec<PathBuf>, OaError>>;

    /// The answers of a decision model, as the JSON of `Decision`.
    fn decide(&self, params: DecideParams) -> BoxFut<'_, Result<Value, OaError>>;

    fn pipelines(&self) -> Vec<PipelineInfo>;

    fn run_pipeline(&self, call: PipelineCall) -> BoxFut<'_, Result<PipelineOutcome, OaError>>;

    /// Where uploaded audio is put for the duration of a request.
    fn upload_dir(&self) -> PathBuf;
}

/// What the media handlers and the MCP endpoint work with.
pub struct StudioState {
    pub shared: Arc<Shared>,
    pub backend: Arc<dyn ProServerBackend>,
    /// Files MCP tools made, offered as resources (ADR 0033).
    pub files: Arc<FileRegistry>,
}

/// Adds the media endpoints, models and MCP to the local server.
pub struct MediaServerExtension {
    backend: Arc<dyn ProServerBackend>,
    files: Arc<FileRegistry>,
}

impl MediaServerExtension {
    pub fn new(backend: Arc<dyn ProServerBackend>) -> Arc<Self> {
        Arc::new(MediaServerExtension {
            backend,
            files: Arc::default(),
        })
    }

    fn state(&self, shared: Arc<Shared>) -> Arc<StudioState> {
        Arc::new(StudioState {
            shared,
            backend: Arc::clone(&self.backend),
            files: Arc::clone(&self.files),
        })
    }
}

impl ServerExtension for MediaServerExtension {
    fn models(&self) -> Vec<ServedModel> {
        self.backend.models()
    }

    fn v1_routes(&self, shared: Arc<Shared>) -> Router {
        Router::new()
            .route("/images/generations", post(images_generations))
            .route("/audio/speech", post(audio_speech))
            .route("/audio/transcriptions", post(audio_transcriptions))
            .with_state(self.state(shared))
    }

    fn root_routes(&self, shared: Arc<Shared>) -> Router {
        Router::new()
            .route(
                "/mcp",
                post(crate::mcp_server::post)
                    .get(crate::mcp_server::not_allowed)
                    .delete(crate::mcp_server::not_allowed),
            )
            .with_state(self.state(shared))
    }
}

/// The nearest aspect ratio the image engine knows for `"1024x768"`.
pub fn aspect_for_size(size: &str) -> Option<String> {
    let (w, h) = size.split_once(['x', 'X', '\u{d7}'])?;
    let (w, h): (f64, f64) = (w.trim().parse().ok()?, h.trim().parse().ok()?);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let ratio = w / h;
    let distance = |s: &str| {
        let (x, y) = s.split_once(':').unwrap_or(("1", "1"));
        let known = x.parse::<f64>().unwrap_or(1.0) / y.parse::<f64>().unwrap_or(1.0);
        (ratio.ln() - known.ln()).abs()
    };
    ["1:1", "4:3", "3:4", "16:9", "9:16"]
        .into_iter()
        .min_by(|a, b| distance(a).total_cmp(&distance(b)))
        .map(str::to_owned)
}

async fn images_generations(
    State(shared): State<Arc<StudioState>>,
    Extension(caller): Extension<Caller>,
    body: Bytes,
) -> Response {
    const PATH: &str = "/v1/images/generations";
    let started = Instant::now();
    let mut model = None;
    let result = async {
        let json = parse_json(&body)?;
        let prompt = text_field(&json, "prompt")
            .ok_or_else(|| bad_request("missing_prompt", "\"prompt\" is required."))?;
        if json
            .get("response_format")
            .and_then(Value::as_str)
            .is_some_and(|f| f != "b64_json")
        {
            return Err(bad_request(
                "unsupported_response_format",
                "Only response_format \"b64_json\" is supported.",
            ));
        }
        let n = json.get("n").and_then(Value::as_u64).unwrap_or(1);
        if !(1..=4).contains(&n) {
            return Err(bad_request("invalid_n", "\"n\" must be from 1 to 4."));
        }
        model = requested_model(&json);
        let aspect = text_field(&json, "size").and_then(|s| aspect_for_size(&s));
        let mut data = Vec::new();
        for _ in 0..n {
            let files = shared
                .backend
                .image(ImageParams {
                    prompt: prompt.clone(),
                    aspect: aspect.clone(),
                    model: model.clone(),
                })
                .await?;
            for f in files {
                let bytes = tokio::fs::read(&f).await.map_err(|e| {
                    tracing::error!(error = %e, "cannot read a generated image");
                    OaError::new(
                        500,
                        "api_error",
                        "read_failed",
                        "The image could not be read.",
                    )
                })?;
                data.push(
                    json!({ "b64_json": base64::engine::general_purpose::STANDARD.encode(bytes) }),
                );
            }
        }
        Ok(json!({ "created": lokalsi_core::db::now_secs(), "data": data }))
    }
    .await;
    match result {
        Ok(v) => {
            finish(&shared.shared, &caller, PATH, model, 200, started);
            Json(v).into_response()
        }
        Err(e) => {
            finish(&shared.shared, &caller, PATH, model, e.status, started);
            e.into_response()
        }
    }
}

async fn audio_speech(
    State(shared): State<Arc<StudioState>>,
    Extension(caller): Extension<Caller>,
    body: Bytes,
) -> Response {
    const PATH: &str = "/v1/audio/speech";
    let started = Instant::now();
    let mut model = None;
    let result = async {
        let json = parse_json(&body)?;
        let input = text_field(&json, "input")
            .ok_or_else(|| bad_request("missing_input", "\"input\" is required."))?;
        model = requested_model(&json);
        let wav = shared
            .backend
            .speak(SpeechParams {
                input,
                voice: text_field(&json, "voice"),
                language: text_field(&json, "language"),
                model: model.clone(),
            })
            .await?;
        tokio::fs::read(&wav).await.map_err(|e| {
            tracing::error!(error = %e, "cannot read generated speech");
            OaError::new(
                500,
                "api_error",
                "read_failed",
                "The audio could not be read.",
            )
        })
    }
    .await;
    match result {
        Ok(bytes) => {
            finish(&shared.shared, &caller, PATH, model, 200, started);
            // Always WAV, whatever `response_format` asks for (clients sniff the format).
            ([(header::CONTENT_TYPE, "audio/wav")], Body::from(bytes)).into_response()
        }
        Err(e) => {
            finish(&shared.shared, &caller, PATH, model, e.status, started);
            e.into_response()
        }
    }
}

/// The extension of an upload's file name, if it is a plain one.
pub(crate) fn upload_ext(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, e)| e)
        .filter(|e| !e.is_empty() && e.len() <= 5 && e.chars().all(|c| c.is_ascii_alphanumeric()))
        .map_or_else(|| "audio".into(), str::to_ascii_lowercase)
}

/// 12 hex characters for upload file names.
pub(crate) fn random_name() -> String {
    let mut b = [0u8; 6];
    let _ = getrandom::fill(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn form_text(text: Result<String, axum::extract::multipart::MultipartError>) -> Option<String> {
    text.ok()
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty())
}

async fn audio_transcriptions(
    State(shared): State<Arc<StudioState>>,
    Extension(caller): Extension<Caller>,
    mut form: axum::extract::Multipart,
) -> Response {
    const PATH: &str = "/v1/audio/transcriptions";
    let started = Instant::now();
    let mut model = None;
    let mut saved: Option<PathBuf> = None;
    let result = async {
        let mut language = None;
        let mut format = "json".to_owned();
        while let Some(field) = form
            .next_field()
            .await
            .map_err(|e| bad_request("invalid_form", e.to_string()))?
        {
            match field.name().unwrap_or_default().to_owned().as_str() {
                "file" => {
                    let ext = upload_ext(field.file_name().unwrap_or_default());
                    let bytes = field
                        .bytes()
                        .await
                        .map_err(|e| bad_request("invalid_form", e.to_string()))?;
                    if bytes.is_empty() {
                        return Err(bad_request("empty_file", "The audio file is empty."));
                    }
                    let dir = shared.backend.upload_dir();
                    let path = dir.join(format!("server-{}.{ext}", random_name()));
                    let target = path.clone();
                    saved = Some(path);
                    tokio::task::spawn_blocking(move || {
                        std::fs::create_dir_all(&dir)?;
                        std::fs::write(&target, &bytes)
                    })
                    .await
                    .map_err(|e| OaError::new(500, "api_error", "write_failed", e.to_string()))?
                    .map_err(|e| OaError::new(500, "api_error", "write_failed", e.to_string()))?;
                }
                "model" => {
                    model = form_text(field.text().await).filter(|m| m != "default");
                }
                "language" => language = form_text(field.text().await),
                "response_format" => {
                    if let Some(f) = form_text(field.text().await) {
                        format = f;
                    }
                }
                _ => {}
            }
        }
        let path = saved
            .clone()
            .ok_or_else(|| bad_request("missing_file", "\"file\" is required."))?;
        if !["json", "text", "srt", "vtt", "verbose_json"].contains(&format.as_str()) {
            return Err(bad_request(
                "unsupported_response_format",
                "response_format: json, text, srt, vtt or verbose_json.",
            ));
        }
        let t = shared
            .backend
            .transcribe(TranscribeParams {
                path,
                language,
                model: model.clone(),
            })
            .await?;
        Ok((t, format))
    }
    .await;
    if let Some(path) = saved {
        let _ = tokio::fs::remove_file(path).await;
    }
    match result {
        Ok((t, format)) => {
            finish(&shared.shared, &caller, PATH, model, 200, started);
            let cues: Vec<lokalsi_core::transcript::Segment> = t
                .segments
                .iter()
                .map(|s| lokalsi_core::transcript::Segment {
                    start_ms: s.start_ms,
                    end_ms: s.end_ms,
                    text: s.text.clone(),
                })
                .collect();
            let plain = [(header::CONTENT_TYPE, "text/plain; charset=utf-8")];
            match format.as_str() {
                "text" => (plain, t.text).into_response(),
                "srt" => (plain, lokalsi_core::transcript::to_srt(&cues)).into_response(),
                "vtt" => (
                    [(header::CONTENT_TYPE, "text/vtt; charset=utf-8")],
                    lokalsi_core::transcript::to_vtt(&cues),
                )
                    .into_response(),
                "verbose_json" => Json(json!({
                    "task": "transcribe",
                    "language": t.language,
                    "text": t.text,
                    "segments": t.segments.iter().enumerate().map(|(i, s)| json!({
                        "id": i,
                        "start": s.start_ms as f64 / 1000.0,
                        "end": s.end_ms as f64 / 1000.0,
                        "text": s.text,
                    })).collect::<Vec<_>>(),
                }))
                .into_response(),
                _ => Json(json!({ "text": t.text })).into_response(),
            }
        }
        Err(e) => {
            finish(&shared.shared, &caller, PATH, model, e.status, started);
            e.into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Mutex;

    use lokalsi_api_gateway::openai::{
        Caller, OpenAiServer, ServedModel, ServerBackend, ServerConfig, Slot, UpstreamHandle,
    };
    use serde_json::json;
    use tokio_util::sync::CancellationToken;

    use super::*;

    /// Writes a file under the temp dir and returns its path.
    fn temp_file(name: &str, bytes: &[u8]) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("lokalsi-oa-test-{}-{name}", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        path
    }

    /// A backend with the media modes: records what the endpoints pass on.
    struct MediaFake {
        seen: Mutex<Vec<String>>,
    }

    impl ServerBackend for MediaFake {
        fn verify_key(&self, token: &str) -> Option<Caller> {
            (token == "lk-test.secret").then(|| Caller {
                key_id: "test".into(),
                name: "Test".into(),
            })
        }

        fn upstream(
            &self,
            _: Slot,
            _: Option<String>,
            _: CancellationToken,
        ) -> BoxFut<'_, Result<UpstreamHandle, OaError>> {
            Box::pin(async { Err(OaError::new(501, "api_error", "not_supported", "not here")) })
        }

        fn models(&self) -> Vec<ServedModel> {
            Vec::new()
        }
    }

    impl ProServerBackend for MediaFake {
        fn models(&self) -> Vec<ServedModel> {
            vec![
                ServedModel {
                    id: "qwen-image:q4".into(),
                    name: "Qwen Image".into(),
                    slot: Slot::Image,
                    default: true,
                },
                ServedModel {
                    id: "whisper:q5".into(),
                    name: "Whisper".into(),
                    slot: Slot::Stt,
                    default: true,
                },
            ]
        }

        fn mcp_access(&self, _: &Caller, _: Option<McpClientInfo>) -> BoxFut<'_, McpAccess> {
            Box::pin(async { McpAccess::Allowed })
        }

        fn music(&self, _: MusicParams) -> BoxFut<'_, Result<Vec<PathBuf>, OaError>> {
            Box::pin(async { Ok(Vec::new()) })
        }

        fn decide(&self, _: DecideParams) -> BoxFut<'_, Result<Value, OaError>> {
            Box::pin(async { Ok(Value::Null) })
        }

        fn pipelines(&self) -> Vec<PipelineInfo> {
            Vec::new()
        }

        fn run_pipeline(&self, _: PipelineCall) -> BoxFut<'_, Result<PipelineOutcome, OaError>> {
            Box::pin(async { Err(OaError::new(501, "api_error", "not_supported", "not here")) })
        }

        fn upload_dir(&self) -> PathBuf {
            std::env::temp_dir()
        }

        fn image(&self, p: ImageParams) -> BoxFut<'_, Result<Vec<PathBuf>, OaError>> {
            self.seen
                .lock()
                .unwrap()
                .push(format!("image {} {:?}", p.prompt, p.aspect));
            Box::pin(async { Ok(vec![temp_file("a.png", b"PNG1")]) })
        }

        fn speak(&self, p: SpeechParams) -> BoxFut<'_, Result<PathBuf, OaError>> {
            self.seen
                .lock()
                .unwrap()
                .push(format!("speak {} {:?}", p.input, p.voice));
            Box::pin(async { Ok(temp_file("a.wav", b"RIFFwav")) })
        }

        fn transcribe(
            &self,
            p: TranscribeParams,
        ) -> BoxFut<'_, Result<lokalsi_api_gateway::api::Transcription, OaError>> {
            let bytes = std::fs::read(&p.path).unwrap();
            self.seen.lock().unwrap().push(format!(
                "transcribe {} bytes ext {:?} lang {:?}",
                bytes.len(),
                p.path.extension(),
                p.language
            ));
            Box::pin(async {
                Ok(lokalsi_api_gateway::api::Transcription {
                    text: "Dzień dobry".into(),
                    language: Some("pl".into()),
                    segments: vec![lokalsi_api_gateway::api::Segment {
                        start_ms: 0,
                        end_ms: 1500,
                        text: "Dzień dobry".into(),
                    }],
                    job_id: None,
                })
            })
        }
    }

    fn multipart(fields: &[(&str, Option<&str>, &[u8])]) -> (String, Vec<u8>) {
        let boundary = "xBOUNDARYx";
        let mut body = Vec::new();
        for (name, file, data) in fields {
            body.extend_from_slice(
                format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"")
                    .as_bytes(),
            );
            if let Some(f) = file {
                body.extend_from_slice(
                    format!("; filename=\"{f}\"\r\nContent-Type: application/octet-stream")
                        .as_bytes(),
                );
            }
            body.extend_from_slice(b"\r\n\r\n");
            body.extend_from_slice(data);
            body.extend_from_slice(b"\r\n");
        }
        body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
        (format!("multipart/form-data; boundary={boundary}"), body)
    }

    #[test]
    fn sizes_map_to_known_aspects() {
        assert_eq!(aspect_for_size("1024x1024").as_deref(), Some("1:1"));
        assert_eq!(aspect_for_size("1792x1024").as_deref(), Some("16:9"));
        assert_eq!(aspect_for_size("1024x1792").as_deref(), Some("9:16"));
        assert_eq!(aspect_for_size("800x600").as_deref(), Some("4:3"));
        assert_eq!(aspect_for_size("nonsense"), None);
        assert_eq!(aspect_for_size("0x10"), None);
    }

    #[tokio::test]
    async fn media_endpoints_follow_the_openai_shapes() {
        let backend = Arc::new(MediaFake {
            seen: Mutex::new(Vec::new()),
        });
        let server = OpenAiServer::start(
            &ServerConfig {
                bind: "127.0.0.1".parse().unwrap(),
                port: 0,
            },
            backend.clone(),
            Some(MediaServerExtension::new(backend.clone())),
        )
        .await
        .unwrap();
        let base = format!("http://{}", server.addr());
        let http = reqwest::Client::new();
        let key = "lk-test.secret";

        // The key is checked on every media endpoint.
        for path in [
            "/v1/images/generations",
            "/v1/audio/speech",
            "/v1/audio/transcriptions",
        ] {
            let r = http
                .post(format!("{base}{path}"))
                .json(&json!({}))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), 401, "{path}");
        }

        // Images: b64_json, size mapped to an aspect, n images.
        let r = http
            .post(format!("{base}/v1/images/generations"))
            .bearer_auth(key)
            .json(&json!({"prompt": "latarnia", "size": "1792x1024", "n": 2}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        let v: Value = r.json().await.unwrap();
        assert_eq!(v["data"].as_array().unwrap().len(), 2);
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(v["data"][0]["b64_json"].as_str().unwrap())
                .unwrap(),
            b"PNG1"
        );
        let r = http
            .post(format!("{base}/v1/images/generations"))
            .bearer_auth(key)
            .json(&json!({"prompt": "x", "response_format": "url"}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 400);
        let e: Value = r.json().await.unwrap();
        assert_eq!(e["error"]["code"], "unsupported_response_format");
        let r = http
            .post(format!("{base}/v1/images/generations"))
            .bearer_auth(key)
            .json(&json!({"n": 1}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 400);

        // Speech: WAV bytes, the voice name is passed on.
        let r = http
            .post(format!("{base}/v1/audio/speech"))
            .bearer_auth(key)
            .json(&json!({"input": "Dzień dobry", "voice": "alloy", "response_format": "mp3"}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        assert_eq!(r.headers()[header::CONTENT_TYPE], "audio/wav");
        assert_eq!(r.bytes().await.unwrap().as_ref(), b"RIFFwav");

        // Transcription: multipart upload, every response format.
        let upload = |format: Option<&str>| {
            let mut fields: Vec<(&str, Option<&str>, &[u8])> = vec![
                ("file", Some("nagranie.M4A"), b"12345" as &[u8]),
                ("language", None, b"pl"),
            ];
            if let Some(f) = format {
                fields.push(("response_format", None, f.as_bytes()));
            }
            multipart(&fields)
        };
        let post = |format: Option<&str>| {
            let (ct, body) = upload(format);
            http.post(format!("{base}/v1/audio/transcriptions"))
                .bearer_auth(key)
                .header(header::CONTENT_TYPE, ct)
                .body(body)
                .send()
        };
        let v: Value = post(None).await.unwrap().json().await.unwrap();
        assert_eq!(v["text"], "Dzień dobry");
        assert_eq!(
            post(Some("text")).await.unwrap().text().await.unwrap(),
            "Dzień dobry"
        );
        let srt = post(Some("srt")).await.unwrap().text().await.unwrap();
        assert!(srt.contains("00:00:00,000 --> 00:00:01,500"), "{srt}");
        let vtt = post(Some("vtt")).await.unwrap().text().await.unwrap();
        assert!(vtt.starts_with("WEBVTT"), "{vtt}");
        let v: Value = post(Some("verbose_json"))
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(v["segments"][0]["end"], 1.5);
        assert_eq!(post(Some("lrc")).await.unwrap().status(), 400);
        let (ct, body) = multipart(&[("language", None, b"pl")]);
        let r = http
            .post(format!("{base}/v1/audio/transcriptions"))
            .bearer_auth(key)
            .header(header::CONTENT_TYPE, ct)
            .body(body)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 400, "a request without a file");

        let seen = backend.seen.lock().unwrap().clone();
        assert!(
            seen.contains(&"image latarnia Some(\"16:9\")".to_string()),
            "{seen:?}"
        );
        assert!(
            seen.contains(&"speak Dzień dobry Some(\"alloy\")".to_string()),
            "{seen:?}"
        );
        assert!(
            seen.iter()
                .any(|s| s.starts_with("transcribe 5 bytes ext Some(\"m4a\") lang Some(\"pl\")")),
            "{seen:?}"
        );
        // Uploads are removed again.
        let leftover = std::fs::read_dir(std::env::temp_dir())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("server-"))
            .count();
        assert_eq!(leftover, 0);
        // The log has one line per request and no content.
        let log = server.log();
        assert!(
            log.iter()
                .any(|l| l.path == "/v1/audio/transcriptions" && l.status == 200)
        );
        assert!(
            log.iter()
                .any(|l| l.path == "/v1/images/generations" && l.status == 400)
        );
    }
}
