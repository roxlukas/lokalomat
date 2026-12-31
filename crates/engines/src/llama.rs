//! llama.cpp adapter: `llama-server` process supervision and the
//! OpenAI-compatible streaming chat client.
//!
//! The server listens only on 127.0.0.1, on a random port, and requires a
//! random token (PRD §10). Its stdout/stderr go to `engine-llama-cpp.log`.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::sync::{oneshot, watch};
use tokio_util::sync::CancellationToken;

use crate::manifest::Launch;

/// How long a model may take to load before the start is considered failed.
pub const LOAD_TIMEOUT: Duration = Duration::from_secs(600);

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("cannot start the engine: {0}")]
    Spawn(#[from] std::io::Error),
    #[error("the engine stopped while loading the model: {0}")]
    Exited(String),
    #[error("the model did not load within {0} s")]
    Timeout(u64),
    #[error("start cancelled")]
    Cancelled,
    #[error(transparent)]
    MissingLibrary(crate::syslibs::MissingLibrary),
    /// The engine reads the file, but does not know this kind of model (ADR 0069).
    #[error("the engine does not support this model: {0}")]
    Unsupported(String),
}

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub binary: PathBuf,
    pub model_path: PathBuf,
    pub ctx: u32,
    /// Flash attention and a q8_0 KV cache (ADR 0021).
    pub kv_compact: bool,
    /// Arguments set in the Inspector (ADR 0036, 0044).
    pub extras: LaunchExtras,
    pub log_file: PathBuf,
    pub launch: Launch,
}

/// `llama-server` arguments set in the Inspector; a change reloads the model.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LaunchExtras {
    /// `-ngl`: layers on the GPU (ADR 0036); `None` = the engine decides.
    pub gpu_layers: Option<u32>,
    /// `-t`: CPU threads (ADR 0044).
    pub cpu_threads: Option<u32>,
    /// Draft model for speculative decoding (ADR 0044).
    pub draft: Option<DraftLaunch>,
    /// Vision projector of the model (ADR 0054).
    pub projector: Option<PathBuf>,
    /// Where the n-gram embedding table of a split GGUF lives (ADR 0058).
    pub ngram: Option<NgramPlacement>,
    /// Experts of a mixture-of-experts model in RAM, with a GPU cache of the
    /// busy ones, when the model does not fit the card (ADR 0067).
    pub moe: Option<MoePlacement>,
}

/// How llama.cpp places the experts of a MoE model (ADR 0067). Both let
/// `--moe-cache-fit` size the GPU cache of experts from free memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MoePlacement {
    /// llama.cpp decides: experts stay on the card when the model fits,
    /// otherwise all go to RAM and a cache of them fills the free VRAM.
    Fit,
    /// The app puts all experts in RAM itself. llama.cpp keeps any `-ot` rule
    /// as given and then decides nothing, so a model with its own rule (the
    /// n-gram table, ADR 0058) needs this when it does not fit.
    ExpertsInRam,
}

/// llama.cpp's own pattern of the expert tensors (`-cmoe`, b13563).
pub const MOE_EXPERTS_CPU: &str = r"\.ffn_(up|down|gate|gate_up)_(ch|)exps=CPU";

/// Oldest engine version (llama.cpp b13563) with `--moe-cache-fit`.
pub const MOE_CACHE_FIT_MIN_ENGINE: &str = "v1.2.0";

impl MoePlacement {
    pub fn args(self) -> Vec<&'static str> {
        match self {
            MoePlacement::Fit => vec!["--moe-cache-fit"],
            MoePlacement::ExpertsInRam => vec!["-ot", MOE_EXPERTS_CPU, "--moe-cache-fit"],
        }
    }
}

/// Where llama.cpp keeps an n-gram embedding table (Qwen4, ADR 0058). The
/// table never goes to the graphics card; a token reads only a few rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NgramPlacement {
    /// Read whole into RAM at load (`--lazy-mode off`): fastest tokens.
    Ram,
    /// Rows read from the disk on demand (`--lazy-mode on`, needs mmap).
    Disk,
}

/// Free RAM from which the n-gram table is loaded into RAM (ADR 0058).
pub const NGRAM_RAM_MIN_MB: u64 = 32 * 1024;

impl NgramPlacement {
    /// RAM with at least [`NGRAM_RAM_MIN_MB`] free, else the disk. Unknown
    /// free memory reads from the disk: it always works.
    pub fn for_free_ram(free_mb: Option<u64>) -> Self {
        match free_mb {
            Some(mb) if mb >= NGRAM_RAM_MIN_MB => NgramPlacement::Ram,
            _ => NgramPlacement::Disk,
        }
    }

