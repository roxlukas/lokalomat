//! Lokalomat as a Model Context Protocol server (PRD §15 point 15, ADR 0033).
//!
//! Streamable HTTP on the local server: `POST /mcp` takes JSON-RPC messages and
//! answers with plain JSON (no event stream, no session), with the same access
//! keys as `/v1`. The tools are the app's modes: chat, images, speech,
//! transcription, songs, decisions and pipelines. Files the tools make
//! (images, speech, songs, pipeline results) are offered as MCP resources
//! with metadata; an image also comes back inline so the client can look at it.
//!
//! Logging never holds prompts, answers or file contents.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use base64::Engine as _;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::media_server::{
    DecideParams, ImageParams, McpAccess, McpClientInfo, MusicParams, PipelineCall, SpeechParams,
    StudioState, TranscribeParams, aspect_for_size, random_name, upload_ext,
};
use lokalsi_api_gateway::openai::{
    Caller, OaError, Slot, bad_request, finish, requested_model, text_field,
};

/// Protocol versions the server speaks, newest first.
const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
/// Files kept as resources (the oldest are forgotten).
const MAX_FILES: usize = 100;
/// Largest image sent inline next to its resource link.
const MAX_INLINE_IMAGE: u64 = 4 * 1024 * 1024;
/// Largest file `resources/read` returns.
const MAX_READ: u64 = 128 * 1024 * 1024;

const INSTRUCTIONS: &str = "Lubito runs AI models on this computer, offline. \
Use chat for text, generate_image for pictures, speak for speech, transcribe for recordings, \
generate_music for songs, decide for typed answers with probabilities and run_pipeline for saved \
pipelines. Call list_models first when you need a specific model. \
Files come back as resources (lokalomat://file/…): read them with resources/read. \
The first call of a mode can take minutes: the engine and the model are installed and loaded on demand.";

// --- files as resources ----------------------------------------------------------

#[derive(Debug, Clone)]
struct FileEntry {
    id: String,
    /// Key id of the client that made the file; nobody else sees it.
    owner: String,
    path: PathBuf,
    name: String,
    mime: &'static str,
    kind: &'static str,
    description: String,
    model: Option<String>,
    size: u64,
    created_at: i64,
}

impl FileEntry {
    fn uri(&self) -> String {
        format!("lokalomat://file/{}", self.id)
    }

    /// The resource as `resources/list` and a `resource_link` describe it.
    fn describe(&self) -> Value {
        json!({
            "uri": self.uri(),
            "name": self.name,
            "title": self.description,
            "description": self.description,
            "mimeType": self.mime,
            "size": self.size,
            "_meta": {
                "kind": self.kind,
                "model": self.model,
                "createdAt": self.created_at,
            },
        })
    }
}

/// The files MCP tools made during this run of the app.
#[derive(Default)]
pub struct FileRegistry {
    files: Mutex<VecDeque<FileEntry>>,
}

impl FileRegistry {
    fn add(&self, entry: FileEntry) {
        let mut files = self.files.lock().unwrap_or_else(|p| p.into_inner());
        if files.len() >= MAX_FILES {
            files.pop_front();
        }
        files.push_back(entry);
    }

    fn list(&self, owner: &str) -> Vec<FileEntry> {
        let files = self.files.lock().unwrap_or_else(|p| p.into_inner());
        files
            .iter()
            .rev()
            .filter(|f| f.owner == owner)
            .cloned()
            .collect()
    }

    fn get(&self, owner: &str, uri: &str) -> Option<FileEntry> {
        let id = uri.strip_prefix("lokalomat://file/")?;
        let files = self.files.lock().unwrap_or_else(|p| p.into_inner());
        files
            .iter()
            .find(|f| f.id == id && f.owner == owner)
            .cloned()
    }
}

fn mime_of(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("png") => "image/png",
        Some("wav") => "audio/wav",
        Some("mp3") => "audio/mpeg",
        Some("srt") => "application/x-subrip",
        _ => "application/octet-stream",
    }
}

/// Registers a file and returns its entry.
async fn offer(
    shared: &StudioState,
    caller: &Caller,
    path: PathBuf,
    kind: &'static str,
    description: String,
    model: Option<String>,
) -> Result<FileEntry, OaError> {
    let size = tokio::fs::metadata(&path)
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "cannot read the size of a generated file");
            OaError::new(
                500,
                "api_error",
                "read_failed",
                "The file could not be read.",
            )
        })?
        .len();
    let id = random_name();
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("bin")
        .to_owned();
    let entry = FileEntry {
        name: format!("{kind}-{id}.{ext}"),
        id,
        owner: caller.key_id.clone(),
        mime: mime_of(&path),
        path,
        kind,
        description,
        model,
        size,
        created_at: lokalsi_core::db::now_secs(),
    };
    shared.files.add(entry.clone());
    Ok(entry)
}

fn text(s: impl Into<String>) -> Value {
    json!({ "type": "text", "text": s.into() })
}

fn link(entry: &FileEntry) -> Value {
    let mut v = entry.describe();
    v["type"] = json!("resource_link");
    if let Some(o) = v.as_object_mut() {
        o.remove("_meta");
    }
    v
}

/// The blocks that show a file to the client: the link, plus the picture itself
/// when it is small enough.
async fn show(entry: &FileEntry) -> Vec<Value> {
    let mut out = Vec::new();
    if entry.mime == "image/png"
        && entry.size <= MAX_INLINE_IMAGE
        && let Ok(bytes) = tokio::fs::read(&entry.path).await
    {
        out.push(json!({
            "type": "image",
            "data": base64::engine::general_purpose::STANDARD.encode(bytes),
            "mimeType": entry.mime,
        }));
    }
    out.push(link(entry));
    out
}