    pub fn args(self) -> [&'static str; 4] {
        // `-ot` keeps the table's tensor on the CPU side, `-lzm` decides
        // whether its rows stay resident or are read from the file.
        let lazy = match self {
            NgramPlacement::Ram => "off",
            NgramPlacement::Disk => "on",
        };
        ["-ot", "per_layer_token_embd=CPU", "-lzm", lazy]
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DraftLaunch {
    pub path: PathBuf,
    /// The file names its own type (DFlash, ADR 0074) and llama.cpp reads it;
    /// `false` = a plain smaller model.
    pub own_type: bool,
    pub p_min: Option<f32>,
    pub n_min: Option<u32>,
    pub n_max: Option<u32>,
}

/// Tokens a model's own drafter proposes at a time: the best for Polish text
/// of 3, 4, 6 and 8 (ADR 0074); Ollama uses the same.
const DRAFTER_N_MAX: u32 = 4;
/// Oldest engine the drafters were checked with (b13563, ADR 0074).
pub const DRAFTER_MIN_ENGINE: &str = "v1.2.0";

impl DraftLaunch {
    /// The drafter that comes with the model (ADR 0074).
    pub fn own(path: PathBuf) -> Self {
        Self {
            path,
            own_type: true,
            p_min: None,
            n_min: None,
            n_max: Some(DRAFTER_N_MAX),
        }
    }
}

impl LaunchExtras {
    /// Arguments appended to the catalog's launch line.
    pub fn args(&self) -> Vec<String> {
        let mut args = Vec::new();
        if let Some(n) = self.gpu_layers {
            args.extend(["-ngl".to_owned(), n.to_string()]);
        }
        if let Some(n) = self.cpu_threads {
            args.extend(["-t".to_owned(), n.to_string()]);
        }
        if let Some(d) = &self.draft {
            args.extend(["-md".to_owned(), d.path.to_string_lossy().into_owned()]);
            // `-md` alone turns drafting on only when the draft's GGUF names a
            // type, so a plain model gets the plain draft type.
            if !d.own_type {
                args.extend(["--spec-type".to_owned(), "draft-simple".to_owned()]);
            }
            if let Some(p) = d.p_min {
                args.extend(["--spec-draft-p-min".to_owned(), p.to_string()]);
            }
            if let Some(n) = d.n_min {
                args.extend(["--spec-draft-n-min".to_owned(), n.to_string()]);
            }
            if let Some(n) = d.n_max {
                args.extend(["--spec-draft-n-max".to_owned(), n.to_string()]);
            }
        }
        if let Some(p) = &self.projector {
            args.extend(["--mmproj".to_owned(), p.to_string_lossy().into_owned()]);
        }
        if let Some(n) = self.ngram {
            args.extend(n.args().map(str::to_owned));
        }
        // llama.cpp appends every `-ot` rule, so this works with the n-gram one.
        if let Some(m) = self.moe {
            args.extend(m.args().into_iter().map(str::to_owned));
        }
        args
    }
}

/// `llama-server` arguments for the compact KV cache: q8_0 keys and values
/// take about half the memory of f16 with a barely measurable quality loss;
/// a quantised V cache needs flash attention.
pub const KV_COMPACT_ARGS: [&str; 6] = ["-fa", "on", "-ctk", "q8_0", "-ctv", "q8_0"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExitInfo {
    /// Exit code, `None` when killed by a signal.
    pub code: Option<i32>,
    /// True when we stopped it on purpose.
    pub requested: bool,
}

/// A running `llama-server`. Dropping it kills the process.
pub struct RunningServer {
    pub port: u16,
    token: String,
    pub model_path: PathBuf,
    pub started: Instant,
    kill: Option<oneshot::Sender<()>>,
    exit: watch::Receiver<Option<ExitInfo>>,
}

impl RunningServer {
    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    /// A server that is already listening on `port` with the model in
    /// `model_path`, without a process (tests).
    #[cfg(test)]
    pub(crate) fn listening(port: u16, model_path: PathBuf) -> Self {
        RunningServer {
            port,
            token: "secret".into(),
            model_path,
            started: Instant::now(),
            kill: None,
            exit: watch::channel(None).1,
        }
    }

    /// `Some` once the process has exited (crash or stop).
    pub fn exit_info(&self) -> Option<ExitInfo> {
        self.exit.borrow().clone()
    }

    /// Resolves when the process exits for any reason.
    pub fn exited(&self) -> watch::Receiver<Option<ExitInfo>> {
        self.exit.clone()
    }

    /// Kills the process and waits (briefly) until it is gone.
    pub async fn stop(mut self) {
        if let Some(kill) = self.kill.take() {
            let _ = kill.send(());
        }
        let _ = tokio::time::timeout(Duration::from_secs(10), self.exit.wait_for(|e| e.is_some()))
            .await;
    }
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        if let Some(kill) = self.kill.take() {
            let _ = kill.send(());
        }
    }
}

pub fn random_token() -> String {
    let mut buf = [0u8; 24];
    getrandom::fill(&mut buf).expect("OS random generator available");
    hex::encode(buf)
}

pub fn free_port() -> std::io::Result<u16> {
    Ok(std::net::TcpListener::bind("127.0.0.1:0")?
        .local_addr()?
        .port())
}

fn substitute(args: &[String], model: &Path, port: u16, token: &str, ctx: u32) -> Vec<String> {
    args.iter()
        .map(|a| {
            a.replace("{model_path}", &model.to_string_lossy())
                .replace("{port}", &port.to_string())
                .replace("{token}", token)
                .replace("{ctx}", &ctx.to_string())
        })
        .collect()
}

/// Command line of `llama-server` for `config`.
fn launch_args(config: &ServerConfig, port: u16, token: &str) -> Vec<String> {
    let mut args = substitute(
        &config.launch.args,
        &config.model_path,
        port,
        token,
        config.ctx,
    );
    if config.kv_compact {
        args.extend(KV_COMPACT_ARGS.iter().map(|a| (*a).to_owned()));
    }
    args.extend(config.extras.args());
    args
}

/// Last `max` lines of the engine log, for error messages.
pub fn log_tail(path: &Path, max: usize) -> String {
    let Ok(mut f) = File::open(path) else {
        return String::new();
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let _ = f.seek(SeekFrom::Start(len.saturating_sub(16 * 1024)));
    let mut buf = Vec::new();
    let _ = f.read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf);
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(max)..].join("\n")
}

/// Starts `llama-server` and waits until `/health` reports the model loaded.
pub async fn start(
    config: &ServerConfig,
    client: &reqwest::Client,
    cancel: &CancellationToken,
    on_answer: &mut (dyn FnMut() + Send),
) -> Result<RunningServer, StartError> {
    let mut answered = false;
    let port = free_port()?;
    let token = random_token();
    let args = launch_args(config, port, &token);
    if let Some(parent) = config.log_file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let log = File::create(&config.log_file)?;
    let log_err = log.try_clone()?;

    crate::vcrt::place_beside(&config.binary);
    let mut cmd = tokio::process::Command::new(&config.binary);
    cmd.args(&args)
        .current_dir(config.binary.parent().unwrap_or(Path::new(".")))
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(log_err))
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    tracing::info!(binary = %config.binary.display(), model = %config.model_path.display(), port, ctx = config.ctx, kv_compact = config.kv_compact, extras = ?config.extras, "starting llama-server");
    tracing::debug!(args = ?lokalsi_core::redact::redact(&args.join(" ")), "llama-server arguments");
    let mut child = cmd.spawn()?;
    let pid = child.id();

    let (kill_tx, kill_rx) = oneshot::channel::<()>();
    let (exit_tx, exit_rx) = watch::channel::<Option<ExitInfo>>(None);
    tokio::spawn(async move {
        let info = tokio::select! {
            status = child.wait() => ExitInfo { code: status.ok().and_then(|s| s.code()), requested: false },
            _ = kill_rx => {
                let _ = child.kill().await;
                ExitInfo { code: None, requested: true }
            }
        };
        if info.requested {
            tracing::info!(?pid, "llama-server stopped");
        } else {
            tracing::warn!(?pid, code = ?info.code, "llama-server exited unexpectedly");
        }
        let _ = exit_tx.send(Some(info));
    });

    let server = RunningServer {
        port,
        token,
        model_path: config.model_path.clone(),
        started: Instant::now(),
        kill: Some(kill_tx),
        exit: exit_rx,
    };

    let health = format!("{}/health", server.base_url());
    let deadline = Instant::now() + LOAD_TIMEOUT;
    loop {
        if let Some(info) = server.exit_info() {
            let tail = log_tail(&config.log_file, 12);
            tracing::error!(code = ?info.code, log = %tail, "llama-server failed to start");
            if let Some(missing) = crate::syslibs::detect(&tail) {
                return Err(StartError::MissingLibrary(missing));
            }
            if let Some(reason) = unsupported_model(&log_tail(&config.log_file, 60)) {
                return Err(StartError::Unsupported(reason));
            }
            return Err(StartError::Exited(
                last_error_line(&tail).unwrap_or_else(|| format!("exit code {:?}", info.code)),
            ));
        }
        if Instant::now() > deadline {
            server.stop().await;
            return Err(StartError::Timeout(LOAD_TIMEOUT.as_secs()));
        }
        if cancel.is_cancelled() {
            server.stop().await;
            return Err(StartError::Cancelled);
        }
        if let Ok(resp) = client
            .get(&health)
            .timeout(Duration::from_secs(2))
            .send()
            .await
        {
            if resp.status().is_success() {
                tracing::info!(
                    port,
                    load_ms = server.started.elapsed().as_millis() as u64,
                    "model loaded"
                );
                return Ok(server);
            }
            // 503 "Loading model": the engine is up, the model is on its way (ADR 0071).
            if !answered {
                answered = true;
                on_answer();
            }
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// HTTP client for engines on this computer. Unlike the download client it has
/// no read timeout: a working engine can be silent for minutes (long prompts,
/// songs), and a crashed one closes the connection.
pub fn local_client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(20))
        .build()
        .expect("HTTP client configuration is valid")
}

/// The line in which llama.cpp says that it does not know the model or its
/// parts. Running out of memory and damaged files are different problems.
fn unsupported_model(log: &str) -> Option<String> {
    const SIGNS: &[&str] = &[
        "unknown model architecture",
        "error loading model hyperparameters",
        "error loading model vocabulary",
        "wrong number of tensors",
        "check_tensor_dims",
        "missing tensor",
        "unknown pre-tokenizer type",
    ];
    log.lines()
        .find(|l| l.contains("error loading model") && SIGNS.iter().any(|s| l.contains(s)))
        .map(|l| l.trim().chars().take(300).collect())
}

fn last_error_line(tail: &str) -> Option<String> {
    tail.lines()
        .rev()
        .find(|l| {
            let l = l.to_lowercase();
            l.contains("error") || l.contains("failed") || l.contains("unable")
        })
        .map(|l| l.trim().chars().take(300).collect())
}

// --- chat -----------------------------------------------------------------------

/// One message of the OpenAI-style conversation sent to `llama-server`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: Option<String>,
    /// Assistant turn that asked for tools: `[{id, type, function: {name, arguments}}]`.
    pub tool_calls: Option<serde_json::Value>,
    /// Tool result turn: the call it answers.
    pub tool_call_id: Option<String>,
    /// Images of a user turn as `data:` URIs (ADR 0054); with any, `content`
    /// goes out as content parts: the text, then one `image_url` per image.
    #[serde(skip)]
    pub images: Vec<String>,
}

impl Serialize for ChatMessage {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = s.serialize_map(None)?;
        map.serialize_entry("role", &self.role)?;
        if self.images.is_empty() {
            if let Some(c) = &self.content {
                map.serialize_entry("content", c)?;
            }
        } else {
            let mut parts = Vec::with_capacity(self.images.len() + 1);
            if let Some(c) = self.content.as_deref().filter(|c| !c.is_empty()) {
                parts.push(serde_json::json!({ "type": "text", "text": c }));
            }
            parts.extend(self.images.iter().map(
                |url| serde_json::json!({ "type": "image_url", "image_url": { "url": url } }),
            ));
            map.serialize_entry("content", &parts)?;
        }
        if let Some(t) = &self.tool_calls {
            map.serialize_entry("tool_calls", t)?;
        }
        if let Some(id) = &self.tool_call_id {
            map.serialize_entry("tool_call_id", id)?;
        }
        map.end()
    }
}

impl ChatMessage {
    pub fn text(role: &str, content: impl Into<String>) -> Self {
        ChatMessage {
            role: role.into(),
            content: Some(content.into()),
            tool_calls: None,
            tool_call_id: None,
            images: Vec::new(),
        }
    }