// --- JSON-RPC plumbing ---------------------------------------------------------------

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn rpc_result(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

/// `GET` and `DELETE /mcp`: there is no event stream and no session to end.
pub(crate) async fn not_allowed() -> Response {
    (
        StatusCode::METHOD_NOT_ALLOWED,
        [(header::ALLOW, "POST")],
        "Use POST.",
    )
        .into_response()
}

/// Browsers are not MCP clients: refuse a page from another site (DNS rebinding).
fn origin_ok(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else {
        return true;
    };
    let rest = origin.split_once("://").map_or(origin, |(_, r)| r);
    let host = if rest.starts_with('[') {
        rest.split_once(']')
            .map_or(rest, |(h, _)| &rest[..=h.len()])
    } else {
        rest.split([':', '/']).next().unwrap_or(rest)
    };
    matches!(host, "localhost" | "127.0.0.1" | "[::1]")
}

pub(crate) async fn post(
    State(shared): State<Arc<StudioState>>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !origin_ok(&headers) {
        return (
            StatusCode::FORBIDDEN,
            Json(rpc_error(
                Value::Null,
                -32600,
                "Requests from web pages are refused.",
            )),
        )
            .into_response();
    }
    let parsed: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(rpc_error(Value::Null, -32700, "The body is not JSON.")),
            )
                .into_response();
        }
    };
    match parsed {
        Value::Array(items) => {
            let mut out = Vec::new();
            for item in items {
                if let Some(r) = handle(&shared, &caller, item).await {
                    out.push(r);
                }
            }
            if out.is_empty() {
                StatusCode::ACCEPTED.into_response()
            } else {
                Json(Value::Array(out)).into_response()
            }
        }
        message @ Value::Object(_) => match handle(&shared, &caller, message).await {
            Some(r) => Json(r).into_response(),
            None => StatusCode::ACCEPTED.into_response(),
        },
        _ => (
            StatusCode::BAD_REQUEST,
            Json(rpc_error(Value::Null, -32600, "Not a JSON-RPC message.")),
        )
            .into_response(),
    }
}

/// One message. `None` for notifications and for answers from the client.
async fn handle(shared: &Arc<StudioState>, caller: &Caller, message: Value) -> Option<Value> {
    let Some(method) = message.get("method").and_then(Value::as_str) else {
        // A response to a request we never sent, or garbage.
        return message
            .get("id")
            .filter(|_| message.get("result").is_none() && message.get("error").is_none())
            .map(|id| rpc_error(id.clone(), -32600, "Missing method."));
    };
    let id = message.get("id").cloned()?;
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    tracing::debug!(method, key = %caller.name, "MCP request");
    // The user decides which clients may use Lokalomat (ADR 0034). Keep-alives
    // and notifications need no permission.
    if method != "ping" {
        let client = (method == "initialize").then(|| McpClientInfo {
            name: params["clientInfo"]["name"]
                .as_str()
                .unwrap_or("?")
                .to_owned(),
            version: params["clientInfo"]["version"].as_str().map(str::to_owned),
        });
        if let McpAccess::Denied(why) = shared.backend.mcp_access(caller, client).await {
            tracing::info!(method, key = %caller.name, "MCP request refused: no permission");
            return Some(rpc_error(id, -32001, &why));
        }
    }
    Some(match method {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Value::as_str);
            let version = asked
                .filter(|v| VERSIONS.contains(v))
                .unwrap_or(VERSIONS[0]);
            tracing::info!(
                key = %caller.name,
                client = params["clientInfo"]["name"].as_str().unwrap_or("?"),
                version,
                "MCP client connected"
            );
            rpc_result(
                id,
                json!({
                    "protocolVersion": version,
                    "capabilities": {
                        "tools": { "listChanged": false },
                        "resources": { "subscribe": false, "listChanged": false },
                    },
                    "serverInfo": {
                        "name": "lokalomat",
                        "title": "Lubito AI Studio",
                        "version": env!("CARGO_PKG_VERSION"),
                    },
                    "instructions": INSTRUCTIONS,
                }),
            )
        }
        "ping" => rpc_result(id, json!({})),
        "tools/list" => rpc_result(id, json!({ "tools": tool_list() })),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Some(rpc_error(id, -32602, "\"name\" is required."));
            };
            if !tool_list().iter().any(|t| t["name"] == name) {
                return Some(rpc_error(id, -32602, &format!("Unknown tool \"{name}\".")));
            }
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            rpc_result(id, call_tool(shared, caller, name, &args).await)
        }
        "resources/list" => {
            let list: Vec<Value> = shared
                .files
                .list(&caller.key_id)
                .iter()
                .map(FileEntry::describe)
                .collect();
            rpc_result(id, json!({ "resources": list }))
        }
        "resources/templates/list" => rpc_result(id, json!({ "resourceTemplates": [] })),
        "resources/read" => {
            let uri = params
                .get("uri")
                .and_then(Value::as_str)
                .unwrap_or_default();
            match read_resource(shared, caller, uri).await {
                Ok(v) => rpc_result(id, v),
                Err((code, msg)) => rpc_error(id, code, &msg),
            }
        }
        "prompts/list" => rpc_result(id, json!({ "prompts": [] })),
        _ => rpc_error(id, -32601, "Method not found."),
    })
}

async fn read_resource(
    shared: &StudioState,
    caller: &Caller,
    uri: &str,
) -> Result<Value, (i64, String)> {
    let not_found = || (-32002, format!("No resource \"{uri}\"."));
    let entry = shared
        .files
        .get(&caller.key_id, uri)
        .ok_or_else(not_found)?;
    let size = tokio::fs::metadata(&entry.path)
        .await
        .map_err(|_| (-32002, "The file is gone.".to_owned()))?
        .len();
    if size > MAX_READ {
        return Err((-32603, "The file is too large to read through MCP.".into()));
    }
    let bytes = tokio::fs::read(&entry.path)
        .await
        .map_err(|_| (-32002, "The file is gone.".to_owned()))?;
    Ok(json!({
        "contents": [{
            "uri": entry.uri(),
            "name": entry.name,
            "title": entry.description,
            "mimeType": entry.mime,
            "blob": base64::engine::general_purpose::STANDARD.encode(bytes),
        }]
    }))
}

// --- tools ------------------------------------------------------------------------------