    pub fn assistant_tool_calls(content: &str, calls: &[ToolCall]) -> Self {
        ChatMessage {
            role: "assistant".into(),
            content: (!content.is_empty()).then(|| content.to_owned()),
            tool_calls: Some(serde_json::Value::Array(
                calls
                    .iter()
                    .map(|c| serde_json::json!({ "id": c.id, "type": "function", "function": { "name": c.name, "arguments": c.arguments } }))
                    .collect(),
            )),
            tool_call_id: None,
            images: Vec::new(),
        }
    }

    pub fn tool_result(call_id: &str, content: impl Into<String>) -> Self {
        ChatMessage {
            role: "tool".into(),
            content: Some(content.into()),
            tool_calls: None,
            tool_call_id: Some(call_id.into()),
            images: Vec::new(),
        }
    }
}

/// A complete tool call requested by the model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    /// JSON text as produced by the model.
    pub arguments: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ChatParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_k: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_p: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repeat_penalty: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub presence_penalty: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop: Option<Vec<String>>,
    /// Tokens the model may spend thinking (`reasoning_budget_tokens`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_budget_tokens: Option<u32>,
    /// `{"type": "json_schema", "json_schema": {"schema": …}}` (structured output).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_format: Option<serde_json::Value>,
    /// Folder with the chat images (ADR 0054); `None` = the model cannot see,
    /// images stay out of the request. Not sent to the engine.
    #[serde(skip)]
    pub images_dir: Option<std::path::PathBuf>,
    /// Built-in tools of this answer (ADR 0051); not sent to the engine.
    #[serde(skip)]
    pub builtin: crate::builtin::BuiltinTools,
    /// Folder for the pictures the model makes with `image_create` (ADR 0071);
    /// `None` = the tool is not offered. Not sent to the engine.
    #[serde(skip)]
    pub made_images_dir: Option<std::path::PathBuf>,
    /// OpenAI `tools` a client brought along (the phone, ADR 0051): offered to the model
    /// as they are; the client runs them and sends the results back. Not stored.
    #[serde(skip)]
    pub client_tools: Vec<serde_json::Value>,
    /// Without `max_tokens` the answer may fill the context window instead of stopping
    /// at the limit of one-shot answers (ADR 0070). Not sent to the engine.
    #[serde(skip)]
    pub whole_window: bool,
}

impl ChatParams {
    /// Fills the sampling fields this request leaves open with the model's
    /// defaults from the Inspector (ADR 0036, 0044); values set by the caller win.
    pub fn with_model_defaults(mut self, d: &lokalsi_core::model_params::ModelParams) -> Self {
        self.temperature = self.temperature.or(d.temperature);
        self.top_p = self.top_p.or(d.top_p);
        self.top_k = self.top_k.or(d.top_k);
        self.min_p = self.min_p.or(d.min_p);
        self.repeat_penalty = self.repeat_penalty.or(d.repeat_penalty);
        self.presence_penalty = self.presence_penalty.or(d.presence_penalty);
        self.max_tokens = self.max_tokens.or(d.max_tokens);
        self
    }

    /// Fills the conversation fields of the desktop chat (ADR 0044): stop
    /// strings, reasoning budget and structured output.
    pub fn with_chat_defaults(mut self, d: &lokalsi_core::model_params::ModelParams) -> Self {
        if self.stop.is_none() && !d.stop.is_empty() {
            self.stop = Some(d.stop.clone());
        }
        self.reasoning_budget_tokens = self.reasoning_budget_tokens.or(d.reasoning_budget);
        if self.response_format.is_none()
            && let Some(schema) = &d.json_schema
        {
            self.response_format = Some(serde_json::json!({
                "type": "json_schema",
                "json_schema": { "name": "answer", "schema": schema },
            }));
        }
        self
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChatOutcome {
    pub content: String,
    pub reasoning: String,
    pub tokens: Option<i64>,
    pub tokens_per_second: Option<f64>,
    /// Tokens of the whole prompt (cached ones included), ADR 0041.
    pub prompt_tokens: Option<i64>,
    pub cancelled: bool,
    /// Tools the model wants to call before it can answer.
    pub tool_calls: Vec<ToolCall>,
    /// Why the engine stopped: `stop` (model ended), `length` (token limit or
    /// full context window), `tool_calls`.
    pub finish_reason: Option<String>,
    /// Tokens proposed by the draft model and accepted (ADR 0044).
    pub draft_n: Option<i64>,
    pub draft_accepted: Option<i64>,
    /// Reading the prompt (`timings.prompt_ms`, `prompt_per_second`) and
    /// writing the answer (`predicted_ms`), for the stats panel.
    pub prompt_ms: Option<f64>,
    pub prompt_per_second: Option<f64>,
    pub predicted_ms: Option<f64>,
}

impl ChatOutcome {
    /// The engine stopped because the window or the token limit was full, not
    /// because the model was done: text and tool calls may be incomplete.
    pub fn is_cut(&self) -> bool {
        !self.cancelled && self.finish_reason.as_deref() == Some("length")
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ChatError {
    #[error("connection to the engine failed: {0}")]
    Http(#[from] reqwest::Error),
    #[error("the engine returned HTTP {status}: {body}")]
    Status { status: u16, body: String },
    #[error("the engine stopped responding mid-answer")]
    Interrupted,
}

impl ChatError {
    /// llama-server rejected the prompt as longer than the context window.
    pub fn is_context_full(&self) -> bool {
        matches!(self, Self::Status { status: 400, body } if body.contains("exceed_context_size"))
    }
}

/// Failure of a `/v1/systemone` request (ADR 0024).
#[derive(Debug, thiserror::Error)]
pub enum DecideError {
    #[error("connection to the engine failed: {0}")]
    Http(#[from] reqwest::Error),
    #[error("the engine returned HTTP {status}: {body}")]
    Status { status: u16, body: String },
    #[error("unexpected answer from the engine: {0}")]
    Parse(String),
}

impl DecideError {
    /// Stable code for the UI (`errors.*`).
    pub fn code(&self) -> &'static str {
        match self {
            // 501: the model has no decision metadata (or images unsupported).
            DecideError::Status { status: 501, .. } => {
                crate::service::error_codes::NOT_DECISION_MODEL
            }
            DecideError::Status { status: 400, body } if body.contains("exceed_context_size") => {
                crate::service::error_codes::CONTEXT_FULL
            }
            DecideError::Status { status: 400, .. } => {
                crate::service::error_codes::DECISION_INVALID
            }
            _ => crate::service::error_codes::ENGINE_ERROR,
        }
    }
}

/// Typed decision at a running `llama-server` with a decision model
/// (`POST /v1/systemone`, the TypeSafe System One API, ADR 0024).
pub async fn decide_at(
    client: &reqwest::Client,
    base_url: &str,
    token: &str,
    state: &str,
    questions: &[lokalsi_core::decisions::Question],
) -> Result<lokalsi_core::decisions::Decision, DecideError> {
    let body = lokalsi_core::decisions::systemone_request(state, questions);
    let resp = client
        .post(format!("{base_url}/v1/systemone"))
        .bearer_auth(token)
        .json(&body)
        .send()
        .await?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(DecideError::Status {
            status: status.as_u16(),
            body: body.chars().take(500).collect(),
        });
    }
    let value: serde_json::Value = resp.json().await?;
    lokalsi_core::decisions::parse_systemone(questions, &value).map_err(DecideError::Parse)
}

/// One parsed SSE event of a streamed chat completion.
#[derive(Debug, Default, PartialEq)]
pub struct Delta {
    pub content: String,
    pub reasoning: String,
    pub done: bool,
    pub tokens: Option<i64>,
    pub tokens_per_second: Option<f64>,
    pub prompt_tokens: Option<i64>,
    /// `(index, id, name fragment, arguments fragment)` – streamed in pieces.
    pub tool_calls: Vec<(usize, Option<String>, String, String)>,
    pub finish_reason: Option<String>,
    pub draft_n: Option<i64>,
    pub draft_accepted: Option<i64>,
    /// Reading the prompt (`timings.prompt_ms`, `prompt_per_second`) and
    /// writing the answer (`predicted_ms`), for the stats panel.
    pub prompt_ms: Option<f64>,
    pub prompt_per_second: Option<f64>,
    pub predicted_ms: Option<f64>,
}

/// Parses one `data:` payload of `/v1/chat/completions` with `stream: true`.
pub fn parse_event(data: &str) -> Option<Delta> {
    let data = data.trim();
    if data == "[DONE]" {
        return Some(Delta {
            done: true,
            ..Default::default()
        });
    }
    let v: serde_json::Value = serde_json::from_str(data).ok()?;
    let choice = &v["choices"][0];
    let delta = &choice["delta"];
    Some(Delta {
        content: delta["content"].as_str().unwrap_or_default().to_owned(),
        reasoning: delta["reasoning_content"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        done: false,
        tokens: v["timings"]["predicted_n"]
            .as_i64()
            .or_else(|| v["usage"]["completion_tokens"].as_i64()),
        tokens_per_second: v["timings"]["predicted_per_second"].as_f64(),
        // `usage` counts the whole prompt; `timings.prompt_n` only the part
        // not served from the KV cache, so the cache is added back.
        prompt_tokens: v["usage"]["prompt_tokens"].as_i64().or_else(|| {
            v["timings"]["prompt_n"]
                .as_i64()
                .map(|n| n + v["timings"]["cache_n"].as_i64().unwrap_or(0))
        }),
        finish_reason: choice["finish_reason"].as_str().map(str::to_owned),
        draft_n: v["timings"]["draft_n"].as_i64(),
        draft_accepted: v["timings"]["draft_n_accepted"].as_i64(),
        prompt_ms: v["timings"]["prompt_ms"].as_f64(),
        prompt_per_second: v["timings"]["prompt_per_second"].as_f64(),
        predicted_ms: v["timings"]["predicted_ms"].as_f64(),
        tool_calls: delta["tool_calls"]
            .as_array()
            .map(|calls| {
                calls
                    .iter()
                    .map(|c| {
                        (
                            c["index"].as_u64().unwrap_or(0) as usize,
                            c["id"].as_str().map(str::to_owned),
                            c["function"]["name"]
                                .as_str()
                                .unwrap_or_default()
                                .to_owned(),
                            c["function"]["arguments"]
                                .as_str()
                                .unwrap_or_default()
                                .to_owned(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default(),
    })
}

/// Pulls `<tool_call>{"name": …, "arguments": {…}}</tool_call>` blocks out of
/// plain text. Returns the text without them and the parsed calls; blocks that
/// are not valid JSON with a `name` stay in the text.
pub fn extract_text_tool_calls(text: &str) -> (String, Vec<ToolCall>) {
    const OPEN: &str = "<tool_call>";
    const CLOSE: &str = "</tool_call>";
    let mut rest = String::new();
    let mut calls = Vec::new();
    let mut tail = text;
    while let Some(start) = tail.find(OPEN) {
        let after = &tail[start + OPEN.len()..];
        let Some(end) = after.find(CLOSE) else { break };
        let block = after[..end].trim();
        let parsed = serde_json::from_str::<serde_json::Value>(block)
            .ok()
            .and_then(|v| {
                let name = v["name"].as_str()?.to_owned();
                let args = match &v["arguments"] {
                    serde_json::Value::String(s) => s.clone(),
                    serde_json::Value::Null => "{}".to_owned(),
                    other => other.to_string(),
                };
                Some((name, args))
            });
        match parsed {
            Some((name, arguments)) => {
                rest.push_str(&tail[..start]);
                calls.push(ToolCall {
                    id: format!("call_text_{}", calls.len()),
                    name,
                    arguments,
                });
            }
            None => rest.push_str(&tail[..start + OPEN.len() + end + CLOSE.len()]),
        }
        tail = &after[end + CLOSE.len()..];
    }
    rest.push_str(tail);
    (rest.trim().to_owned(), calls)
}

/// Streams a chat completion. `on_delta(content, reasoning)` gets every
/// fragment; both are empty while the model writes a tool call. Cancelling drops the HTTP stream, which makes `llama-server`
/// stop generating (PRD §8.1); partial text is returned with `cancelled`.
#[allow(clippy::too_many_arguments)] // mirrors the request fields; a struct would only add noise
pub async fn stream_chat_at(
    client: &reqwest::Client,
    base_url: &str,
    token: &str,
    messages: &[ChatMessage],
    tools: &[serde_json::Value],
    params: &ChatParams,
    cancel: &CancellationToken,
    on_delta: &mut (dyn FnMut(&str, &str) + Send),
) -> Result<ChatOutcome, ChatError> {
    let mut body = serde_json::json!({
        "messages": messages,
        "stream": true,
        "stream_options": { "include_usage": true },
    });
    if !tools.is_empty() {
        body["tools"] = serde_json::Value::Array(tools.to_vec());
    }
    if let (Some(obj), serde_json::Value::Object(p)) = (
        body.as_object_mut(),
        serde_json::to_value(params).unwrap_or_default(),
    ) {
        obj.extend(p);
    }
    let req = client
        .post(format!("{base_url}/v1/chat/completions"))
        .bearer_auth(token)
        .json(&body);
    let resp = tokio::select! {
        r = req.send() => r?,
        _ = cancel.cancelled() => return Ok(ChatOutcome { cancelled: true, ..Default::default() }),
    };
    if !resp.status().is_success() {
        let status = resp.status().as_u16();
        let body = resp
            .text()
            .await
            .unwrap_or_default()
            .chars()
            .take(500)
            .collect();
        return Err(ChatError::Status { status, body });
    }

    let mut out = ChatOutcome::default();
    let mut stream = resp.bytes_stream();
    let mut buf = String::new();
    loop {
        let chunk = tokio::select! {
            c = stream.next() => c,
            _ = cancel.cancelled() => {
                out.cancelled = true;
                return Ok(out);
            }
        };
        let Some(chunk) = chunk else {
            // Stream ended without [DONE]: the engine died or cut the connection.
            return Err(ChatError::Interrupted);
        };
        let chunk = chunk.map_err(|_| ChatError::Interrupted)?;
        buf.push_str(&String::from_utf8_lossy(&chunk));
        while let Some(pos) = buf.find('\n') {
            let line: String = buf.drain(..=pos).collect();
            let Some(data) = line.trim_end().strip_prefix("data:") else {
                continue;
            };
            let Some(delta) = parse_event(data) else {
                continue;
            };
            if delta.done {
                out.tool_calls.retain(|t| !t.name.is_empty());
                if !tools.is_empty() && out.tool_calls.is_empty() {
                    // Fallback: the chat template was not recognised by llama-server
                    // and the call arrived as text (Hermes / Bielik `<tool_call>`).
                    let (rest, calls) = extract_text_tool_calls(&out.content);
                    if !calls.is_empty() {
                        tracing::debug!(
                            count = calls.len(),
                            "tool calls recovered from text output"
                        );
                        out.content = rest;
                        out.tool_calls = calls;
                    }
                }
                return Ok(out);
            }
            let writes_call = !delta.tool_calls.is_empty();
            for (index, id, name, args) in delta.tool_calls {
                while out.tool_calls.len() <= index {
                    out.tool_calls.push(ToolCall {
                        id: String::new(),
                        name: String::new(),
                        arguments: String::new(),
                    });
                }
                let call = &mut out.tool_calls[index];
                if let Some(id) = id {
                    call.id = id;
                }
                call.name.push_str(&name);
                call.arguments.push_str(&args);
            }
            if !delta.content.is_empty() || !delta.reasoning.is_empty() {
                out.content.push_str(&delta.content);
                out.reasoning.push_str(&delta.reasoning);
                on_delta(&delta.content, &delta.reasoning);
            } else if writes_call {
                on_delta("", "");
            }
            if delta.tokens.is_some() {
                out.tokens = delta.tokens;
            }
            if delta.tokens_per_second.is_some() {
                out.tokens_per_second = delta.tokens_per_second;
            }
            if delta.prompt_tokens.is_some() {
                out.prompt_tokens = delta.prompt_tokens;
            }
            if delta.finish_reason.is_some() {
                out.finish_reason = delta.finish_reason;
            }
            if delta.draft_n.is_some() {
                out.draft_n = delta.draft_n;
                out.draft_accepted = delta.draft_accepted;
            }
            if delta.prompt_ms.is_some() {
                out.prompt_ms = delta.prompt_ms;
                out.prompt_per_second = delta.prompt_per_second;
            }
            if delta.predicted_ms.is_some() {
                out.predicted_ms = delta.predicted_ms;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_defaults_fill_only_open_fields() {
        let defaults = lokalsi_core::model_params::ModelParams {
            temperature: Some(0.2),
            top_p: Some(0.9),
            top_k: Some(40),
            min_p: Some(0.1),
            max_tokens: Some(500),
            stop: vec!["###".into()],
            reasoning_budget: Some(256),
            json_schema: Some(serde_json::json!({ "type": "object" })),
            ..Default::default()
        };
        let caller = ChatParams {
            temperature: Some(1.0),
            ..Default::default()
        };
        let p = caller.with_model_defaults(&defaults);
        assert_eq!(p.temperature, Some(1.0), "the caller's value wins");
        assert_eq!(p.top_p, Some(0.9));
        assert_eq!(p.top_k, Some(40));
        assert_eq!((p.min_p, p.max_tokens), (Some(0.1), Some(500)));
        assert_eq!(p.stop, None, "conversation values only in the chat");
        assert_eq!(p.response_format, None);
        let chat = p.with_chat_defaults(&defaults);
        assert_eq!(chat.stop, Some(vec!["###".to_owned()]));
        assert_eq!(chat.reasoning_budget_tokens, Some(256));
        assert_eq!(
            chat.response_format.unwrap()["json_schema"]["schema"],
            serde_json::json!({ "type": "object" })
        );
        let auto = ChatParams::default()
            .with_model_defaults(&Default::default())
            .with_chat_defaults(&Default::default());
        assert_eq!(
            serde_json::to_value(&auto).unwrap(),
            serde_json::json!({}),
            "Auto sends nothing"
        );
    }

    #[test]
    fn parses_stream_events() {
        let d = parse_event(r#"{"choices":[{"delta":{"content":"Cześć"}}]}"#).unwrap();
        assert_eq!(d.content, "Cześć");
        let r = parse_event(r#"{"choices":[{"delta":{"reasoning_content":"hmm"}}]}"#).unwrap();
        assert_eq!(r.reasoning, "hmm");
        let t = parse_event(r#"{"choices":[{"delta":{},"finish_reason":"stop"}],"timings":{"predicted_n":42,"predicted_per_second":55.5,"prompt_ms":120.5,"prompt_per_second":800.0,"predicted_ms":756.8}}"#).unwrap();
        assert_eq!(t.tokens, Some(42));
        assert_eq!(
            (t.prompt_ms, t.prompt_per_second, t.predicted_ms),
            (Some(120.5), Some(800.0), Some(756.8))
        );
        assert_eq!(t.tokens_per_second, Some(55.5));
        assert_eq!(t.finish_reason.as_deref(), Some("stop"));
        assert!(parse_event(" [DONE]").unwrap().done);
        let s = parse_event(r#"{"choices":[],"timings":{"draft_n":30,"draft_n_accepted":21}}"#)
            .unwrap();
        assert_eq!((s.draft_n, s.draft_accepted), (Some(30), Some(21)));
        assert!(parse_event("not json").is_none());
        let u =
            parse_event(r#"{"choices":[],"usage":{"prompt_tokens":1200,"completion_tokens":30}}"#)
                .unwrap();
        assert_eq!((u.prompt_tokens, u.tokens), (Some(1200), Some(30)));
        let c = parse_event(r#"{"choices":[],"timings":{"prompt_n":200,"cache_n":1000}}"#).unwrap();
        assert_eq!(c.prompt_tokens, Some(1200), "cached tokens count too");
    }

    #[test]
    fn parses_streamed_tool_calls() {
        let d = parse_event(r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"grafana__search","arguments":"{\"q"}}]}}]}"#).unwrap();
        assert_eq!(
            d.tool_calls,
            vec![(
                0,
                Some("call_1".into()),
                "grafana__search".into(),
                "{\"q".into()
            )]
        );
    }

    #[test]
    fn recovers_tool_calls_from_text() {
        let text = "Sprawdzę.\n<tool_call>{\"name\": \"grafana__search_dashboards\", \"arguments\": {\"query\": \"\"}}</tool_call>";
        let (rest, calls) = extract_text_tool_calls(text);
        assert_eq!(rest, "Sprawdzę.");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].name, "grafana__search_dashboards");
        assert_eq!(calls[0].arguments, r#"{"query":""}"#);

        let (rest, calls) = extract_text_tool_calls("<tool_call>not json</tool_call> ok");
        assert!(calls.is_empty());
        assert_eq!(rest, "<tool_call>not json</tool_call> ok");
        assert!(extract_text_tool_calls("plain").1.is_empty());
    }

    #[test]
    fn substitutes_launch_placeholders() {
        let args = vec![
            "-m".into(),
            "{model_path}".into(),
            "--port".into(),
            "{port}".into(),
            "--api-key".into(),
            "{token}".into(),
            "-c".into(),
            "{ctx}".into(),
        ];
        let out = substitute(&args, Path::new("/m/x.gguf"), 4242, "tok", 8192);
        assert_eq!(
            out,
            [
                "-m",
                "/m/x.gguf",
                "--port",
                "4242",
                "--api-key",
                "tok",
                "-c",
                "8192"
            ]
        );
    }

    #[test]
    fn images_go_out_as_content_parts() {
        let plain = serde_json::to_value(ChatMessage::text("user", "hej")).unwrap();
        assert_eq!(
            plain,
            serde_json::json!({ "role": "user", "content": "hej" })
        );
        let mut m = ChatMessage::text("user", "Co to?");
        m.images = vec!["data:image/png;base64,AAAA".into()];
        assert_eq!(
            serde_json::to_value(&m).unwrap(),
            serde_json::json!({ "role": "user", "content": [
                { "type": "text", "text": "Co to?" },
                { "type": "image_url", "image_url": { "url": "data:image/png;base64,AAAA" } }
            ] })
        );
        m.content = Some(String::new());
        let parts = serde_json::to_value(&m).unwrap()["content"].clone();
        assert_eq!(parts.as_array().unwrap().len(), 1, "no empty text part");
        let call = ChatMessage::tool_result("c1", "42");
        assert_eq!(serde_json::to_value(call).unwrap()["tool_call_id"], "c1");
    }

    #[test]
    fn projector_is_passed_as_mmproj() {
        let extras = LaunchExtras {
            projector: Some(PathBuf::from("/m/mmproj-F16.gguf")),
            ..LaunchExtras::default()
        };
        assert_eq!(extras.args(), ["--mmproj", "/m/mmproj-F16.gguf"]);
    }

    #[test]
    fn ngram_table_goes_to_ram_only_with_32_gb_free() {
        assert_eq!(
            NgramPlacement::for_free_ram(Some(40_000)),
            NgramPlacement::Ram
        );
        assert_eq!(
            NgramPlacement::for_free_ram(Some(32_768)),
            NgramPlacement::Ram
        );
        assert_eq!(
            NgramPlacement::for_free_ram(Some(32_767)),
            NgramPlacement::Disk
        );
        assert_eq!(NgramPlacement::for_free_ram(None), NgramPlacement::Disk);
        let ram = LaunchExtras {
            ngram: Some(NgramPlacement::Ram),
            ..LaunchExtras::default()
        };
        assert_eq!(
            ram.args(),
            ["-ot", "per_layer_token_embd=CPU", "-lzm", "off"]
        );
        let disk = LaunchExtras {
            ngram: Some(NgramPlacement::Disk),
            ..LaunchExtras::default()
        };
        assert_eq!(disk.args()[3], "on");
        assert!(
            LaunchExtras::default().args().is_empty(),
            "other models get no flags"
        );
    }

    #[test]
    fn moe_experts_go_to_ram_next_to_the_ngram_table() {
        let fit = LaunchExtras {
            moe: Some(MoePlacement::Fit),
            ..LaunchExtras::default()
        };
        assert_eq!(fit.args(), ["--moe-cache-fit"]);
        let qwen4 = LaunchExtras {
            ngram: Some(NgramPlacement::Ram),
            moe: Some(MoePlacement::ExpertsInRam),
            ..LaunchExtras::default()
        };
        assert_eq!(
            qwen4.args(),
            [
                "-ot",
                "per_layer_token_embd=CPU",
                "-lzm",
                "off",
                "-ot",
                r"\.ffn_(up|down|gate|gate_up)_(ch|)exps=CPU",
                "--moe-cache-fit"
            ]
        );
        let manual = LaunchExtras {
            gpu_layers: Some(20),
            ..LaunchExtras::default()
        };
        assert_eq!(manual.args(), ["-ngl", "20"], "no MoE flags of its own");
    }

    #[test]
    fn compact_kv_adds_flash_attention_and_q8_cache() {
        let mut config = ServerConfig {
            binary: PathBuf::from("llama-server"),
            model_path: PathBuf::from("/m/x.gguf"),
            ctx: 8192,
            kv_compact: false,
            extras: LaunchExtras::default(),
            log_file: PathBuf::from("log"),
            launch: crate::manifest::EngineManifest::llama_cpp().launch,
        };
        let plain = launch_args(&config, 1, "t");
        assert!(!plain.iter().any(|a| a == "-ctk"));
        assert!(
            !plain.iter().any(|a| a == "-ngl"),
            "Auto leaves it to the engine"
        );
        config.kv_compact = true;
        let compact = launch_args(&config, 1, "t");
        assert_eq!(compact[plain.len()..], KV_COMPACT_ARGS.map(String::from));
        config.extras.gpu_layers = Some(0);
        let cpu = launch_args(&config, 1, "t");
        assert_eq!(cpu[compact.len()..], ["-ngl", "0"]);
        config.extras = LaunchExtras {
            gpu_layers: None,
            cpu_threads: Some(6),
            draft: Some(DraftLaunch {
                path: PathBuf::from("/m/small.gguf"),
                own_type: false,
                p_min: Some(0.75),
                n_min: None,
                n_max: Some(16),
            }),
            projector: None,
            ngram: None,
            moe: None,
        };
        let spec = launch_args(&config, 1, "t");
        assert_eq!(
            spec[compact.len()..],
            [
                "-t",
                "6",
                "-md",
                "/m/small.gguf",
                "--spec-type",
                "draft-simple",
                "--spec-draft-p-min",
                "0.75",
                "--spec-draft-n-max",
                "16"
            ]
        );
    }

    #[test]
    fn drafter_of_the_model_picks_its_own_type() {
        let extras = LaunchExtras {
            draft: Some(DraftLaunch::own(PathBuf::from("/m/dflash.gguf"))),
            ..LaunchExtras::default()
        };
        assert_eq!(
            extras.args(),
            ["-md", "/m/dflash.gguf", "--spec-draft-n-max", "4"]
        );
    }

    #[test]
    fn finds_error_lines_in_log() {
        let tail = "load: ok\nllama_model_load: error loading model: invalid magic\nmain: exiting";
        assert_eq!(
            last_error_line(tail).unwrap(),
            "llama_model_load: error loading model: invalid magic"
        );
    }

    #[test]
    fn tells_unsupported_models_from_other_failures() {
        // Lines of llama-server b13563 for models made for Ollama's own engine.
        for line in [
            "0.00.382.712 E llama_model_load: error loading model: unknown model architecture: 'glm4moelite'",
            "0.01.021.807 E llama_model_load: error loading model: done_getting_tensors: wrong number of tensors; expected 1014, got 658",
            "0.00.806.472 E llama_model_load: error loading model: error loading model hyperparameters: key not found in model: qwen3vl.rope.dimension_sections",
            "0.00.630.168 E llama_model_load: error loading model: check_tensor_dims: tensor 'token_embd_norm.weight' not found",
        ] {
            let log = format!("load: ok\n{line}\nmain: exiting due to model loading error");
            assert_eq!(unsupported_model(&log).as_deref(), Some(line));
        }
        for line in [
            "llama_model_load: error loading model: unable to allocate CUDA0 buffer",
            "llama_model_load: error loading model: invalid magic",
            "main: error loading model",
        ] {
            assert_eq!(unsupported_model(line), None, "{line}");
        }
    }

    #[test]
    fn tokens_are_random() {
        assert_ne!(random_token(), random_token());
        assert_eq!(random_token().len(), 48);
    }
}