fn tool_list() -> Vec<Value> {
    let model = json!({
        "type": "string",
        "description": "Model id from list_models (\"<model>:<variant>\"). Default: the one chosen in Lubito.",
    });
    let audio = json!({
        "path": { "type": "string", "description": "Absolute path of an audio file on this computer." },
        "audio_base64": { "type": "string", "description": "The recording itself, base64 encoded." },
        "filename": { "type": "string", "description": "Name of the recording with its extension (with audio_base64)." },
        "resource": { "type": "string", "description": "A lokalomat://file/… resource, e.g. from speak." },
    });
    let mut transcribe_props = json!({
        "language": { "type": "string", "description": "Language code such as pl or en. Default: detect." },
        "format": { "type": "string", "enum": ["text", "srt", "vtt"], "description": "Shape of the transcript. Default text." },
        "model": model,
    });
    let mut pipeline_props = json!({
        "pipeline": { "type": "string", "description": "Id or name from list_pipelines." },
        "text": { "type": "string", "description": "Input text, when the pipeline starts with text." },
        "inputs": { "type": "object", "description": "Values of named inputs from list_pipelines (name or id → text or number), when the pipeline has several.", "additionalProperties": { "type": ["string", "number"] } },
    });
    for (k, v) in audio.as_object().into_iter().flatten() {
        transcribe_props[k] = v.clone();
        pipeline_props[k] = v.clone();
    }
    vec![
        json!({
            "name": "list_models",
            "title": "List models",
            "description": "Models installed in Lubito, by kind: chat, decision, image, stt (speech to text), tts (text to speech), music.",
            "inputSchema": { "type": "object", "properties": {} },
            "annotations": { "readOnlyHint": true, "openWorldHint": false },
        }),
        json!({
            "name": "chat",
            "title": "Chat with a local model",
            "description": "One answer from a local language model. Give a prompt, or the whole conversation as messages.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "prompt": { "type": "string", "description": "The question or task." },
                    "system": { "type": "string", "description": "Instructions for the model (with prompt)." },
                    "messages": {
                        "type": "array",
                        "description": "A conversation instead of prompt: {role: system|user|assistant, content}.",
                        "items": {
                            "type": "object",
                            "properties": { "role": { "type": "string" }, "content": { "type": "string" } },
                            "required": ["role", "content"],
                        },
                    },
                    "max_tokens": { "type": "integer", "minimum": 1 },
                    "temperature": { "type": "number", "minimum": 0, "maximum": 2 },
                    "model": model,
                },
            },
            "annotations": { "readOnlyHint": true, "openWorldHint": false },
        }),
        json!({
            "name": "generate_image",
            "title": "Generate an image",
            "description": "Makes pictures from a description with a local image model. Returns the PNG inline and as a resource.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "prompt": { "type": "string", "description": "What the picture shows." },
                    "aspect": { "type": "string", "enum": ["1:1", "4:3", "3:4", "16:9", "9:16"], "description": "Default 1:1." },
                    "size": { "type": "string", "description": "Alternative to aspect: WIDTHxHEIGHT such as 1792x1024 (the nearest aspect is used)." },
                    "n": { "type": "integer", "minimum": 1, "maximum": 4, "description": "How many pictures. Default 1." },
                    "model": model,
                },
                "required": ["prompt"],
            },
            "annotations": { "readOnlyHint": false, "openWorldHint": false },
        }),
        json!({
            "name": "speak",
            "title": "Read text aloud",
            "description": "Turns text into speech (WAV) with a local voice model. Returns a resource.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "text": { "type": "string", "description": "What to say." },
                    "voice": { "type": "string", "description": "A saved voice by name or id (voice cloning). Default: the standard voice." },
                    "language": { "type": "string", "description": "Language code. Default pl." },
                    "model": model,
                },
                "required": ["text"],
            },
            "annotations": { "readOnlyHint": false, "openWorldHint": false },
        }),
        json!({
            "name": "transcribe",
            "title": "Transcribe a recording",
            "description": "Speech to text with a local Whisper model. Give the recording as path, audio_base64 or resource.",
            "inputSchema": { "type": "object", "properties": transcribe_props },
            "annotations": { "readOnlyHint": true, "openWorldHint": false },
        }),
        json!({
            "name": "generate_music",
            "title": "Compose a song",
            "description": "Makes a song (WAV, MP3 when possible) from a style description and optional lyrics. Takes minutes.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "caption": { "type": "string", "description": "Style and mood, e.g. \"calm piano, rainy evening\"." },
                    "lyrics": { "type": "string", "description": "Lyrics; leave empty for an instrumental." },
                    "language": { "type": "string", "description": "Language of the lyrics. Default pl." },
                    "duration": { "type": "number", "minimum": 10, "maximum": 600, "description": "Seconds." },
                    "model": model,
                },
            },
            "annotations": { "readOnlyHint": false, "openWorldHint": false },
        }),
        json!({
            "name": "decide",
            "title": "Decide with probabilities",
            "description": "A decision model answers typed questions about a text: one of several options, yes/no or a level on a scale. Every answer comes with its probability.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "state": { "type": "string", "description": "The text to judge." },
                    "questions": {
                        "type": "array",
                        "minItems": 1,
                        "maxItems": 12,
                        "items": {
                            "type": "object",
                            "properties": {
                                "id": { "type": "string", "description": "Key of the answer, unique." },
                                "instructions": { "type": "string", "description": "The question." },
                                "type": { "type": "string", "enum": ["choice", "yes_no", "score"] },
                                "options": { "type": "array", "items": { "type": "string" }, "description": "For choice: 2 to 26 options." },
                                "levels": { "type": "array", "items": { "type": "string" }, "description": "For score: levels, lowest first." },
                            },
                            "required": ["id", "instructions", "type"],
                        },
                    },
                    "model": model,
                },
                "required": ["state", "questions"],
            },
            "annotations": { "readOnlyHint": true, "openWorldHint": false },
        }),
        json!({
            "name": "list_pipelines",
            "title": "List pipelines",
            "description": "Pipelines saved in Lubito: chains of modes such as recording → subtitles → summary.",
            "inputSchema": { "type": "object", "properties": {} },
            "annotations": { "readOnlyHint": true, "openWorldHint": false },
        }),
        json!({
            "name": "run_pipeline",
            "title": "Run a pipeline",
            "description": "Runs a saved pipeline and waits for its result. See list_pipelines for what each one expects.",
            "inputSchema": { "type": "object", "properties": pipeline_props, "required": ["pipeline"] },
            "annotations": { "readOnlyHint": false, "openWorldHint": false },
        }),
    ]
}

/// The result of `tools/call`: a tool's own failure is a result with `isError`,
/// so the model can read it and try again.
async fn call_tool(shared: &Arc<StudioState>, caller: &Caller, name: &str, args: &Value) -> Value {
    let started = Instant::now();
    let mut model = requested_model(args);
    let path = format!("/mcp {name}");
    let result = run_tool(shared, caller, name, args, &mut model).await;
    match result {
        Ok(v) => {
            finish(&shared.shared, caller, &path, model, 200, started);
            v
        }
        Err(e) => {
            finish(&shared.shared, caller, &path, model, e.status, started);
            tracing::info!(tool = name, status = e.status, code = %e.code, key = %caller.name, "MCP tool failed");
            json!({ "content": [text(e.message)], "isError": true })
        }
    }
}

fn require(args: &Value, field: &str) -> Result<String, OaError> {
    text_field(args, field)
        .ok_or_else(|| bad_request("missing_argument", format!("\"{field}\" is required.")))
}

async fn run_tool(
    shared: &Arc<StudioState>,
    caller: &Caller,
    name: &str,
    args: &Value,
    model: &mut Option<String>,
) -> Result<Value, OaError> {
    let backend = &shared.backend;
    match name {
        "list_models" => {
            let models = shared.shared.all_models();
            let summary = models
                .iter()
                .map(|m| {
                    format!(
                        "{} ({}){}",
                        m.id,
                        serde_json::to_value(m.slot)
                            .unwrap_or_default()
                            .as_str()
                            .unwrap_or("?"),
                        if m.default { " [default]" } else { "" }
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            Ok(json!({
                "content": [text(if summary.is_empty() { "No models installed yet.".to_owned() } else { summary })],
                "structuredContent": { "models": models },
            }))
        }
        "chat" => chat(shared, args, model).await,
        "generate_image" => {
            let prompt = require(args, "prompt")?;
            let aspect = text_field(args, "aspect")
                .filter(|a| ["1:1", "4:3", "3:4", "16:9", "9:16"].contains(&a.as_str()))
                .or_else(|| text_field(args, "size").and_then(|s| aspect_for_size(&s)));
            let n = args.get("n").and_then(Value::as_u64).unwrap_or(1);
            if !(1..=4).contains(&n) {
                return Err(bad_request("invalid_n", "\"n\" must be from 1 to 4."));
            }
            let mut content = Vec::new();
            for _ in 0..n {
                let files = backend
                    .image(ImageParams {
                        prompt: prompt.clone(),
                        aspect: aspect.clone(),
                        model: model.clone(),
                    })
                    .await?;
                for f in files {
                    let entry = offer(
                        shared,
                        caller,
                        f,
                        "image",
                        format!("Image, {}", aspect.as_deref().unwrap_or("1:1")),
                        model.clone(),
                    )
                    .await?;
                    content.extend(show(&entry).await);
                }
            }
            Ok(json!({ "content": content }))
        }
        "speak" => {
            let wav = backend
                .speak(SpeechParams {
                    input: require(args, "text")?,
                    voice: text_field(args, "voice"),
                    language: text_field(args, "language"),
                    model: model.clone(),
                })
                .await?;
            let entry = offer(
                shared,
                caller,
                wav,
                "speech",
                "Speech".into(),
                model.clone(),
            )
            .await?;
            Ok(json!({ "content": [text("The speech is ready."), link(&entry)] }))
        }
        "transcribe" => {
            let (path, temp) = audio_input(shared, caller, args).await?;
            let result = backend
                .transcribe(TranscribeParams {
                    path,
                    language: text_field(args, "language"),
                    model: model.clone(),
                })
                .await;
            if let Some(t) = temp {
                let _ = tokio::fs::remove_file(t).await;
            }
            let t = result?;
            let cues: Vec<lokalsi_core::transcript::Segment> = t
                .segments
                .iter()
                .map(|s| lokalsi_core::transcript::Segment {
                    start_ms: s.start_ms,
                    end_ms: s.end_ms,
                    text: s.text.clone(),
                })
                .collect();
            let body = match text_field(args, "format").as_deref() {
                Some("srt") => lokalsi_core::transcript::to_srt(&cues),
                Some("vtt") => lokalsi_core::transcript::to_vtt(&cues),
                Some("text") | None => t.text.clone(),
                Some(_) => {
                    return Err(bad_request("invalid_format", "format: text, srt or vtt."));
                }
            };
            Ok(json!({
                "content": [text(body)],
                "structuredContent": {
                    "text": t.text,
                    "language": t.language,
                    "segments": t.segments.iter().map(|s| json!({
                        "start_ms": s.start_ms, "end_ms": s.end_ms, "text": s.text,
                    })).collect::<Vec<_>>(),
                },
            }))
        }
        "generate_music" => {
            let caption = text_field(args, "caption").unwrap_or_default();
            let lyrics = text_field(args, "lyrics").unwrap_or_default();
            if caption.is_empty() && lyrics.is_empty() {
                return Err(bad_request(
                    "missing_argument",
                    "Give \"caption\" (the style) or \"lyrics\".",
                ));
            }
            let files = backend
                .music(MusicParams {
                    caption,
                    lyrics,
                    language: text_field(args, "language"),
                    duration: args
                        .get("duration")
                        .and_then(Value::as_f64)
                        .map(|d| d as f32),
                    model: model.clone(),
                })
                .await?;
            let mut content = vec![text("The song is ready.")];
            for f in files {
                let entry = offer(shared, caller, f, "music", "Song".into(), model.clone()).await?;
                content.push(link(&entry));
            }
            Ok(json!({ "content": content }))
        }
        "decide" => {
            let state = require(args, "state")?;
            let questions = args
                .get("questions")
                .filter(|q| q.is_array())
                .cloned()
                .ok_or_else(|| bad_request("missing_argument", "\"questions\" is required."))?;
            let decision = backend
                .decide(DecideParams {
                    state,
                    questions,
                    model: model.clone(),
                })
                .await?;
            let summary = decision["answers"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .map(|x| {
                            format!(
                                "{}: {} (confidence {:.0}%)",
                                x["id"].as_str().unwrap_or("?"),
                                x["label"].as_str().unwrap_or("?"),
                                x["confidence"].as_f64().unwrap_or(0.0) * 100.0
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .unwrap_or_default();
            Ok(json!({ "content": [text(summary)], "structuredContent": decision }))
        }
        "list_pipelines" => {
            let list = backend.pipelines();
            let summary = list
                .iter()
                .map(|p| {
                    format!(
                        "{} (id {}): {} → {}: {}",
                        p.name,
                        p.id,
                        p.input,
                        p.output,
                        p.steps.join(" → ")
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            Ok(json!({
                "content": [text(if summary.is_empty() { "No pipelines saved yet.".to_owned() } else { summary })],
                "structuredContent": { "pipelines": list },
            }))
        }
        "run_pipeline" => {
            let pipeline = require(args, "pipeline")?;
            let input_text = text_field(args, "text");
            let has_audio = ["path", "audio_base64", "resource"]
                .iter()
                .any(|k| text_field(args, k).is_some());
            let (file, temp) = if has_audio {
                let (p, t) = audio_input(shared, caller, args).await?;
                (Some(p), t)
            } else {
                (None, None)
            };
            let result = backend
                .run_pipeline(PipelineCall {
                    pipeline,
                    text: input_text,
                    file,
                    inputs: args
                        .get("inputs")
                        .and_then(Value::as_object)
                        .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
                        .unwrap_or_default(),
                })
                .await;
            if let Some(t) = temp {
                let _ = tokio::fs::remove_file(t).await;
            }
            let out = result?;
            let mut content = Vec::new();
            if !out.text.is_empty() {
                content.push(text(out.text.clone()));
            }
            if !out.completed {
                content.push(text("The pipeline stopped at a decision gate."));
            }
            for f in out.files {
                let (kind, desc) = match mime_of(&f) {
                    "image/png" => ("image", "Pipeline image"),
                    "audio/wav" | "audio/mpeg" => ("speech", "Pipeline audio"),
                    _ => ("file", "Pipeline file"),
                };
                let entry = offer(shared, caller, f, kind, desc.into(), None).await?;
                content.extend(show(&entry).await);
            }
            if content.is_empty() {
                content.push(text("The pipeline finished without output."));
            }
            Ok(json!({ "content": content }))
        }
        _ => Err(bad_request("unknown_tool", "Unknown tool.")),
    }
}

/// A recording from `path`, `audio_base64` or `resource`. The second value is
/// a temporary copy to delete afterwards.
async fn audio_input(
    shared: &StudioState,
    caller: &Caller,
    args: &Value,
) -> Result<(PathBuf, Option<PathBuf>), OaError> {
    if let Some(uri) = text_field(args, "resource") {
        let entry = shared
            .files
            .get(&caller.key_id, &uri)
            .ok_or_else(|| bad_request("resource_not_found", format!("No resource \"{uri}\".")))?;
        return Ok((entry.path, None));
    }
    if let Some(p) = text_field(args, "path") {
        let path = PathBuf::from(p);
        if !path.is_absolute() || !path.is_file() {
            return Err(bad_request(
                "file_not_found",
                "\"path\" must be the absolute path of an existing file on this computer.",
            ));
        }
        return Ok((path, None));
    }
    let Some(data) = text_field(args, "audio_base64") else {
        return Err(bad_request(
            "missing_argument",
            "Give the recording as \"path\", \"audio_base64\" or \"resource\".",
        ));
    };
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data.as_bytes())
        .map_err(|_| bad_request("invalid_base64", "\"audio_base64\" is not base64."))?;
    if bytes.is_empty() {
        return Err(bad_request("empty_file", "The audio is empty."));
    }
    let ext = upload_ext(&text_field(args, "filename").unwrap_or_default());
    let dir = shared.backend.upload_dir();
    let path = dir.join(format!("mcp-{}.{ext}", random_name()));
    let target = path.clone();
    tokio::task::spawn_blocking(move || {
        std::fs::create_dir_all(&dir)?;
        std::fs::write(&target, &bytes)
    })
    .await
    .map_err(|e| OaError::new(500, "api_error", "write_failed", e.to_string()))?
    .map_err(|e| OaError::new(500, "api_error", "write_failed", e.to_string()))?;
    Ok((path.clone(), Some(path)))
}

/// `chat`: one non-streamed answer from the chat slot's llama-server.
async fn chat(
    shared: &Arc<StudioState>,
    args: &Value,
    model: &mut Option<String>,
) -> Result<Value, OaError> {
    let mut messages: Vec<Value> = Vec::new();
    if let Some(list) = args.get("messages").and_then(Value::as_array) {
        for m in list {
            let (Some(role), Some(content)) = (
                m.get("role").and_then(Value::as_str),
                m.get("content").and_then(Value::as_str),
            ) else {
                return Err(bad_request(
                    "invalid_messages",
                    "Every message needs a \"role\" and a \"content\" text.",
                ));
            };
            messages.push(json!({ "role": role, "content": content }));
        }
    }
    if messages.is_empty() {
        let prompt = require(args, "prompt")
            .map_err(|_| bad_request("missing_argument", "Give \"prompt\" or \"messages\"."))?;
        if let Some(system) = text_field(args, "system") {
            messages.push(json!({ "role": "system", "content": system }));
        }
        messages.push(json!({ "role": "user", "content": prompt }));
    }
    let mut body = json!({ "messages": messages, "stream": false });
    if let Some(n) = args.get("max_tokens").and_then(Value::as_u64) {
        body["max_tokens"] = json!(n);
    }
    if let Some(t) = args.get("temperature").and_then(Value::as_f64) {
        body["temperature"] = json!(t);
    }
    let cancel = CancellationToken::new();
    // The client going away drops this future and cancels the model load.
    let _guard = cancel.clone().drop_guard();
    let upstream = shared
        .shared
        .backend
        .upstream(Slot::Chat, model.clone(), cancel.clone())
        .await?;
    let engine_error = |detail: &str| {
        OaError::new(
            502,
            "api_error",
            "engine_error",
            format!("The engine did not answer ({detail})."),
        )
    };
    let resp = shared
        .shared
        .http
        .post(format!("{}/v1/chat/completions", upstream.base_url))
        .bearer_auth(&upstream.token)
        .json(&body)
        .send()
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "engine did not answer an MCP chat call");
            engine_error("no connection")
        })?;
    let status = resp.status();
    let answer: Value = resp
        .json()
        .await
        .map_err(|_| engine_error("unreadable answer"))?;
    drop(upstream.hold);
    if !status.is_success() {
        let message = answer["error"]["message"].as_str().unwrap_or("rejected");
        return Err(OaError::new(
            status.as_u16(),
            "invalid_request_error",
            "engine_rejected",
            message,
        ));
    }
    let content = answer["choices"][0]["message"]["content"]
        .as_str()
        .unwrap_or_default();
    let reply = lokalsi_engines::modes::strip_think(content);
    if reply.is_empty() {
        let why = if answer["choices"][0]["finish_reason"] == "length" {
            "The answer limit was used up before the model answered. Raise max_tokens."
        } else {
            "The model gave an empty answer."
        };
        return Err(OaError::new(502, "api_error", "empty_answer", why));
    }
    Ok(json!({
        "content": [text(reply)],
        "structuredContent": {
            "model": upstream.model_name,
            "usage": answer["usage"],
        },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_pages_pass_the_origin_check() {
        let h = |o: &str| {
            let mut m = HeaderMap::new();
            m.insert(header::ORIGIN, o.parse().unwrap());
            m
        };
        assert!(origin_ok(&HeaderMap::new()));
        assert!(origin_ok(&h("http://localhost:3000")));
        assert!(origin_ok(&h("http://127.0.0.1")));
        assert!(origin_ok(&h("http://[::1]:8080")));
        assert!(!origin_ok(&h("https://evil.example")));
        assert!(!origin_ok(&h("http://localhost.evil.example")));
    }

    #[test]
    fn every_tool_has_a_schema() {
        let tools = tool_list();
        assert_eq!(tools.len(), 9);
        for t in &tools {
            assert!(t["name"].is_string() && t["description"].is_string());
            assert_eq!(t["inputSchema"]["type"], "object", "{}", t["name"]);
        }
    }

    #[test]
    fn files_are_private_to_their_key() {
        let registry = FileRegistry::default();
        registry.add(FileEntry {
            id: "abc".into(),
            owner: "k1".into(),
            path: PathBuf::from("x.png"),
            name: "image-abc.png".into(),
            mime: "image/png",
            kind: "image",
            description: "Image".into(),
            model: None,
            size: 1,
            created_at: 0,
        });
        assert!(registry.get("k1", "lokalomat://file/abc").is_some());
        assert!(registry.get("k2", "lokalomat://file/abc").is_none());
        assert!(registry.get("k1", "file:///etc/passwd").is_none());
        assert_eq!(registry.list("k1").len(), 1);
        assert!(registry.list("k2").is_empty());
    }

    // --- the protocol over HTTP with a fake backend --------------------------------

    use crate::media_server::{
        DecideParams, MediaServerExtension, PipelineInfo, PipelineOutcome, ProServerBackend,
    };
    use axum::Router;
    use axum::routing::post as post_route;
    use lokalsi_api_gateway::openai::{
        BoxFut, OpenAiServer, ServedModel, ServerBackend, ServerConfig, UpstreamHandle,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn temp_file(name: &str, bytes: &[u8]) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("lokalsi-mcp-test-{}-{name}", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        path
    }

    struct McpFake {
        engine: String,
        transcribed: Mutex<Vec<String>>,
        loads: AtomicUsize,
        deny: std::sync::atomic::AtomicBool,
    }

    impl ServerBackend for McpFake {
        fn verify_key(&self, token: &str) -> Option<Caller> {
            match token {
                "lk-a.secret" => Some(Caller {
                    key_id: "a".into(),
                    name: "Agent A".into(),
                }),
                "lk-b.secret" => Some(Caller {
                    key_id: "b".into(),
                    name: "Agent B".into(),
                }),
                _ => None,
            }
        }

        fn models(&self) -> Vec<ServedModel> {
            vec![
                ServedModel {
                    id: "bielik:q4".into(),
                    name: "Bielik".into(),
                    slot: Slot::Chat,
                    default: true,
                },
                ServedModel {
                    id: "flux:q4".into(),
                    name: "Flux".into(),
                    slot: Slot::Image,
                    default: true,
                },
            ]
        }

        fn upstream(
            &self,
            _: Slot,
            _: Option<String>,
            _: CancellationToken,
        ) -> BoxFut<'_, Result<UpstreamHandle, OaError>> {
            self.loads.fetch_add(1, Ordering::SeqCst);
            let base_url = self.engine.clone();
            Box::pin(async move {
                Ok(UpstreamHandle {
                    base_url,
                    token: "engine-token".into(),
                    model_name: "Bielik".into(),
                    hold: Box::new(()),
                })
            })
        }
    }

    impl ProServerBackend for McpFake {
        fn models(&self) -> Vec<ServedModel> {
            Vec::new()
        }

        fn upload_dir(&self) -> PathBuf {
            std::env::temp_dir()
        }

        fn mcp_access(&self, _: &Caller, _: Option<McpClientInfo>) -> BoxFut<'_, McpAccess> {
            let deny = self.deny.load(Ordering::SeqCst);
            Box::pin(async move {
                if deny {
                    McpAccess::Denied("Not allowed.".into())
                } else {
                    McpAccess::Allowed
                }
            })
        }

        fn image(&self, p: ImageParams) -> BoxFut<'_, Result<Vec<PathBuf>, OaError>> {
            assert_eq!(p.aspect.as_deref(), Some("16:9"));
            Box::pin(async { Ok(vec![temp_file("a.png", b"\x89PNGdata")]) })
        }

        fn speak(&self, _: SpeechParams) -> BoxFut<'_, Result<PathBuf, OaError>> {
            Box::pin(async { Ok(temp_file("a.wav", b"RIFFwav")) })
        }

        fn transcribe(
            &self,
            p: TranscribeParams,
        ) -> BoxFut<'_, Result<lokalsi_api_gateway::api::Transcription, OaError>> {
            let bytes = std::fs::read(&p.path).unwrap();
            self.transcribed.lock().unwrap().push(format!(
                "{} bytes, {:?}",
                bytes.len(),
                p.path.extension()
            ));
            Box::pin(async {
                Ok(lokalsi_api_gateway::api::Transcription {
                    text: "Dzień dobry".into(),
                    language: Some("pl".into()),
                    segments: vec![lokalsi_api_gateway::api::Segment {
                        start_ms: 0,
                        end_ms: 1000,
                        text: "Dzień dobry".into(),
                    }],
                    job_id: None,
                })
            })
        }

        fn music(&self, p: MusicParams) -> BoxFut<'_, Result<Vec<PathBuf>, OaError>> {
            assert_eq!(p.caption, "spokojne pianino");
            Box::pin(async { Ok(vec![temp_file("a.mp3", b"ID3")]) })
        }

        fn decide(&self, p: DecideParams) -> BoxFut<'_, Result<Value, OaError>> {
            assert_eq!(p.questions[0]["type"], "yes_no");
            Box::pin(async {
                Ok(
                    json!({ "answers": [{ "id": "spam", "label": "yes", "confidence": 0.9, "probabilities": [] }] }),
                )
            })
        }

        fn pipelines(&self) -> Vec<PipelineInfo> {
            vec![PipelineInfo {
                id: 7,
                name: "Notatka".into(),
                input: "audio".into(),
                output: "text".into(),
                steps: vec!["transcribe".into(), "chat".into()],
                inputs: vec![],
            }]
        }

        fn run_pipeline(&self, call: PipelineCall) -> BoxFut<'_, Result<PipelineOutcome, OaError>> {
            Box::pin(async move {
                if call.pipeline != "Notatka" {
                    return Err(OaError::new(
                        404,
                        "invalid_request_error",
                        "pipeline_not_found",
                        "No pipeline.",
                    ));
                }
                assert!(call.file.is_some_and(|f| f.is_file()));
                Ok(PipelineOutcome {
                    text: "Streszczenie".into(),
                    files: vec![],
                    completed: true,
                })
            })
        }
    }

    async fn fake_engine() -> String {
        let app = Router::new().route(
            "/v1/chat/completions",
            post_route(|body: Bytes| async move {
                let req: Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(req["stream"], false);
                assert_eq!(req["messages"][0]["role"], "system");
                Json(json!({
                    "choices": [{ "message": { "content": "<think>hm</think>Cześć!" }, "finish_reason": "stop" }],
                    "usage": { "total_tokens": 5 },
                }))
            }),
        );
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        format!("http://{addr}")
    }

    async fn rpc(
        http: &reqwest::Client,
        base: &str,
        key: &str,
        method: &str,
        params: Value,
    ) -> Value {
        http.post(format!("{base}/mcp"))
            .bearer_auth(key)
            .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn tools_and_resources_work_over_http() {
        let backend = Arc::new(McpFake {
            engine: fake_engine().await,
            transcribed: Mutex::new(Vec::new()),
            loads: AtomicUsize::new(0),
            deny: Default::default(),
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
        let (a, b) = ("lk-a.secret", "lk-b.secret");

        // The key is required; GET has no event stream; web pages are refused.
        let r = http
            .post(format!("{base}/mcp"))
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 401);
        let r = http
            .get(format!("{base}/mcp"))
            .bearer_auth(a)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 405);
        let r = http
            .post(format!("{base}/mcp"))
            .bearer_auth(a)
            .header("origin", "https://evil.example")
            .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 403);

        // Handshake: the client's version is answered when known; notifications get 202.
        let init = rpc(&http, &base, a, "initialize", json!({
            "protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" }
        })).await;
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(init["result"]["serverInfo"]["name"], "lokalomat");
        assert!(init["result"]["capabilities"]["tools"].is_object());
        let r = http
            .post(format!("{base}/mcp"))
            .bearer_auth(a)
            .json(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 202);
        let unknown = rpc(&http, &base, a, "nope", json!({})).await;
        assert_eq!(unknown["error"]["code"], -32601);
        let garbage = http
            .post(format!("{base}/mcp"))
            .bearer_auth(a)
            .body("{")
            .send()
            .await
            .unwrap();
        assert_eq!(garbage.status(), 400);

        let tools = rpc(&http, &base, a, "tools/list", json!({})).await;
        let names: Vec<&str> = tools["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        for want in [
            "chat",
            "generate_image",
            "transcribe",
            "speak",
            "generate_music",
            "decide",
            "run_pipeline",
            "list_models",
        ] {
            assert!(names.contains(&want), "{want} missing in {names:?}");
        }
        let call = |key: &'static str, name: &'static str, args: Value| {
            let (http, base) = (http.clone(), base.clone());
            async move {
                rpc(
                    &http,
                    &base,
                    key,
                    "tools/call",
                    json!({ "name": name, "arguments": args }),
                )
                .await
            }
        };

        // list_models
        let r = call(a, "list_models", json!({})).await;
        assert_eq!(
            r["result"]["structuredContent"]["models"][1]["slot"],
            "image"
        );

        // chat: one non-streamed answer, thinking removed.
        let r = call(a, "chat", json!({ "prompt": "Hej", "system": "Krótko." })).await;
        assert_eq!(r["result"]["content"][0]["text"], "Cześć!", "{r}");
        assert_eq!(r["result"]["structuredContent"]["usage"]["total_tokens"], 5);
        let r = call(a, "chat", json!({})).await;
        assert_eq!(r["result"]["isError"], true);

        // images: inline PNG plus a resource link, only for the key that made it.
        let r = call(
            a,
            "generate_image",
            json!({ "prompt": "latarnia", "size": "1792x1024" }),
        )
        .await;
        let content = r["result"]["content"].as_array().unwrap();
        assert_eq!(content[0]["type"], "image");
        assert_eq!(content[0]["mimeType"], "image/png");
        assert_eq!(content[1]["type"], "resource_link");
        let uri = content[1]["uri"].as_str().unwrap().to_owned();
        assert!(uri.starts_with("lokalomat://file/"));
        let listed = rpc(&http, &base, a, "resources/list", json!({})).await;
        assert_eq!(listed["result"]["resources"][0]["uri"], uri.as_str());
        assert_eq!(listed["result"]["resources"][0]["_meta"]["kind"], "image");
        let read = rpc(&http, &base, a, "resources/read", json!({ "uri": uri })).await;
        let blob = read["result"]["contents"][0]["blob"].as_str().unwrap();
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(blob)
                .unwrap(),
            b"\x89PNGdata"
        );
        let other = rpc(&http, &base, b, "resources/read", json!({ "uri": uri })).await;
        assert_eq!(
            other["error"]["code"], -32002,
            "another key must not read it"
        );
        assert!(
            rpc(&http, &base, b, "resources/list", json!({})).await["result"]["resources"]
                .as_array()
                .unwrap()
                .is_empty()
        );

        // speech → a resource that transcribe can take; base64 audio too.
        let r = call(a, "speak", json!({ "text": "Dzień dobry" })).await;
        let speech = r["result"]["content"][1]["uri"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(r["result"]["content"][1]["mimeType"], "audio/wav");
        let r = call(
            a,
            "transcribe",
            json!({ "resource": speech, "format": "srt" }),
        )
        .await;
        assert!(
            r["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("00:00:00,000 --> 00:00:01,000"),
            "{r}"
        );
        assert_eq!(r["result"]["structuredContent"]["language"], "pl");
        let data = base64::engine::general_purpose::STANDARD.encode(b"12345");
        let r = call(
            a,
            "transcribe",
            json!({ "audio_base64": data, "filename": "n.M4A" }),
        )
        .await;
        assert_eq!(r["result"]["content"][0]["text"], "Dzień dobry");
        assert!(
            backend
                .transcribed
                .lock()
                .unwrap()
                .contains(&"5 bytes, Some(\"m4a\")".to_string())
        );
        let r = call(b, "transcribe", json!({ "resource": speech })).await;
        assert_eq!(r["result"]["isError"], true, "another key's resource");
        let r = call(a, "transcribe", json!({ "path": "relative/file.wav" })).await;
        assert_eq!(r["result"]["isError"], true);

        // songs, decisions, pipelines.
        let r = call(
            a,
            "generate_music",
            json!({ "caption": "spokojne pianino" }),
        )
        .await;
        assert_eq!(r["result"]["content"][1]["mimeType"], "audio/mpeg");
        let r = call(a, "decide", json!({
            "state": "Kup teraz!", "questions": [{ "id": "spam", "instructions": "Czy to spam?", "type": "yes_no" }]
        })).await;
        assert!(
            r["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .starts_with("spam: yes")
        );
        let r = call(a, "list_pipelines", json!({})).await;
        assert_eq!(
            r["result"]["structuredContent"]["pipelines"][0]["name"],
            "Notatka"
        );
        let nagranie = temp_file("n.wav", b"RIFF");
        let r = call(
            a,
            "run_pipeline",
            json!({ "pipeline": "Notatka", "path": nagranie.to_string_lossy() }),
        )
        .await;
        assert_eq!(r["result"]["content"][0]["text"], "Streszczenie", "{r}");
        let r = call(a, "run_pipeline", json!({ "pipeline": "Nie ma" })).await;
        assert_eq!(r["result"]["isError"], true);

        // A tool that does not exist is a protocol error; a batch gets one answer per request.
        let r = call(a, "nope", json!({})).await;
        assert_eq!(r["error"]["code"], -32602);
        let batch: Value = http
            .post(format!("{base}/mcp"))
            .bearer_auth(a)
            .json(&json!([
                { "jsonrpc": "2.0", "id": 1, "method": "ping" },
                { "jsonrpc": "2.0", "method": "notifications/initialized" },
                { "jsonrpc": "2.0", "id": 2, "method": "ping" },
            ]))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(batch.as_array().unwrap().len(), 2);

        // A client the user did not allow gets a protocol error for everything but ping.
        backend.deny.store(true, Ordering::SeqCst);
        let r = rpc(
            &http,
            &base,
            a,
            "initialize",
            json!({ "clientInfo": { "name": "x" } }),
        )
        .await;
        assert_eq!(r["error"]["code"], -32001);
        assert_eq!(r["error"]["message"], "Not allowed.");
        assert_eq!(
            rpc(&http, &base, a, "tools/list", json!({})).await["error"]["code"],
            -32001
        );
        assert!(rpc(&http, &base, a, "ping", json!({})).await["result"].is_object());
        backend.deny.store(false, Ordering::SeqCst);

        // The log has one line per tool call and no content.
        let log = server.log();
        assert!(
            log.iter()
                .any(|l| l.path == "/mcp generate_image" && l.status == 200)
        );
        assert!(
            log.iter()
                .any(|l| l.path == "/mcp run_pipeline" && l.status == 404)
        );
        assert_eq!(
            backend.loads.load(Ordering::SeqCst),
            1,
            "only the chat with a prompt reached the engine"
        );
    }
}
