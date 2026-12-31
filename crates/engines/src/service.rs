//! Engine manager + chat jobs for llama.cpp (V5 and the Chat mode of V2).
//!
//! * install / uninstall builds from the manifest,
//! * keep at most one model loaded in `llama-server`, (re)starting it on demand,
//! * run chat jobs one at a time; cancelling drops the stream (PRD §8.1),
//! * a crashed engine never takes the app down: the job fails with a message,
//!   the state becomes `crashed`, and the next request starts it again.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use lokalsi_core::catalog::DRAFTER_BUFFERS_MB;
use lokalsi_core::chats::{Chats, ContextUsage, Message, MessageStatus, Role};
use lokalsi_core::db::{Db, DbError, now_secs};
use lokalsi_core::model_params::{ContextOverflow, ModelParams, ModelSettings};
use lokalsi_hwprobe::{ESTIMATE_CTX_TOKENS, kv_per_1k_mb};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use crate::activity::{Activity, Slot, Source, Tracked};
use crate::builtin;
use crate::images::{self, ImageMaker};
use crate::install::{self, InstallError};
use crate::llama::{
    self, ChatError, ChatMessage, ChatParams, DraftLaunch, LaunchExtras, RunningServer,
    ServerConfig, StartError,
};
use crate::manifest::{Build, EngineManifest};
use crate::scheduler::Scheduler;
use crate::tools::{
    Decision, MAX_TOOL_ROUNDS, ToolCallRecord, ToolCallStatus, ToolDef, ToolHost, denied_result,
    preview,
};

/// Context window used when starting `llama-server`.
pub const DEFAULT_CTX: u32 = 8192;
/// Error codes stored on failed messages, translated in the UI (`chat.errors.*`).
pub mod error_codes {
    pub const ENGINE_MISSING: &str = "engine_missing";
    pub const ENGINE_INSTALL: &str = "engine_install_failed";
    pub const ENGINE_START: &str = "engine_start_failed";
    pub const ENGINE_CRASHED: &str = "engine_crashed";
    pub const MODEL_FILES: &str = "model_files_missing";
    /// The engine does not know this kind of model (ADR 0069).
    pub const MODEL_UNSUPPORTED: &str = "model_unsupported";
    pub const ENGINE_ERROR: &str = "engine_error";
    pub const INTERRUPTED: &str = "interrupted";
    /// Prompt (history + tool descriptions) does not fit the context window.
    pub const CONTEXT_FULL: &str = "context_full";
    /// The answer ran out of room before its end (ADR 0070); its text is kept.
    pub const ANSWER_CUT: &str = "answer_cut";
    /// A system library is missing (ADR 0017); the detail is the apt package.
    pub const MISSING_LIBRARY: &str = "engine_missing_library";
    /// The decision request is malformed (ADR 0024).
    pub const DECISION_INVALID: &str = "decision_invalid";
    /// The loaded model cannot answer typed questions (not a decision model).
    pub const NOT_DECISION_MODEL: &str = "not_decision_model";
}

/// Error codes stored on failed jobs (`jobs.errors.*` in the UI).
pub mod job_errors {
    pub use super::error_codes::*;
    /// No build of the engine runs on this computer (ADR 0015).
    pub const ENGINE_UNAVAILABLE: &str = "engine_unavailable";
    pub const AUDIO_UNSUPPORTED: &str = "audio_unsupported";
    pub const OUT_OF_MEMORY: &str = "out_of_memory";
    pub const NO_RESULT: &str = "no_result";
    /// The reference recording of a voice is gone.
    pub const VOICE_MISSING: &str = "voice_missing";
    /// The chosen model cannot speak with a cloned voice.
    pub const VOICE_UNSUPPORTED: &str = "voice_unsupported";
}

/// Largest context window started automatically for tool use.
pub const MAX_TOOLS_CTX: u32 = 32768;
/// Largest window the local server loads for agents (ADR 0028): some agents
/// (Hermes) need 64k for their tool descriptions and memory.
pub const MAX_SERVER_CTX: u32 = 65536;
/// Smallest context window ever started.
pub const MIN_CTX: u32 = 2048;
/// Context choice "Max" in the settings (ADR 0042): the window the model was
/// trained for, read from its GGUF file.
pub const CTX_MAX: u32 = 0;
/// "Max" for a model whose file does not say how long its window is.
pub const CTX_MAX_FALLBACK: u32 = 131_072;

/// Turns the context choice from the settings into tokens: `None` stays
/// automatic, [`CTX_MAX`] becomes the trained window of the model in `path`.
pub fn chosen_ctx(choice: Option<u32>, path: &Path) -> Option<u32> {
    match choice {
        Some(CTX_MAX) => {
            let trained = lokalsi_core::gguf::context_length(path)
                .inspect_err(
                    |e| tracing::warn!(error = %e, "cannot read the model's context length"),
                )
                .ok()
                .flatten()
                .filter(|&n| n >= MIN_CTX)
                .unwrap_or(CTX_MAX_FALLBACK);
            tracing::debug!(trained, "context choice Max");
            Some(trained)
        }
        other => other,
    }
}
/// GPU memory kept free next to the model and its context.
const CTX_RESERVE_MB: u64 = 512;

/// Largest automatic context window for a model of `model_mb` in a memory
/// budget of `budget_mb` (GPU, or the unified-memory share). The KV cache is
/// estimated as ~2% of the model size per 1 000 tokens (e.g. 11B Q6_K ≈ 9 GB
/// → ≈ 180 MB per 1k tokens), rounded down to a power of two. Small cards get
/// small windows; large windows need a lot of free VRAM.
pub fn ctx_limit(budget_mb: Option<u64>, model_mb: u64) -> u32 {
    ctx_plan(budget_mb, model_mb).ctx_limit
}

/// Context budget of one load: the largest automatic window and whether the
/// KV cache is stored compactly to get it (ADR 0021).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CtxPlan {
    pub ctx_limit: u32,
    /// Start `llama-server` with flash attention and a q8_0 KV cache, which
    /// takes about half the memory of the default f16 cache.
    pub kv_compact: bool,
}

/// Picks the KV cache format: the default f16 cache when memory is plentiful
/// (the largest automatic window fits), otherwise the compact q8_0 cache at
/// half the size per token, which gives tight cards such as 8 GB ones a usable
/// window. The model's estimate already includes an 8k f16 cache
/// ([`ESTIMATE_CTX_TOKENS`]); the compact window is computed without it.
pub fn ctx_plan(budget_mb: Option<u64>, model_mb: u64) -> CtxPlan {
    ctx_plan_up_to(budget_mb, model_mb, MAX_TOOLS_CTX)
}

/// [`ctx_plan`] with a different largest window (the server's
/// [`MAX_SERVER_CTX`]).
pub fn ctx_plan_up_to(budget_mb: Option<u64>, model_mb: u64, max: u32) -> CtxPlan {
    ctx_plan_measured(budget_mb, model_mb, max, None)
}

/// [`ctx_plan_up_to`] with the f16 KV cache per 1 000 tokens read from the
/// model file ([`measured_kv_per_1k_mb`], ADR 0063). Without it the cache is
/// guessed from the model size, which is far too much for hybrid models such
/// as Qwen 3.5/4 (only every 4th layer keeps a cache): a 35B model then got
/// a 16k window on a 24 GB card where 64k fits.
pub fn ctx_plan_measured(
    budget_mb: Option<u64>,
    model_mb: u64,
    max: u32,
    measured_kv_per_1k: Option<u64>,
) -> CtxPlan {
    let Some(budget) = budget_mb else {
        return CtxPlan {
            ctx_limit: DEFAULT_CTX,
            kv_compact: false,
        };
    };
    let guess = kv_per_1k_mb(model_mb);
    // The catalog's estimate holds the weights and an 8k cache of the guessed size.
    let weights = model_mb.saturating_sub(guess * ESTIMATE_CTX_TOKENS / 1024);
    let (base, kv_per_1k, compact_min) = match measured_kv_per_1k {
        Some(kv) => (weights, kv.max(1), 1),
        None => (model_mb, guess, 8),
    };
    let full = window(budget, base, kv_per_1k, max);
    if full >= max {
        return CtxPlan {
            ctx_limit: full,
            kv_compact: false,
        };
    }
    CtxPlan {
        ctx_limit: window(budget, weights, (kv_per_1k / 2).max(compact_min), max).max(full),
        kv_compact: true,
    }
}

/// True when the weights of a model of `model_mb` (catalog estimate) and a
/// [`MIN_CTX`] compact cache fit in `budget_mb`, worked out like
/// [`ctx_plan_measured`]; an unknown budget fits (ADR 0067).
pub fn weights_fit(budget_mb: Option<u64>, model_mb: u64, measured_kv_per_1k: Option<u64>) -> bool {
    let Some(budget) = budget_mb else {
        return true;
    };
    let guess = kv_per_1k_mb(model_mb);
    let weights = model_mb.saturating_sub(guess * ESTIMATE_CTX_TOKENS / 1024);
    // MIN_CTX (2k) tokens of q8_0 cache take as much as 1k tokens of f16.
    let kv = measured_kv_per_1k.unwrap_or(guess);
    weights + kv + CTX_RESERVE_MB <= budget
}

/// GPU memory of the drafter in `path`: its file and buffers (ADR 0074);
/// `None` when the file is gone.
fn drafter_mb(path: &Path) -> Option<u64> {
    let bytes = std::fs::metadata(path).ok()?.len();
    Some(bytes.div_ceil(1024 * 1024) + DRAFTER_BUFFERS_MB)
}

/// GPU memory of a model of `model_mb` (catalog estimate) with a window of
/// `ctx` tokens, and the reserve next to it.
fn model_need_mb(model_mb: u64, measured_kv_per_1k: Option<u64>, ctx: u32, compact: bool) -> u64 {
    let guess = kv_per_1k_mb(model_mb);
    let weights = model_mb.saturating_sub(guess * ESTIMATE_CTX_TOKENS / 1024);
    let kv = measured_kv_per_1k.unwrap_or(guess) * u64::from(ctx) / 1024;
    let kv = if compact { kv.div_ceil(2) } else { kv };
    weights + kv + CTX_RESERVE_MB
}

/// The running server also serves a request that wants `wanted` (ADR 0074):
/// the arguments are the same, or differ only in whether the model's own
/// drafter is on. The chat and the local server weigh it with different
/// windows, and reloading the model in turns costs more than the drafter gives.
/// A drafter downloaded after the load (`since`, seconds) is worth a reload.
fn launch_still_good(loaded: &LaunchExtras, wanted: &LaunchExtras, since: i64) -> bool {
    if loaded == wanted {
        return true;
    }
    let own = |e: &LaunchExtras| e.draft.as_ref().is_none_or(|d| d.own_type);
    let plain = |e: &LaunchExtras| LaunchExtras {
        draft: None,
        ..e.clone()
    };
    let arrived = |d: &DraftLaunch| {
        let modified = std::fs::metadata(&d.path).and_then(|m| m.modified()).ok();
        modified
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .is_some_and(|t| t.as_secs() as i64 > since)
    };
    own(loaded)
        && own(wanted)
        && plain(loaded) == plain(wanted)
        && (loaded.draft.is_some() || !wanted.draft.as_ref().is_some_and(arrived))
}

/// Decides whether the model's own `drafter` is loaded (ADR 0074) and lowers
/// `budget_mb` by its memory when it is. It must fit next to the weights and
/// the whole window (`ctx_size`, else the automatic one): moving layers to RAM
/// or a smaller window would cost more than it gives. Off for an unknown budget.
pub fn plan_drafter(
    budget_mb: Option<u64>,
    model_mb: u64,
    measured_kv_per_1k: Option<u64>,
    max: u32,
    ctx_size: Option<u32>,
    drafter: Option<PathBuf>,
) -> (Option<u64>, Option<PathBuf>) {
    let (Some(budget), Some(path)) = (budget_mb, drafter) else {
        return (budget_mb, None);
    };
    let Some(size) = drafter_mb(&path) else {
        return (budget_mb, None);
    };
    let left = budget.saturating_sub(size);
    let plan = |b| ctx_plan_measured(Some(b), model_mb, max, measured_kv_per_1k);
    let (alone, with) = (plan(budget), plan(left));
    let ctx = ctx_size.unwrap_or(alone.ctx_limit);
    let fits = model_need_mb(model_mb, measured_kv_per_1k, ctx, with.kv_compact) <= left;
    tracing::debug!(
        size_mb = size,
        budget_mb = budget,
        ctx,
        fits,
        "drafter of the model"
    );
    if fits {
        (Some(left), Some(path))
    } else {
        (budget_mb, None)
    }
}

/// Where the experts of `req` go (ADR 0067). Only a MoE model on Auto layers
/// gets a placement: `-ngl` set in the Inspector is the user's own choice.
/// A model with an n-gram table has its own `-ot` rule, with which llama.cpp
/// decides nothing, so the app moves its experts when the weights do not fit.
pub fn moe_placement(
    req: &LoadRequest,
    gpu_layers: Option<u32>,
    engine_ready: bool,
) -> Option<llama::MoePlacement> {
    if !req.moe || gpu_layers.is_some() || !engine_ready {
        return None;
    }
    match (req.ngram_table, req.weights_fit_gpu) {
        (false, _) => Some(llama::MoePlacement::Fit),
        (true, true) => None,
        (true, false) => Some(llama::MoePlacement::ExpertsInRam),
    }
}

/// Safety margin on a measured KV cache, for llama.cpp's buffers that grow
/// with the window.
const KV_MARGIN_PERCENT: u64 = 20;

/// f16 KV cache per 1 000 tokens of the model in `path`, in MB with
/// [`KV_MARGIN_PERCENT`], read from its GGUF metadata; `None` when the file
/// does not say (the guess from the model size is used then). Cached per file.
pub fn measured_kv_per_1k_mb(path: &Path) -> Option<u64> {
    static CACHE: Mutex<Option<HashMap<PathBuf, Option<u64>>>> = Mutex::new(None);
    if let Some(hit) = CACHE
        .lock()
        .ok()
        .and_then(|c| c.as_ref().and_then(|m| m.get(path).copied()))
    {
        return hit;
    }
    let bytes = lokalsi_core::gguf::kv_bytes_per_token(path)
        .inspect_err(|e| tracing::warn!(error = %e, "cannot read the model's attention layout"))
        .ok()
        .flatten();
    let mb = bytes.map(|b| {
        let with_margin = b * 1024 * (100 + KV_MARGIN_PERCENT) / 100;
        with_margin.div_ceil(1024 * 1024).max(1)
    });
    tracing::debug!(path = %path.display(), kv_per_1k_mb = ?mb, "KV cache size from the model file");
    if let Ok(mut c) = CACHE.lock() {
        c.get_or_insert_with(HashMap::new)
            .insert(path.to_path_buf(), mb);
    }
    mb
}

/// Tokens of KV cache at `kv_per_1k` MB per 1 000 tokens that fit next to
/// `base_mb`, rounded down to a power of two within `MIN_CTX..=max`.
fn window(budget: u64, base_mb: u64, kv_per_1k: u64, max: u32) -> u32 {
    let free = budget.saturating_sub(base_mb + CTX_RESERVE_MB);
    let tokens = (free * 1024 / kv_per_1k).min(u64::from(max)) as u32;
    if tokens < MIN_CTX {
        return MIN_CTX;
    }
    // Round down to a power of two.
    1 << (31 - tokens.leading_zeros())
}

/// Room left for the conversation and the answer next to tool descriptions.
const CTX_HEADROOM: u32 = 6144;

/// Room for a one-shot answer when the caller sets no limit: thinking models
/// spend thousands of tokens before they answer (4096 was not enough for a
/// 1.7B model that thinks aloud: the phone got no answer at all).
pub const DEFAULT_ANSWER_TOKENS: u32 = 16_384;

/// `max_tokens` of a one-shot completion without its own limit (pipelines,
/// answers sent to the phone in one piece): [`DEFAULT_ANSWER_TOKENS`] plus about as much as the prompt (≈3
/// characters per token), so a translation of a long text still fits, but
/// never more than what is left of the context window `ctx`.
pub fn default_answer_tokens(messages: &[llama::ChatMessage], ctx: u32) -> u32 {
    let chars: usize = messages
        .iter()
        .filter_map(|m| m.content.as_deref())
        .map(|c| c.chars().count())
        .sum();
    let prompt = u32::try_from(chars / 3).unwrap_or(u32::MAX);
    let left = ctx.saturating_sub(prompt).max(256);
    DEFAULT_ANSWER_TOKENS.saturating_add(prompt).min(left)
}

/// Context window for a chat offering `tools`: the default without tools,
/// otherwise enough for their descriptions (≈3 characters per token) plus
/// headroom, rounded up to a power of two and capped at [`MAX_TOOLS_CTX`].
pub fn context_for(tools: &[serde_json::Value]) -> u32 {
    if tools.is_empty() {
        return DEFAULT_CTX;
    }
    let chars: usize = tools.iter().map(|t| t.to_string().len()).sum();
    let need = (chars / 3) as u32 + CTX_HEADROOM;
    need.next_power_of_two().clamp(DEFAULT_CTX, MAX_TOOLS_CTX)
}

/// Context window whose f16 cache fits in the memory the catalog estimate already
/// sets aside for a guessed 8k one (ADR 0070). Models with a small real cache
/// (sliding window, hybrid) get a longer chat without taking memory from other
/// models. Without a measured cache: [`DEFAULT_CTX`].
fn reserved_ctx(model_mb: u64, measured_kv_per_1k: Option<u64>) -> u32 {
    let Some(kv) = measured_kv_per_1k else {
        return DEFAULT_CTX;
    };
    let reserved = kv_per_1k_mb(model_mb) * ESTIMATE_CTX_TOKENS / 1024;
    let tokens = (reserved * 1024 / kv.max(1)).min(u64::from(MAX_TOOLS_CTX)) as u32;
    if tokens < DEFAULT_CTX {
        return DEFAULT_CTX;
    }
    // Round down to a power of two.
    1 << (31 - tokens.leading_zeros())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineState {
    NotInstalled,
    Installing,
    Stopped,
    Starting,
    Running,
    Crashed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledBuild {
    pub build_id: String,
    pub version: String,
    pub backend: String,
    pub dir: PathBuf,
    pub installed_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildOption {
    pub id: String,
    pub backend: String,
    pub size: u64,
    pub recommended: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadedModel {
    pub model_id: String,
    pub variant_id: String,
    pub name: String,
    pub memory_estimate_mb: u64,
    pub since: i64,
    /// Context window the server was started with.
    #[serde(default)]
    pub ctx: u32,
    /// Started with the compact (q8_0) KV cache.
    #[serde(default)]
    pub kv_compact: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineStatus {
    pub id: String,
    pub name: String,
    pub version: String,
    pub capabilities: Vec<crate::Capability>,
    pub license: String,
    pub state: EngineState,
    pub installed: Option<InstalledBuild>,
    /// `true` when the installed build is not the manifest's version.
    pub update_available: bool,
    pub builds: Vec<BuildOption>,
    /// `(done, total)` bytes while installing.
    pub install_progress: Option<(u64, u64)>,
    pub loaded: Option<LoadedModel>,
    pub error: Option<String>,
    pub log_path: PathBuf,
    /// `python` for engines that run in an environment created by `uv` (ADR 0018).
    #[serde(default)]
    pub kind: crate::EngineKind,
    /// Python engines while installing: `uv`, `python`, `packages` or `verify`.
    #[serde(default)]
    pub stage: Option<String>,
    /// Python engines: size of the environment on disk.
    #[serde(default)]
    pub disk_size: Option<u64>,
}

/// A loaded `llama-server` reserved for one proxied request (ADR 0025).
pub struct Upstream {
    pub base_url: String,
    pub token: String,
    /// Display name of the loaded model.
    pub model_name: String,
    _turn: tokio::sync::OwnedMutexGuard<()>,
}

/// What to load for a chat: resolved by the caller from the model library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadRequest {
    pub model_id: String,
    pub variant_id: String,
    pub name: String,
    pub path: PathBuf,
    pub memory_estimate_mb: u64,
    /// The model's chat template supports function calling (catalog feature `tools`).
    pub supports_tools: bool,
    /// Context window chosen by the user; `None` = automatic.
    pub ctx_size: Option<u32>,
    /// Largest automatic context window that fits free GPU memory ([`ctx_plan`]).
    pub ctx_limit: u32,
    /// Compact (q8_0) KV cache, see [`CtxPlan::kv_compact`].
    pub kv_compact: bool,
    /// Vision projector (`--mmproj`) of a model that can see (ADR 0054).
    pub projector: Option<PathBuf>,
    /// The model's own drafter, when there is room for it ([`plan_drafter`], ADR 0074).
    pub drafter: Option<PathBuf>,
    /// The model is a split GGUF with an n-gram embedding table (ADR 0058):
    /// it loads into RAM or stays on the disk, by free RAM.
    pub ngram_table: bool,
    /// Oldest engine version that runs the model (catalog `min_engine_version`,
    /// ADR 0059): an older installed engine is updated before the load.
    pub min_engine_version: Option<String>,
    /// A mixture-of-experts model (catalog tag `moe`, ADR 0067).
    pub moe: bool,
    /// Its weights and the smallest window fit the GPU budget ([`weights_fit`]).
    pub weights_fit_gpu: bool,
}

/// One `llama-server` slot as the Serwer view lists it (ADR 0058).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SlotView {
    /// [`EngineService::slot`].
    pub slot: String,
    /// Starting with [`Self::model`] being loaded.
    pub loading: bool,
    /// The model loaded, or being loaded.
    pub model: Option<LoadedModel>,
    /// Where the n-gram table of the model is kept, for a model with one.
    pub ngram: Option<llama::NgramPlacement>,
}

impl LoadRequest {
    /// Context window for this load when `tools` are offered: the user's
    /// choice, otherwise what the tools need or what the model's memory
    /// estimate already pays for ([`reserved_ctx`]), capped by free memory.
    pub fn context(&self, tools: &[serde_json::Value]) -> u32 {
        self.ctx_size
            .unwrap_or_else(|| {
                let kv = measured_kv_per_1k_mb(&self.path);
                context_for(tools)
                    .max(reserved_ctx(self.memory_estimate_mb, kv))
                    .min(self.ctx_limit)
            })
            .max(MIN_CTX)
    }
}

pub trait EngineEvents: Send + Sync + 'static {
    fn engine_changed(&self, _status: &EngineStatus) {}
    fn chat_delta(&self, _message_id: i64, _content: &str, _reasoning: &str) {}
    fn chat_updated(&self, _message: &Message) {}
}

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error(transparent)]
    Db(#[from] DbError),
    #[error(transparent)]
    Install(#[from] InstallError),
    #[error("no build of {0} for this computer")]
    NoBuild(String),
    /// The model needs a newer engine than the catalogue offers (ADR 0059).
    #[error("this model needs {name} {needs} or newer")]
    TooOld { name: String, needs: String },
    #[error("the engine is not installed")]
    NotInstalled,
    #[error("an installation is already running")]
    Busy,
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// Setting up a Python environment failed (ADR 0018).
    #[error("{0}")]
    Setup(String),
}

impl From<rusqlite::Error> for EngineError {
    fn from(e: rusqlite::Error) -> Self {
        EngineError::Db(DbError::Sql(e))
    }
}

struct Inner {
    state: EngineState,
    install_progress: Option<(u64, u64)>,
    install_cancel: Option<CancellationToken>,
    server: Option<RunningServer>,
    loaded: Option<LoadedModel>,
    /// The model `llama-server` is starting with (Serwer view, ADR 0058).
    loading: Option<LoadedModel>,
    /// `-ngl` the loaded model was started with (not on `LoadedModel`, which
    /// other crates build; ADR 0036).
    /// Inspector arguments the running server was started with.
    loaded_extras: LaunchExtras,
    error: Option<String>,
}

pub struct EngineService {
    manifest: EngineManifest,
    db: Arc<Db>,
    /// Downloads of engine builds.
    http: reqwest::Client,
    /// Requests to the running server, see [`llama::local_client`].
    local: reqwest::Client,
    platform: String,
    engines_dir: Mutex<PathBuf>,
    log_path: PathBuf,
    events: Arc<dyn EngineEvents>,
    inner: Mutex<Inner>,
    /// Serialises model loads and generations (`llama-server` runs with one slot).
    /// In an `Arc` so a proxied request can own its turn (ADR 0025).
    generation: Arc<tokio::sync::Mutex<()>>,
    jobs: Mutex<HashMap<i64, CancellationToken>>,
    /// One installation at a time; automatic installs wait for a running one.
    install_lock: tokio::sync::Mutex<()>,
    /// Latest hardware profile, used to pick the build for automatic installs.
    profile: Mutex<Option<lokalsi_hwprobe::HardwareProfile>>,
    /// MCP tools for the chat (set by the app).
    tool_host: Mutex<Option<Arc<dyn ToolHost>>>,
    /// The image mode, for the `image_create` tool (ADR 0071).
    image_maker: Mutex<Option<Arc<dyn ImageMaker>>>,
    /// Tool calls waiting for the user's consent.
    consents: Mutex<HashMap<String, tokio::sync::oneshot::Sender<Decision>>>,
    /// VRAM scheduler (ADR 0015); the loaded model is a resident there.
    scheduler: Mutex<Option<Arc<Scheduler>>>,
    /// Name of this server slot: the engine id, or e.g. `llama-cpp-decision`
    /// for the decision models' own `llama-server` (ADR 0024). It keys the
    /// scheduler resident and the log file.
    slot: String,
    /// Set for a second slot: installs and the engine status belong to it.
    primary: Option<Arc<EngineService>>,
    /// Second slots of this engine; stopped before installing or removing it.
    slots: Mutex<Vec<std::sync::Weak<EngineService>>>,
    /// Requests in flight, for the Serwer view (ADR 0072). Second slots share it.
    activity: Arc<Activity>,
}

impl EngineService {
    pub fn new(
        manifest: EngineManifest,
        db: Arc<Db>,
        http: reqwest::Client,
        platform: String,
        engines_dir: PathBuf,
        logs_dir: &Path,
        events: Arc<dyn EngineEvents>,
    ) -> Arc<Self> {
        let log_path = logs_dir.join(format!("engine-{}.log", manifest.id));
        let slot = manifest.id.clone();
        let service = Arc::new(EngineService {
            manifest,
            db,
            http,
            local: llama::local_client(),
            platform,
            engines_dir: Mutex::new(engines_dir),
            log_path,
            events,
            inner: Mutex::new(Inner {
                state: EngineState::NotInstalled,
                install_progress: None,
                install_cancel: None,
                server: None,
                loaded: None,
                loading: None,
                loaded_extras: LaunchExtras::default(),
                error: None,
            }),
            generation: Arc::new(tokio::sync::Mutex::new(())),
            jobs: Mutex::new(HashMap::new()),
            install_lock: tokio::sync::Mutex::new(()),
            profile: Mutex::new(None),
            tool_host: Mutex::new(None),
            image_maker: Mutex::new(None),
            consents: Mutex::new(HashMap::new()),
            scheduler: Mutex::new(None),
            slot,
            primary: None,
            slots: Mutex::new(Vec::new()),
            activity: Arc::default(),
        });
        let installed = service.installed().ok().flatten();
        service.lock().state = if installed.is_some() {
            EngineState::Stopped
        } else {
            EngineState::NotInstalled
        };
        if service
            .manifest
            .capabilities
            .contains(&crate::Capability::Chat)
        {
            match Chats::new(&service.db).fail_unfinished(error_codes::INTERRUPTED) {
                Ok(n) if n > 0 => tracing::info!(
                    count = n,
                    "chat jobs interrupted by the previous run marked as failed"
                ),
                Ok(_) => {}
                Err(e) => tracing::warn!(error = %e, "cannot clean up unfinished chat jobs"),
            }
        }
        service
    }

    /// A second `llama-server` of the same engine (ADR 0024: decision models
    /// next to the chat model). It shares the installed build, installs
    /// through `primary` and runs its own process, log and scheduler resident
    /// named `slot`; it does not publish engine status (the primary does).
    pub fn second_slot(primary: &Arc<EngineService>, slot: &str) -> Arc<Self> {
        let log_dir = primary
            .log_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        let service = Arc::new(EngineService {
            manifest: primary.manifest.clone(),
            db: Arc::clone(&primary.db),
            http: primary.http.clone(),
            local: primary.local.clone(),
            platform: primary.platform.clone(),
            engines_dir: Mutex::new(primary.engines_dir()),
            log_path: log_dir.join(format!("engine-{slot}.log")),
            events: Arc::clone(&primary.events),
            inner: Mutex::new(Inner {
                state: EngineState::Stopped,
                install_progress: None,
                install_cancel: None,
                server: None,
                loaded: None,
                loading: None,
                loaded_extras: LaunchExtras::default(),
                error: None,
            }),
            generation: Arc::new(tokio::sync::Mutex::new(())),
            jobs: Mutex::new(HashMap::new()),
            install_lock: tokio::sync::Mutex::new(()),
            profile: Mutex::new(None),
            tool_host: Mutex::new(None),
            image_maker: Mutex::new(None),
            consents: Mutex::new(HashMap::new()),
            scheduler: Mutex::new(None),
            slot: slot.to_owned(),
            primary: Some(Arc::clone(primary)),
            slots: Mutex::new(Vec::new()),
            activity: Arc::clone(&primary.activity),
        });
        primary
            .slots
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(Arc::downgrade(&service));
        if let Some(scheduler) = primary.scheduler() {
            service.set_scheduler(scheduler);
        }
        service
    }

    /// What programs, phones and the chat are asking the models now (ADR 0072).
    pub fn activity(&self) -> &Arc<Activity> {
        &self.activity
    }

    /// One question of the chat on this computer to `model` (ADR 0072).
    fn track_chat(&self, model: &LoadRequest) -> Tracked {
        let id = format!("{}:{}", model.model_id, model.variant_id);
        self.activity.track(Slot::Chat, Source::Desktop, Some(id))
    }

    /// Scheduler resident key and log name of this slot.
    pub fn slot(&self) -> &str {
        &self.slot
    }

    /// The model loaded in this slot, if any.
    pub fn loaded(&self) -> Option<LoadedModel> {
        self.lock().loaded.clone()
    }

    /// What this slot holds now, for the Serwer view (ADR 0058).
    pub fn slot_view(&self) -> SlotView {
        let inner = self.lock();
        let loading = inner.loading.is_some();
        SlotView {
            slot: self.slot.clone(),
            loading,
            model: inner.loading.clone().or_else(|| inner.loaded.clone()),
            ngram: if loading {
                None
            } else {
                inner.loaded.as_ref().and(inner.loaded_extras.ngram)
            },
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn manifest(&self) -> &EngineManifest {
        &self.manifest
    }

    /// Connects the VRAM scheduler: the loaded model becomes a resident that
    /// the scheduler may unload (least recently used first) for other jobs.
    pub fn set_scheduler(self: &Arc<Self>, scheduler: Arc<Scheduler>) {
        let weak = Arc::downgrade(self);
        scheduler.register_evictor(
            &self.slot,
            Arc::new(move || {
                let weak = weak.clone();
                Box::pin(async move {
                    match weak.upgrade() {
                        Some(s) => s.evict().await,
                        None => false,
                    }
                })
            }),
        );
        *self.scheduler.lock().unwrap_or_else(|p| p.into_inner()) = Some(scheduler);
    }

    fn scheduler(&self) -> Option<Arc<Scheduler>> {
        self.scheduler
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// Unloads the model unless it is answering right now.
    async fn evict(&self) -> bool {
        let Ok(_guard) = self.generation.try_lock() else {
            tracing::debug!(engine = %self.slot, "model is busy, not unloading");
            return false;
        };
        tracing::info!(engine = %self.slot, "unloading model to free memory");
        self.stop_server().await;
        true
    }

    pub fn set_profile(&self, profile: Option<lokalsi_hwprobe::HardwareProfile>) {
        *self.profile.lock().unwrap_or_else(|p| p.into_inner()) = profile;
    }

    fn profile(&self) -> Option<lokalsi_hwprobe::HardwareProfile> {
        self.profile
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// Plug and play (PRD §15): installs the best build for this computer if
    /// the engine is missing; waits for an installation already in progress.
    pub async fn ensure_installed(self: &Arc<Self>) -> Result<(), EngineError> {
        self.ensure_installed_for(None).await
    }

    /// True when the engine is installed and at least `min` (ADR 0059).
    pub fn engine_ready(&self, min: Option<&str>) -> bool {
        self.installed().ok().flatten().is_some_and(|i| {
            min.is_none_or(|m| lokalsi_core::catalog::engine_version_at_least(&i.version, m))
        })
    }

    /// [`Self::ensure_installed`] for a model that needs engine version `min`
    /// or newer (ADR 0059): an older installed engine is updated to the
    /// catalogue's version, keeping the build the user has (CUDA, Vulkan...).
    pub async fn ensure_installed_for(
        self: &Arc<Self>,
        min: Option<&str>,
    ) -> Result<(), EngineError> {
        if let Some(primary) = &self.primary {
            return Box::pin(primary.ensure_installed_for(min)).await;
        }
        let _lock = self.install_lock.lock().await;
        let Some(installed) = self.installed()? else {
            tracing::info!(engine = %self.manifest.id, "engine missing, installing automatically");
            let profile = self.profile();
            return self.install_locked(None, profile.as_ref()).await;
        };
        let Some(min) =
            min.filter(|m| !lokalsi_core::catalog::engine_version_at_least(&installed.version, m))
        else {
            return Ok(());
        };
        if !lokalsi_core::catalog::engine_version_at_least(&self.manifest.version, min) {
            return Err(EngineError::TooOld {
                name: self.manifest.name.clone(),
                needs: min.to_owned(),
            });
        }
        tracing::info!(
            engine = %self.manifest.id,
            installed = %installed.version,
            needed = %min,
            to = %self.manifest.version,
            "engine too old for the model, updating automatically"
        );
        let profile = self.profile();
        let build = self
            .manifest
            .build(&installed.build_id)
            .is_some()
            .then_some(installed.build_id.as_str());
        self.install_locked(build, profile.as_ref()).await
    }

    pub fn set_engines_dir(&self, dir: PathBuf) {
        *self.engines_dir.lock().unwrap_or_else(|p| p.into_inner()) = dir;
    }

    fn engines_dir(&self) -> PathBuf {
        if let Some(primary) = &self.primary {
            return primary.engines_dir();
        }
        self.engines_dir
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub fn installed(&self) -> Result<Option<InstalledBuild>, EngineError> {
        Ok(self
            .db
            .conn()
            .query_row(
                "SELECT build_id, version, backend, dir, installed_at FROM installed_engines WHERE engine_id = ?1",
                params![self.manifest.id],
                |r| {
                    Ok(InstalledBuild {
                        build_id: r.get(0)?,
                        version: r.get(1)?,
                        backend: r.get(2)?,
                        dir: PathBuf::from(r.get::<_, String>(3)?),
                        installed_at: r.get(4)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn status(&self, profile: Option<&lokalsi_hwprobe::HardwareProfile>) -> EngineStatus {
        let installed = self.installed().ok().flatten();
        let builds = self.manifest.builds_for(&self.platform, profile);
        let inner = self.lock();
        EngineStatus {
            id: self.manifest.id.clone(),
            name: self.manifest.name.clone(),
            version: self.manifest.version.clone(),
            capabilities: self.manifest.capabilities.clone(),
            license: self.manifest.license.name.clone(),
            state: inner.state,
            update_available: installed
                .as_ref()
                .is_some_and(|i| i.version != self.manifest.version),
            installed,
            builds: builds
                .iter()
                .enumerate()
                .map(|(i, b)| BuildOption {
                    id: b.id.clone(),
                    backend: format!("{:?}", b.backend).to_lowercase(),
                    size: b.total_size(),
                    recommended: i == 0,
                })
                .collect(),
            install_progress: inner.install_progress,
            loaded: inner.loaded.clone(),
            error: inner.error.clone(),
            log_path: self.log_path.clone(),
            kind: self.manifest.kind,
            stage: None,
            disk_size: None,
        }
    }

    fn notify(&self, profile: Option<&lokalsi_hwprobe::HardwareProfile>) {
        if self.primary.is_some() {
            // The engine's status is the primary's; a second slot would
            // overwrite it in the UI.
            return;
        }
        self.events.engine_changed(&self.status(profile));
    }

    fn set_state(&self, state: EngineState, error: Option<String>) {
        {
            let mut inner = self.lock();
            inner.state = state;
            inner.error = error;
        }
        self.notify(None);
    }

    // --- install ------------------------------------------------------------------

    /// Installs `build_id` (or the best build for this hardware).
    pub async fn install(
        self: &Arc<Self>,
        build_id: Option<&str>,
        profile: Option<&lokalsi_hwprobe::HardwareProfile>,
    ) -> Result<(), EngineError> {
        let _lock = self.install_lock.lock().await;
        self.install_locked(build_id, profile).await
    }

    async fn install_locked(
        self: &Arc<Self>,
        build_id: Option<&str>,
        profile: Option<&lokalsi_hwprobe::HardwareProfile>,
    ) -> Result<(), EngineError> {
        let build: Build = match build_id {
            Some(id) => self.manifest.build(id).cloned(),
            None => self
                .manifest
                .builds_for(&self.platform, profile)
                .first()
                .map(|b| (*b).clone()),
        }
        .ok_or_else(|| EngineError::NoBuild(self.manifest.name.clone()))?;

        let cancel = CancellationToken::new();
        {
            let mut inner = self.lock();
            if inner.state == EngineState::Installing {
                return Err(EngineError::Busy);
            }
            inner.state = EngineState::Installing;
            inner.install_progress = Some((0, build.total_size()));
            inner.install_cancel = Some(cancel.clone());
            inner.error = None;
        }
        self.notify(profile);
        self.stop_all_slots().await;

        let this = Arc::clone(self);
        let last = Mutex::new(Instant::now() - Duration::from_secs(1));
        let progress = move |done: u64, total: u64| {
            let mut last = last.lock().unwrap_or_else(|p| p.into_inner());
            if last.elapsed() >= Duration::from_millis(250) || done >= total {
                *last = Instant::now();
                this.lock().install_progress = Some((done, total));
                this.notify(None);
            }
        };
        let dir = self.engines_dir();
        let result =
            install::install(&self.http, &self.manifest, &build, &dir, &cancel, &progress).await;

        let previous = self.installed().ok().flatten();
        match result {
            Ok(binary) => {
                let target = install::build_dir(&dir, &self.manifest, &build);
                self.db.conn().execute(
                    "INSERT INTO installed_engines (engine_id, build_id, version, backend, dir, installed_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT(engine_id) DO UPDATE SET build_id = excluded.build_id, version = excluded.version,
                        backend = excluded.backend, dir = excluded.dir, installed_at = excluded.installed_at",
                    params![
                        self.manifest.id,
                        build.id,
                        self.manifest.version,
                        format!("{:?}", build.backend).to_lowercase(),
                        target.to_string_lossy(),
                        now_secs()
                    ],
                )?;
                if let Some(old) = previous.filter(|p| p.dir != target) {
                    let _ = std::fs::remove_dir_all(&old.dir);
                }
                {
                    let mut inner = self.lock();
                    inner.install_progress = None;
                    inner.install_cancel = None;
                }
                // Linux: tell about a missing system library right away (ADR 0017).
                let missing = crate::syslibs::probe(&binary).await;
                self.set_state(EngineState::Stopped, missing.map(|m| m.to_string()));
                Ok(())
            }
            Err(e) => {
                tracing::error!(engine = %self.manifest.id, build = %build.id, error = %e, "engine installation failed");
                {
                    let mut inner = self.lock();
                    inner.install_progress = None;
                    inner.install_cancel = None;
                }
                let state = if previous.is_some() {
                    EngineState::Stopped
                } else {
                    EngineState::NotInstalled
                };
                let msg = (!matches!(e, InstallError::Cancelled)).then(|| e.to_string());
                self.set_state(state, msg);
                Err(e.into())
            }
        }
    }

    pub fn cancel_install(&self) {
        if let Some(c) = self.lock().install_cancel.as_ref() {
            c.cancel();
        }
    }

    pub async fn uninstall(&self) -> Result<(), EngineError> {
        self.stop_all_slots().await;
        if let Some(installed) = self.installed()? {
            match std::fs::remove_dir_all(&installed.dir) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
            self.db.conn().execute(
                "DELETE FROM installed_engines WHERE engine_id = ?1",
                params![self.manifest.id],
            )?;
            tracing::info!(engine = %self.manifest.id, "engine uninstalled");
        }
        self.set_state(EngineState::NotInstalled, None);
        Ok(())
    }

    // --- server lifecycle ---------------------------------------------------------------

    /// Stops this server and every second slot of the engine (they run from
    /// the same files, which an install or uninstall replaces).
    async fn stop_all_slots(&self) {
        let slots: Vec<Arc<EngineService>> = self
            .slots
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .filter_map(std::sync::Weak::upgrade)
            .collect();
        for slot in slots {
            slot.stop_server().await;
        }
        self.stop_server().await;
    }

    /// Unloads the model and stops the process ("Zwolnij" in the memory meter).
    pub async fn stop_server(&self) {
        let (server, was_loaded) = {
            let mut inner = self.lock();
            let was_loaded = inner.loaded.take().is_some();
            (inner.server.take(), was_loaded)
        };
        if was_loaded && let Some(s) = self.scheduler() {
            s.resident_unloaded(&self.slot);
        }
        if let Some(server) = server {
            server.stop().await;
        }
        let installed = self.installed().ok().flatten().is_some();
        let state = self.lock().state;
        if matches!(
            state,
            EngineState::Running | EngineState::Starting | EngineState::Crashed
        ) {
            self.set_state(
                if installed {
                    EngineState::Stopped
                } else {
                    EngineState::NotInstalled
                },
                None,
            );
        }
    }

    /// Restarts with the model that was loaded (or just clears a crash).
    /// Errors are `(code, detail)` like chat jobs (`error_codes`).
    pub async fn restart(self: &Arc<Self>) -> Result<(), (&'static str, String)> {
        let loaded = self.lock().loaded.clone();
        let path = self.lock().server.as_ref().map(|s| s.model_path.clone());
        let projector = self.lock().loaded_extras.projector.clone();
        let drafter = self.lock().loaded_extras.draft.clone();
        let drafter = drafter.filter(|d| d.own_type).map(|d| d.path);
        let ngram_table = self.lock().loaded_extras.ngram.is_some();
        let loaded_extras_moe = self.lock().loaded_extras.moe;
        self.stop_server().await;
        if let (Some(loaded), Some(path)) = (loaded, path) {
            let req = LoadRequest {
                model_id: loaded.model_id,
                variant_id: loaded.variant_id,
                name: loaded.name,
                path,
                memory_estimate_mb: loaded.memory_estimate_mb,
                supports_tools: false,
                ctx_size: Some(loaded.ctx.max(MIN_CTX)),
                ctx_limit: loaded.ctx,
                kv_compact: loaded.kv_compact,
                projector,
                drafter,
                ngram_table,
                min_engine_version: None,
                moe: loaded_extras_moe.is_some(),
                weights_fit_gpu: loaded_extras_moe != Some(llama::MoePlacement::ExpertsInRam),
            };
            let ctx = req.context(&[]);
            let _guard = self.generation.lock().await;
            self.ensure_loaded(&req, ctx, &CancellationToken::new(), &mut |_| {})
                .await?;
        }
        Ok(())
    }

    /// Makes sure `llama-server` runs with `req` loaded; restarts it for a
    /// different model, a too small context window (`ctx`) or after a crash.
    /// Caller holds `generation`.
    ///
    /// `on_status`: `Preparing` while the engine starts, `LoadingModel` once it answers
    /// and reads the model (ADR 0071); nothing when the model is already loaded.
    async fn ensure_loaded(
        self: &Arc<Self>,
        req: &LoadRequest,
        ctx: u32,
        cancel: &CancellationToken,
        on_status: &mut (dyn FnMut(MessageStatus) + Send),
    ) -> Result<(), (&'static str, String)> {
        if !self.needs_load(req, ctx) {
            return Ok(());
        }
        on_status(MessageStatus::Preparing);
        self.stop_server().await;
        // Paths that did not prepare the engine (preload, decisions) update it here (ADR 0059).
        let min_engine = req.min_engine_version.as_deref();
        if self.installed().ok().flatten().is_some() && !self.engine_ready(min_engine) {
            self.ensure_installed_for(min_engine)
                .await
                .map_err(|e| (error_codes::ENGINE_INSTALL, e.to_string()))?;
        }
        let installed = self.installed().ok().flatten().ok_or((
            error_codes::ENGINE_MISSING,
            "engine not installed".to_owned(),
        ))?;
        let binary = install::find_binary(&installed.dir, &self.manifest.launch.cmd).ok_or((
            error_codes::ENGINE_MISSING,
            "engine files missing".to_owned(),
        ))?;
        if !req.path.is_file() {
            return Err((error_codes::MODEL_FILES, req.path.display().to_string()));
        }
        self.set_state(EngineState::Starting, None);
        let mut extras = self.launch_extras(req);
        if !self.drafter_has_free_memory(req, ctx, &extras).await {
            extras.draft = None;
        }
        if let Some(n) = extras.ngram {
            tracing::info!(model = %req.model_id, placement = ?n, "n-gram table placement chosen by free RAM");
        }
        if let Some(m) = extras.moe {
            tracing::info!(model = %req.model_id, placement = ?m, "MoE experts: llama.cpp sizes the GPU cache (--moe-cache-fit)");
        }
        let loading = LoadedModel {
            model_id: req.model_id.clone(),
            variant_id: req.variant_id.clone(),
            name: req.name.clone(),
            memory_estimate_mb: req.memory_estimate_mb,
            since: now_secs(),
            ctx,
            kv_compact: req.kv_compact,
        };
        self.lock().loading = Some(loading.clone());
        // Cleared however the start ends (success, error or cancel).
        struct ClearLoading<'a>(&'a EngineService);
        impl Drop for ClearLoading<'_> {
            fn drop(&mut self) {
                self.0.lock().loading = None;
            }
        }
        let _clear = ClearLoading(self);
        let mut config = ServerConfig {
            binary,
            model_path: req.path.clone(),
            ctx,
            kv_compact: req.kv_compact,
            extras: extras.clone(),
            log_file: self.log_path.clone(),
            launch: self.manifest.launch.clone(),
        };
        let mut on_answer = || on_status(MessageStatus::LoadingModel);
        let mut started = llama::start(&config, &self.local, cancel, &mut on_answer).await;
        // The drafter is an extra: when the engine stops with it (too little
        // memory, damaged file), the model loads without it (ADR 0074).
        let own_drafter = extras.draft.as_ref().is_some_and(|d| d.own_type);
        if own_drafter
            && let Err(e @ (StartError::Exited(_) | StartError::Unsupported(_))) = &started
        {
            tracing::warn!(error = %e, model = %req.model_id, "engine did not start with the drafter, trying without it");
            extras.draft = None;
            config.extras.draft = None;
            started = llama::start(&config, &self.local, cancel, &mut on_answer).await;
        }
        match started {
            Ok(server) => {
                let exited = server.exited();
                {
                    let mut inner = self.lock();
                    inner.server = Some(server);
                    inner.loading = None;
                    inner.loaded = Some(LoadedModel {
                        since: now_secs(),
                        ..loading
                    });
                    inner.loaded_extras = extras.clone();
                }
                self.set_state(EngineState::Running, None);
                if let Some(s) = self.scheduler() {
                    s.resident_loaded(&self.slot, &req.name, self.gpu_memory_mb(req, &extras));
                }
                self.watch_crash(exited);
                Ok(())
            }
            Err(StartError::Cancelled) => {
                self.set_state(EngineState::Stopped, None);
                Err((error_codes::ENGINE_START, "cancelled".into()))
            }
            Err(StartError::MissingLibrary(m)) => {
                tracing::error!(lib = %m.lib, package = %m.package, "llama-server cannot start: missing system library");
                self.set_state(EngineState::Crashed, Some(m.to_string()));
                Err((error_codes::MISSING_LIBRARY, m.package))
            }
            Err(e @ StartError::Unsupported(_)) => {
                self.set_state(EngineState::Crashed, Some(e.to_string()));
                Err((error_codes::MODEL_UNSUPPORTED, e.to_string()))
            }
            Err(e) => {
                self.set_state(EngineState::Crashed, Some(e.to_string()));
                Err((error_codes::ENGINE_START, e.to_string()))
            }
        }
    }

    /// True when `req` with context `ctx` needs a (re)start of the server.
    fn needs_load(&self, req: &LoadRequest, ctx: u32) -> bool {
        let extras = self.launch_extras(req);
        let own_drafter = |e: &LaunchExtras| e.draft.as_ref().is_some_and(|d| d.own_type);
        let inner = self.lock();
        !matches!(
            (&inner.server, &inner.loaded),
            (Some(server), Some(loaded))
                if server.exit_info().is_none()
                    && loaded.model_id == req.model_id
                    && loaded.variant_id == req.variant_id
                    // Ollama can put a new file under the same name (ADR 0069).
                    && server.model_path == req.path
                    && loaded.ctx >= ctx
                    // The drafter's memory can also change the cache format.
                    && (loaded.kv_compact == req.kv_compact || own_drafter(&extras) || own_drafter(&inner.loaded_extras))
                    && launch_still_good(&inner.loaded_extras, &extras, loaded.since)
        )
    }

    /// False when the model's own drafter would not fit in the memory that is
    /// free on the card now: other programs use it too, and llama.cpp does not
    /// count the drafter when it fits the model. True when there is no such
    /// drafter or the free memory is unknown.
    async fn drafter_has_free_memory(
        &self,
        req: &LoadRequest,
        ctx: u32,
        extras: &LaunchExtras,
    ) -> bool {
        let Some(draft) = extras.draft.as_ref().filter(|d| d.own_type) else {
            return true;
        };
        let kv = measured_kv_per_1k_mb(&req.path);
        let need = model_need_mb(req.memory_estimate_mb, kv, ctx, req.kv_compact)
            + drafter_mb(&draft.path).unwrap_or(0);
        // The driver may need a moment to free the memory of the last model.
        for wait_ms in [0, 500, 1000] {
            tokio::time::sleep(std::time::Duration::from_millis(wait_ms)).await;
            match lokalsi_hwprobe::free_nvidia_vram_mb() {
                Some(free) if free < need => {
                    tracing::debug!(free, need, "not enough free GPU memory for the drafter");
                }
                _ => return true,
            }
        }
        tracing::info!(model = %req.model_id, need_mb = need, "drafter left out, other programs use the GPU memory");
        false
    }

    /// A model's own drafter may run here: it was checked with a graphics card
    /// only (ADR 0074). An engine that is not installed yet does not decide.
    pub fn allows_drafter(&self) -> bool {
        let cpu_build = self
            .installed()
            .ok()
            .flatten()
            .is_some_and(|i| i.backend == "cpu");
        !cpu_build && self.profile().is_none_or(|p| p.primary_gpu().is_some())
    }

    /// Marks the engine crashed when the process dies on its own.
    fn watch_crash(
        self: &Arc<Self>,
        mut exited: tokio::sync::watch::Receiver<Option<llama::ExitInfo>>,
    ) {
        let this = Arc::clone(self);
        tokio::spawn(async move {
            if exited.wait_for(|e| e.is_some()).await.is_err() {
                return;
            }
            let info = exited.borrow().clone();
            if let Some(info) = info.filter(|i| !i.requested) {
                let tail = llama::log_tail(&this.log_path, 6);
                tracing::error!(code = ?info.code, log = %tail, "engine crashed");
                {
                    let mut inner = this.lock();
                    inner.server = None;
                    inner.loaded = None;
                }
                if let Some(s) = this.scheduler() {
                    s.resident_unloaded(&this.slot);
                }
                this.set_state(
                    EngineState::Crashed,
                    Some(format!("exit code {:?}", info.code)),
                );
            }
        });
    }

    // --- chat jobs ---------------------------------------------------------------------------

    pub fn cancel_job(&self, message_id: i64) -> bool {
        match self
            .jobs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&message_id)
        {
            Some(token) => {
                tracing::info!(message_id, "chat job cancelled by the user");
                token.cancel();
                true
            }
            None => false,
        }
    }

    fn update_message(&self, id: i64, status: MessageStatus, error: Option<&str>) {
        let chats = Chats::new(&self.db);
        if let Err(e) = chats.set_status(id, status, error) {
            tracing::warn!(message_id = id, error = %e, "cannot save chat job status");
        }
        if let Ok(Some(m)) = chats.message(id) {
            self.events.chat_updated(&m);
        }
    }

    /// Runs one chat job for the assistant message `message_id`, using the
    /// session history up to (and excluding) that message.
    pub async fn run_chat(
        self: Arc<Self>,
        message_id: i64,
        model: LoadRequest,
        params: ChatParams,
    ) {
        let cancel = CancellationToken::new();
        self.jobs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(message_id, cancel.clone());
        let started = Instant::now();
        let defaults = self.model_params(&model);
        let params = self
            .with_model_defaults(&model, params)
            .with_chat_defaults(&defaults);
        self.run_chat_inner(message_id, &model, &params, &defaults, &cancel)
            .await;
        self.jobs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&message_id);
        tracing::debug!(
            message_id,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "chat job finished"
        );
    }

    /// `llama-server` arguments set in the Inspector for `req` (ADR 0036,
    /// 0044); Auto when they cannot be read. A draft model that is no longer
    /// installed is left out.
    fn launch_extras(&self, req: &LoadRequest) -> LaunchExtras {
        let params = match ModelSettings::new(&self.db).get(&req.model_id, &req.variant_id) {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!(error = %e, model = %req.model_id, "cannot read model parameters, load values on Auto");
                return LaunchExtras::default();
            }
        };
        let draft = params.draft.as_ref().and_then(|d| {
            let path = self.model_file(&d.model_id, &d.variant_id);
            if path.is_none() {
                tracing::warn!(model = %req.model_id, draft = %d.model_id, "draft model is not installed, speculative decoding off");
            }
            path.map(|path| DraftLaunch {
                path,
                own_type: false,
                p_min: params.draft_p_min,
                n_min: params.draft_min,
                n_max: params.draft_max,
            })
        });
        // The model's own drafter, unless the Inspector names another (ADR 0074).
        let draft = draft.or_else(|| {
            let own = req.drafter.clone().filter(|p| p.is_file())?;
            let ready = self.engine_ready(Some(llama::DRAFTER_MIN_ENGINE));
            (ready && self.allows_drafter()).then(|| DraftLaunch::own(own))
        });
        LaunchExtras {
            gpu_layers: params.gpu_layers,
            cpu_threads: params.cpu_threads,
            draft,
            projector: req.projector.clone(),
            ngram: self.ngram_placement(req),
            moe: moe_placement(req, params.gpu_layers, self.moe_cache_fit_ready()),
        }
    }

    /// The installed engine has `--moe-cache-fit` (ADR 0067).
    fn moe_cache_fit_ready(&self) -> bool {
        self.engine_ready(Some(llama::MOE_CACHE_FIT_MIN_ENGINE))
    }

    /// Where the n-gram table of `req` goes (ADR 0058). While the same model
    /// stays loaded its placement stays too: a table read into RAM lowers the
    /// free RAM, and measuring again would reload it onto the disk.
    fn ngram_placement(&self, req: &LoadRequest) -> Option<llama::NgramPlacement> {
        if !req.ngram_table {
            return None;
        }
        {
            let inner = self.lock();
            if let Some(loaded) = &inner.loaded
                && loaded.model_id == req.model_id
                && loaded.variant_id == req.variant_id
                && inner.loaded_extras.ngram.is_some()
            {
                return inner.loaded_extras.ngram;
            }
        }
        Some(llama::NgramPlacement::for_free_ram(
            lokalsi_hwprobe::available_ram_mb(),
        ))
    }

    /// The installed GGUF model file of a variant (not a vision projector
    /// or a drafter).
    fn model_file(&self, model_id: &str, variant_id: &str) -> Option<PathBuf> {
        let files = self
            .db
            .installed_files()
            .inspect_err(|e| tracing::warn!(error = %e, "cannot read installed files"))
            .ok()?;
        files
            .into_iter()
            .filter(|f| f.model_id == model_id && f.variant_id == variant_id)
            // The library's name of the file: Ollama's files have none (ADR 0069).
            .filter(|f| {
                let name = f.file_path.to_lowercase();
                let extra = name.contains("mmproj") || name.starts_with("dflash");
                name.ends_with(".gguf") && !extra
            })
            .map(|f| PathBuf::from(f.local_path))
            .find(|p| p.is_file())
    }

    /// GPU memory `req` needs with the Inspector's arguments: the estimate
    /// scaled by the share of layers on the card (the rest stays in RAM),
    /// plus the draft model's file (the model's own drafter also with its buffers).
    fn gpu_memory_mb(&self, req: &LoadRequest, extras: &LaunchExtras) -> u64 {
        let main = match extras.gpu_layers {
            None => req.memory_estimate_mb,
            Some(n) => {
                let total = lokalsi_core::gguf::block_count(&req.path)
                    .inspect_err(|e| tracing::debug!(error = %e, path = %req.path.display(), "cannot read layer count"))
                    .ok()
                    .flatten();
                gpu_share_mb(req.memory_estimate_mb, n, total)
            }
        };
        let draft = extras
            .draft
            .as_ref()
            .map_or(0, |d| match drafter_mb(&d.path) {
                Some(mb) if d.own_type => mb,
                Some(mb) => mb - DRAFTER_BUFFERS_MB,
                None => 0,
            });
        main + draft
    }

    /// The model's Inspector values (ADR 0036, 0044); Auto when unreadable.
    fn model_params(&self, model: &LoadRequest) -> ModelParams {
        ModelSettings::new(&self.db)
            .get(&model.model_id, &model.variant_id)
            .unwrap_or_else(|e| {
                tracing::warn!(error = %e, model = %model.model_id, "cannot read model parameters, using Auto");
                ModelParams::default()
            })
    }

    /// `params` with the model's Inspector sampling defaults filled in (ADR 0036).
    fn with_model_defaults(&self, model: &LoadRequest, params: ChatParams) -> ChatParams {
        let params = params.with_model_defaults(&self.model_params(model));
        tracing::debug!(
            model = %model.model_id,
            temperature = ?params.temperature,
            top_p = ?params.top_p,
            top_k = ?params.top_k,
            min_p = ?params.min_p,
            repeat_penalty = ?params.repeat_penalty,
            presence_penalty = ?params.presence_penalty,
            max_tokens = ?params.max_tokens,
            "sampling parameters"
        );
        params
    }

    async fn run_chat_inner(
        self: &Arc<Self>,
        message_id: i64,
        model: &LoadRequest,
        params: &ChatParams,
        defaults: &ModelParams,
        cancel: &CancellationToken,
    ) {
        let chats = Chats::new(&self.db);
        let Ok(Some(target)) = chats.message(message_id) else {
            return;
        };
        // Documents of the earlier answers (ADR 0051): the model sees their labels, and
        // `artifact_edit` works on their newest versions.
        let mut earlier_artifacts: Vec<builtin::Artifact> = Vec::new();
        let mut history: Vec<ChatMessage> = match chats.messages(target.session_id) {
            Ok(all) => all
                .into_iter()
                // Earlier turns only; failed/cancelled answers are not fed back to the model.
                .filter(|m| m.id < message_id && (!m.content.is_empty() || !m.images.is_empty()))
                .filter(|m| m.role != Role::Assistant || m.status == MessageStatus::Done)
                .map(|m| {
                    let role = match m.role {
                        Role::System => "system",
                        Role::User => "user",
                        Role::Assistant => "assistant",
                    };
                    let artifacts = builtin::parse_artifacts(&m.artifacts);
                    let mut text = if artifacts.is_empty() {
                        m.content
                    } else {
                        builtin::plain_text(&m.content, &artifacts)
                    };
                    if m.role == Role::Assistant {
                        for label in builtin::image_labels(&m.tool_calls) {
                            if !text.is_empty() {
                                text.push_str("\n\n");
                            }
                            text.push_str(&label);
                        }
                    }
                    earlier_artifacts.extend(artifacts);
                    let mut msg = ChatMessage::text(role, text);
                    // Images go to a model that can see; others get the text alone (ADR 0054).
                    // Only the user's: engines take no images in other turns, and a picture an
                    // answer made is there as its label (ADR 0071).
                    if let Some(dir) = params.images_dir.as_ref().filter(|_| m.role == Role::User)
                    {
                        let store = lokalsi_core::chat_images::ImageStore::at(dir.clone());
                        msg.images = m
                            .images
                            .iter()
                            .filter_map(|i| {
                                store
                                    .data_uri(&i.file)
                                    .inspect_err(|e| tracing::warn!(error = %e, "chat image missing, sent without it"))
                                    .ok()
                            })
                            .collect();
                    }
                    msg
                })
                .collect(),
            Err(e) => {
                self.update_message(
                    message_id,
                    MessageStatus::Failed,
                    Some(&format!("{}: {e}", error_codes::ENGINE_ERROR)),
                );
                return;
            }
        };
        // The Inspector's system prompt leads the conversation (ADR 0044).
        if let Some(prompt) = defaults.system_prompt()
            && history.first().is_none_or(|m| m.role != "system")
        {
            history.insert(0, ChatMessage::text("system", prompt));
        }

        // The Serwer view follows each question to the model on its own, like an
        // agent's requests: while a tool runs the model does nothing (ADR 0072).
        let mut tracked = Some(self.track_chat(model));

        // Wait for any running generation (one slot).
        self.update_message(message_id, MessageStatus::Queued, None);
        let turn = tokio::select! {
            g = self.generation.lock() => g,
            _ = cancel.cancelled() => {
                self.update_message(message_id, MessageStatus::Cancelled, None);
                return;
            }
        };
        // Given back while a picture is made, so the chat model may leave the GPU (ADR 0071).
        let mut turn = Some(turn);

        // Plug and play: install the engine on first use, or update it when the
        // model needs a newer one (ADR 0059); the user just waits.
        let min_engine = model.min_engine_version.as_deref();
        if !self.engine_ready(min_engine) {
            self.update_message(message_id, MessageStatus::Preparing, None);
            let installed = tokio::select! {
                r = self.ensure_installed_for(min_engine) => r,
                _ = cancel.cancelled() => {
                    self.update_message(message_id, MessageStatus::Cancelled, None);
                    return;
                }
            };
            if let Err(e) = installed {
                self.update_message(
                    message_id,
                    MessageStatus::Failed,
                    Some(&format!("{}: {e}", error_codes::ENGINE_INSTALL)),
                );
                return;
            }
        }

        // Built-in tools (ADR 0051) and tools from enabled MCP servers, only for
        // models that can call tools. Known before loading: their descriptions
        // decide the context window.
        let host = self.tool_host();
        // llama-server refuses a JSON schema together with tools, so structured
        // output turns the tools off for this chat (ADR 0044).
        let structured = params.response_format.is_some();
        let can_call = model.supports_tools && !structured;
        // Pictures need an image mode and an installed image model.
        let image_maker = self.image_maker().filter(|m| m.ready());
        let mut tools: Vec<ToolDef> = if can_call {
            builtin::defs(&builtin::BuiltinTools {
                image: params.builtin.image
                    && image_maker.is_some()
                    && params.made_images_dir.is_some(),
                ..params.builtin.clone()
            })
        } else {
            Vec::new()
        };
        if let (Some(h), true) = (&host, can_call) {
            // An MCP tool with a built-in name would be unreachable: leave it out.
            tools.extend(
                h.tools()
                    .await
                    .into_iter()
                    .filter(|t| !builtin::is_builtin(&t.function_name)),
            );
        }
        let mut artifacts = builtin::ArtifactState::new(earlier_artifacts);
        if can_call && params.builtin.artifacts {
            // The text of one document, so the model can change it with artifact_edit.
            let note = artifacts.focus_note(params.builtin.focus);
            if !note.is_empty() {
                match history.first_mut() {
                    Some(first) if first.role == "system" => {
                        let text = first.content.take().unwrap_or_default();
                        first.content = Some(format!("{text}\n\n{note}"));
                    }
                    _ => history.insert(0, ChatMessage::text("system", note)),
                }
            }
        }
        if structured && model.supports_tools {
            tracing::debug!(message_id, "structured output on, tools not offered");
        }
        let openai_tools: Vec<serde_json::Value> = tools.iter().map(ToolDef::to_openai).collect();
        let ctx = model.context(&openai_tools);
        if !tools.is_empty() {
            tracing::debug!(tools = tools.len(), ctx, "tools offered to the model");
        }

        if !self.load_for_chat(message_id, model, ctx, cancel).await {
            return;
        }

        self.update_message(message_id, MessageStatus::Running, None);
        if let Some(s) = self.scheduler() {
            s.touch(&self.slot);
        }
        tracing::info!(message_id, model = %model.model_id, history = history.len(), "chat generation started");
        tracing::debug!(
            prompt = %lokalsi_core::logging::loggable_content(history.last().and_then(|m| m.content.as_deref()).unwrap_or("")),
            "chat prompt"
        );

        let mut convo = history;
        let mut content = String::new();
        let mut reasoning = String::new();
        let mut records: Vec<ToolCallRecord> = Vec::new();
        // Pictures this answer made (ADR 0071).
        let mut made_images: Vec<lokalsi_core::chat_images::ChatImage> = Vec::new();
        let mut last: Option<llama::ChatOutcome> = None;
        // Characters of (system, messages, tools) sent in the latest round.
        let mut shape = (0, 0, 0);

        for round in 0..=MAX_TOOL_ROUNDS {
            let question = tracked.take().unwrap_or_else(|| self.track_chat(model));
            // A picture was made: take the turn again and bring the chat model back
            // when it had to go (ADR 0071).
            if turn.is_none() {
                let _ = chats.save_output(message_id, &content, &reasoning, None, None);
                turn = tokio::select! {
                    g = self.generation.lock() => Some(g),
                    _ = cancel.cancelled() => None,
                };
                if turn.is_none() {
                    self.update_message(message_id, MessageStatus::Cancelled, None);
                    return;
                }
                if !self.load_for_chat(message_id, model, ctx, cancel).await {
                    return;
                }
                self.update_message(message_id, MessageStatus::Running, None);
            }
            let endpoint = self
                .lock()
                .server
                .as_ref()
                .map(|s| (s.base_url(), s.token().to_owned()));
            let Some(endpoint) = endpoint else {
                self.update_message(
                    message_id,
                    MessageStatus::Failed,
                    Some(error_codes::ENGINE_CRASHED),
                );
                return;
            };
            if round > 0 && !content.is_empty() {
                content.push_str("\n\n");
                self.events.chat_delta(message_id, "\n\n", "");
            }
            let events = Arc::clone(&self.events);
            let writing = &question;
            let mut on_delta = move |c: &str, r: &str| {
                writing.tokens(1, None, None);
                if !c.is_empty() || !r.is_empty() {
                    events.chat_delta(message_id, c, r);
                }
            };
            // After the last allowed round the model must answer without tools.
            let offered: &[serde_json::Value] = if round < MAX_TOOL_ROUNDS {
                &openai_tools
            } else {
                &[]
            };
            let overflow = defaults
                .context_overflow
                .unwrap_or(ContextOverflow::StopAtLimit);
            let mut trims = 0;
            let result = loop {
                shape = prompt_shape(&convo, offered);
                question.prompt();
                let result = stream_with(
                    &self.local,
                    &endpoint,
                    &convo,
                    offered,
                    params,
                    cancel,
                    &mut on_delta,
                )
                .await;
                // Too long for the window: drop older messages as the
                // Inspector says and try again (ADR 0044).
                if let Err(failed) = &result
                    && failed.1.is_context_full()
                    && failed.0.content.is_empty()
                    && trims < MAX_OVERFLOW_TRIMS
                    && trim_history(&mut convo, overflow)
                {
                    trims += 1;
                    tracing::info!(
                        message_id,
                        ?overflow,
                        trims,
                        kept = convo.len(),
                        "conversation too long, older messages left out"
                    );
                    continue;
                }
                break result;
            };

            let out = match result {
                Ok(out) => out,
                Err(failed) => {
                    let (partial, err) = *failed;
                    content.push_str(&partial.content);
                    reasoning.push_str(&partial.reasoning);
                    let _ = chats.save_output(message_id, &content, &reasoning, None, None);
                    // Give the crash watcher a moment to notice a dead process.
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    let crashed = self
                        .lock()
                        .server
                        .as_ref()
                        .is_none_or(|s| s.exit_info().is_some());
                    let code = if crashed {
                        error_codes::ENGINE_CRASHED
                    } else if err.is_context_full() {
                        error_codes::CONTEXT_FULL
                    } else {
                        error_codes::ENGINE_ERROR
                    };
                    tracing::error!(message_id, error = %err, crashed, "chat generation failed");
                    self.update_message(
                        message_id,
                        MessageStatus::Failed,
                        Some(&format!("{code}: {err}")),
                    );
                    return;
                }
            };
            let total = out.tokens.and_then(|n| u64::try_from(n).ok());
            question.tokens(0, total, out.tokens_per_second);
            drop(question);
            content.push_str(&out.content);
            reasoning.push_str(&out.reasoning);

            // Tool calls of an answer that ran out of room are incomplete.
            if out.cancelled || out.is_cut() || out.tool_calls.is_empty() || tools.is_empty() {
                last = Some(out);
                break;
            }

            // The model asked for tools: run them (with consent) and continue.
            convo.push(ChatMessage::assistant_tool_calls(
                &out.content,
                &out.tool_calls,
            ));
            for call in &out.tool_calls {
                let call_id = if call.id.is_empty() {
                    format!("call_{message_id}_{}", records.len())
                } else {
                    call.id.clone()
                };
                let def = tools.iter().find(|t| t.function_name == call.name);
                let mut record = ToolCallRecord {
                    id: call_id.clone(),
                    function_name: call.name.clone(),
                    server_name: def.map(|d| d.server_name.clone()).unwrap_or_default(),
                    tool: def
                        .map(|d| d.tool.clone())
                        .unwrap_or_else(|| call.name.clone()),
                    remote: def.is_some_and(|d| d.remote),
                    arguments: call.arguments.clone(),
                    status: ToolCallStatus::Pending,
                    result: None,
                    duration_ms: None,
                    stage: None,
                    progress: None,
                };
                let model_text = match (def, &host) {
                    // Built-in tools run here, without consent (ADR 0051).
                    (Some(def), _) if builtin::is_builtin(&def.function_name) => {
                        record.status = ToolCallStatus::Running;
                        records.push(record.clone());
                        self.publish_tools(message_id, &records);
                        records.pop();
                        let args: serde_json::Value = serde_json::from_str(&call.arguments)
                            .unwrap_or(serde_json::Value::Null);
                        let started = Instant::now();
                        let (text, made) = match def.function_name.as_str() {
                            builtin::WEB_FETCH => {
                                let url = args["url"].as_str().unwrap_or("").to_owned();
                                let limit = lokalsi_web::chars_for_context(Some(ctx));
                                let fetched = tokio::select! {
                                    t = lokalsi_web::fetch_for_model(&url, limit) => Some(t),
                                    _ = cancel.cancelled() => None,
                                };
                                match fetched {
                                    Some(t) => (t, None),
                                    None => {
                                        record.status = ToolCallStatus::Error;
                                        records.push(record);
                                        self.publish_tools(message_id, &records);
                                        let _ = chats.save_output(
                                            message_id, &content, &reasoning, None, None,
                                        );
                                        self.update_message(
                                            message_id,
                                            MessageStatus::Cancelled,
                                            None,
                                        );
                                        return;
                                    }
                                }
                            }
                            builtin::IMAGE_CREATE => {
                                let made = match (&image_maker, &params.made_images_dir) {
                                    _ if made_images.len() >= images::MAX_PER_ANSWER => {
                                        Err(builtin::error("no more pictures in this answer"))
                                    }
                                    (Some(maker), Some(dir)) => {
                                        // The image job may need the chat model's memory: with
                                        // the turn given back the scheduler can unload it.
                                        turn = None;
                                        let mut shown = record.clone();
                                        images::run(
                                            maker.as_ref(),
                                            &self.db,
                                            dir,
                                            &args,
                                            cancel,
                                            &mut |stage, progress| {
                                                shown.stage = Some(stage);
                                                shown.progress = progress;
                                                records.push(shown.clone());
                                                self.publish_tools(message_id, &records);
                                                records.pop();
                                            },
                                        )
                                        .await
                                    }
                                    _ => Err(builtin::error("there is no image model")),
                                };
                                if cancel.is_cancelled() {
                                    record.status = ToolCallStatus::Error;
                                    records.push(record);
                                    self.publish_tools(message_id, &records);
                                    let _ = chats
                                        .save_output(message_id, &content, &reasoning, None, None);
                                    self.update_message(message_id, MessageStatus::Cancelled, None);
                                    return;
                                }
                                match made {
                                    Ok(image) => {
                                        made_images.push(image);
                                        if let Err(e) = chats.save_images(message_id, &made_images)
                                        {
                                            tracing::warn!(error = %e, message_id, "cannot save the picture");
                                        }
                                        (builtin::image_result(), None)
                                    }
                                    Err(text) => (text, None),
                                }
                            }
                            builtin::ARTIFACT_EDIT => artifacts.edit(&args),
                            _ => artifacts.create(&args),
                        };
                        record.duration_ms = Some(started.elapsed().as_millis() as u64);
                        let failed = serde_json::from_str::<serde_json::Value>(&text)
                            .ok()
                            .is_some_and(|v| v.get("error").is_some());
                        record.status = if failed {
                            ToolCallStatus::Error
                        } else {
                            ToolCallStatus::Done
                        };
                        record.result = Some(preview(&text));
                        if let Some(index) = made {
                            // The document goes with the answer; a marker keeps its place.
                            let mark = builtin::marker(index);
                            content.push_str(&mark);
                            self.events.chat_delta(message_id, &mark, "");
                            let stored = serde_json::to_value(&artifacts.made).unwrap_or_default();
                            if let Err(e) = chats.save_artifacts(message_id, &stored) {
                                tracing::warn!(error = %e, message_id, "cannot save the document");
                            }
                            let _ = chats.save_output(message_id, &content, &reasoning, None, None);
                            tracing::info!(message_id, tool = %def.function_name, "document saved");
                        }
                        text
                    }
                    (Some(def), Some(host)) => {
                        let allowed = if def.ask {
                            records.push(record.clone());
                            self.publish_tools(message_id, &records);
                            let decision = self.wait_for_decision(&call_id, cancel).await;
                            records.pop();
                            match decision {
                                Some(d) => {
                                    if d.allow && d.remember {
                                        host.remember_allow(def);
                                    }
                                    d.allow
                                }
                                None => {
                                    // Cancelled while waiting for consent.
                                    record.status = ToolCallStatus::Denied;
                                    records.push(record);
                                    self.publish_tools(message_id, &records);
                                    let _ = chats
                                        .save_output(message_id, &content, &reasoning, None, None);
                                    self.update_message(message_id, MessageStatus::Cancelled, None);
                                    return;
                                }
                            }
                        } else {
                            true
                        };
                        if allowed {
                            record.status = ToolCallStatus::Running;
                            records.push(record.clone());
                            self.publish_tools(message_id, &records);
                            records.pop();
                            let args = serde_json::from_str(&call.arguments)
                                .unwrap_or(serde_json::Value::Null);
                            let started = Instant::now();
                            let result = tokio::select! {
                                r = host.call(def, args) => Some(r),
                                _ = cancel.cancelled() => None,
                            };
                            record.duration_ms = Some(started.elapsed().as_millis() as u64);
                            match result {
                                Some(Ok((text, is_error))) => {
                                    record.status = if is_error {
                                        ToolCallStatus::Error
                                    } else {
                                        ToolCallStatus::Done
                                    };
                                    record.result = Some(preview(&text));
                                    text
                                }
                                Some(Err(e)) => {
                                    record.status = ToolCallStatus::Error;
                                    record.result = Some(e.clone());
                                    format!("Tool error: {e}")
                                }
                                None => {
                                    record.status = ToolCallStatus::Error;
                                    records.push(record);
                                    self.publish_tools(message_id, &records);
                                    let _ = chats
                                        .save_output(message_id, &content, &reasoning, None, None);
                                    self.update_message(message_id, MessageStatus::Cancelled, None);
                                    return;
                                }
                            }
                        } else {
                            record.status = ToolCallStatus::Denied;
                            denied_result()
                        }
                    }
                    _ => {
                        record.status = ToolCallStatus::Error;
                        record.result = Some("unknown tool".into());
                        format!("Unknown tool `{}`.", call.name)
                    }
                };
                records.push(record);
                self.publish_tools(message_id, &records);
                convo.push(ChatMessage::tool_result(&call_id, model_text));
            }
            self.update_message(message_id, MessageStatus::Running, None);
        }

        let out = last.unwrap_or_default();
        let _ = chats.save_output(
            message_id,
            &content,
            &reasoning,
            out.tokens,
            out.tokens_per_second,
        );
        if let (Some(drafted), Some(accepted)) = (out.draft_n, out.draft_accepted) {
            tracing::debug!(message_id, drafted, accepted, "speculative decoding");
            // Stored only when the user asked to see them under the answer.
            if defaults.show_draft
                && let Err(e) = chats.save_draft(message_id, drafted, accepted)
            {
                tracing::warn!(error = %e, message_id, "cannot save draft statistics");
            }
        }
        let (ctx_size, memory_mb) = {
            let st = self.lock();
            let loaded = st.loaded.as_ref();
            (loaded.map(|l| l.ctx), loaded.map(|l| l.memory_estimate_mb))
        };
        if let (Some(prompt_tokens), Some(ctx_size)) = (out.prompt_tokens, ctx_size) {
            let (system_chars, messages_chars, tools_chars) = shape;
            let (messages, system, tools) = lokalsi_core::chats::context_breakdown(
                prompt_tokens,
                system_chars,
                messages_chars,
                tools_chars,
            );
            let usage = ContextUsage {
                prompt_tokens,
                completion_tokens: answer_tokens(out.tokens, &out.content, &out.reasoning),
                ctx_size: i64::from(ctx_size),
                messages,
                system,
                tools,
                prompt_ms: out.prompt_ms.map(|ms| ms.round() as i64),
                prompt_tps: out.prompt_per_second.map(|tps| tps.round() as i64),
                answer_ms: out.predicted_ms.map(|ms| ms.round() as i64),
                memory_mb: memory_mb.and_then(|mb| i64::try_from(mb).ok()),
            };
            tracing::debug!(
                message_id,
                prompt_tokens,
                used = usage.used(),
                ctx_size,
                "context window use"
            );
            if let Err(e) = chats.save_context(message_id, &usage) {
                tracing::warn!(error = %e, message_id, "cannot save context window use");
            }
        }
        tracing::info!(
            message_id,
            tokens = ?out.tokens,
            tokens_per_second = ?out.tokens_per_second,
            tool_calls = records.len(),
            cancelled = out.cancelled,
            finish_reason = out.finish_reason.as_deref().unwrap_or("-"),
            "chat generation finished"
        );
        tracing::debug!(answer = %lokalsi_core::logging::loggable_content(&content), "chat answer");
        let status = if out.cancelled {
            MessageStatus::Cancelled
        } else {
            MessageStatus::Done
        };
        // The text stays; the chat says under it that it is not the whole answer.
        let note = out.is_cut().then_some(error_codes::ANSWER_CUT);
        self.update_message(message_id, status, note);
    }

    /// Makes room and loads `model` for the answer `message_id`; its status shows the
    /// steps. `false` when that ended the answer (cancelled or failed, already saved).
    /// The caller holds the turn (`generation`).
    async fn load_for_chat(
        self: &Arc<Self>,
        message_id: i64,
        model: &LoadRequest,
        ctx: u32,
        cancel: &CancellationToken,
    ) -> bool {
        if self.needs_load(model, ctx) {
            self.update_message(message_id, MessageStatus::Preparing, None);
            // Make room in GPU memory: other models may be unloaded (LRU).
            // Chat never waits for running jobs; llama.cpp offloads if needed.
            if let Some(s) = self.scheduler() {
                let room = s
                    .make_room(
                        self.gpu_memory_mb(model, &self.launch_extras(model)),
                        &self.slot,
                        false,
                        cancel,
                    )
                    .await;
                if room.is_none() {
                    self.update_message(message_id, MessageStatus::Cancelled, None);
                    return false;
                }
            }
        }
        let mut on_status = |s| self.update_message(message_id, s, None);
        let Err((code, detail)) = self.ensure_loaded(model, ctx, cancel, &mut on_status).await
        else {
            return true;
        };
        if cancel.is_cancelled() {
            self.update_message(message_id, MessageStatus::Cancelled, None);
        } else {
            self.update_message(
                message_id,
                MessageStatus::Failed,
                Some(&format!("{code}: {detail}")),
            );
        }
        false
    }

    // --- one-shot completions (pipelines, phone; M5) ------------------------------------

    /// Waits for this slot's turn, installs the engine if needed, makes room
    /// in GPU memory and loads `model`. Returns the turn (hold it while the
    /// request runs) and the server's `(base_url, token)`.
    async fn ready(
        self: &Arc<Self>,
        model: &LoadRequest,
        cancel: &CancellationToken,
        on_status: &mut (dyn FnMut(MessageStatus) + Send),
    ) -> Result<(tokio::sync::MutexGuard<'_, ()>, (String, String)), (&'static str, String)> {
        let interrupted = || (error_codes::INTERRUPTED, "cancelled".to_owned());
        let guard = tokio::select! {
            g = self.generation.lock() => g,
            _ = cancel.cancelled() => return Err(interrupted()),
        };
        let endpoint = self.load_for_turn(model, cancel, on_status).await?;
        Ok((guard, endpoint))
    }

    /// Like [`Self::ready`] for the local server (ADR 0025): the returned
    /// [`Upstream`] owns the turn, so a streamed answer can be passed through
    /// to the client; dropping it lets the next request in.
    pub async fn upstream(
        self: &Arc<Self>,
        model: &LoadRequest,
        cancel: &CancellationToken,
        on_status: &mut (dyn FnMut(MessageStatus) + Send),
    ) -> Result<Upstream, (&'static str, String)> {
        let interrupted = || (error_codes::INTERRUPTED, "cancelled".to_owned());
        let turn = tokio::select! {
            g = Arc::clone(&self.generation).lock_owned() => g,
            _ = cancel.cancelled() => return Err(interrupted()),
        };
        let (base_url, token) = self.load_for_turn(model, cancel, on_status).await?;
        Ok(Upstream {
            base_url,
            token,
            model_name: model.name.clone(),
            _turn: turn,
        })
    }

    /// The engine as installed and running `req` on `port`, without a process (tests).
    #[cfg(test)]
    pub(crate) fn pretend_loaded(&self, dir: &Path, port: u16, req: &LoadRequest) {
        self.db
            .conn()
            .execute(
                "INSERT INTO installed_engines (engine_id, build_id, version, backend, dir, installed_at)
                 VALUES ('llama-cpp', 'win-cuda13', 'v1.2.0', 'cuda', ?1, 0)",
                params![dir.join("engines").to_string_lossy()],
            )
            .unwrap();
        let mut inner = self.lock();
        inner.server = Some(RunningServer::listening(port, req.path.clone()));
        inner.loaded = Some(LoadedModel {
            model_id: req.model_id.clone(),
            variant_id: req.variant_id.clone(),
            name: req.name.clone(),
            memory_estimate_mb: req.memory_estimate_mb,
            since: 0,
            ctx: req.context(&[]),
            kv_compact: req.kv_compact,
        });
    }

    /// Installs the engine if needed, makes room and loads `model`.
    /// The caller holds the turn (`generation`).
    async fn load_for_turn(
        self: &Arc<Self>,
        model: &LoadRequest,
        cancel: &CancellationToken,
        on_status: &mut (dyn FnMut(MessageStatus) + Send),
    ) -> Result<(String, String), (&'static str, String)> {
        let interrupted = || (error_codes::INTERRUPTED, "cancelled".to_owned());
        let min_engine = model.min_engine_version.as_deref();
        if !self.engine_ready(min_engine) {
            on_status(MessageStatus::Preparing);
            tokio::select! {
                r = self.ensure_installed_for(min_engine) => r.map_err(|e| (error_codes::ENGINE_INSTALL, e.to_string()))?,
                _ = cancel.cancelled() => return Err(interrupted()),
            }
        }
        let ctx = model.context(&[]);
        if self.needs_load(model, ctx) {
            on_status(MessageStatus::Preparing);
            if let Some(s) = self.scheduler() {
                s.make_room(
                    self.gpu_memory_mb(model, &self.launch_extras(model)),
                    &self.slot,
                    false,
                    cancel,
                )
                .await
                .ok_or_else(interrupted)?;
            }
        }
        self.ensure_loaded(model, ctx, cancel, on_status)
            .await
            .map_err(|e| {
                if cancel.is_cancelled() {
                    interrupted()
                } else {
                    e
                }
            })?;
        on_status(MessageStatus::Running);
        if let Some(s) = self.scheduler() {
            s.touch(&self.slot);
        }
        self.lock()
            .server
            .as_ref()
            .map(|s| (s.base_url(), s.token().to_owned()))
            .ok_or((error_codes::ENGINE_CRASHED, String::new()))
    }

    /// Answers typed questions about `state` with a decision model through
    /// `/v1/systemone` (ADR 0024). Installs and loads like [`Self::complete`].
    pub async fn decide(
        self: &Arc<Self>,
        model: &LoadRequest,
        state: &str,
        questions: &[lokalsi_core::decisions::Question],
        cancel: &CancellationToken,
        on_status: &mut (dyn FnMut(MessageStatus) + Send),
    ) -> Result<lokalsi_core::decisions::Decision, (&'static str, String)> {
        let interrupted = || (error_codes::INTERRUPTED, "cancelled".to_owned());
        lokalsi_core::decisions::validate(state, questions)
            .map_err(|e| (error_codes::DECISION_INVALID, e.to_string()))?;
        let (_guard, (base_url, token)) = self.ready(model, cancel, on_status).await?;
        tracing::info!(model = %model.model_id, questions = questions.len(), "decision started");
        tracing::debug!(state = %lokalsi_core::logging::loggable_content(state), "decision state");
        let started = Instant::now();
        let out = tokio::select! {
            r = llama::decide_at(&self.local, &base_url, &token, state, questions) => r,
            _ = cancel.cancelled() => return Err(interrupted()),
        };
        let decision = out.map_err(|e| {
            tracing::error!(error = %e, "decision failed");
            (e.code(), e.to_string())
        })?;
        tracing::info!(
            tokens = ?decision.input_tokens,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "decision finished"
        );
        Ok(decision)
    }

    /// Generates one answer to `messages` without a chat session and without
    /// tools: installs the engine if needed, makes room in GPU memory, loads
    /// the model and waits for its turn like a chat job. `on_status` reports
    /// `preparing` / `loading_model` / `running`. Without `params.max_tokens`
    /// the answer is limited by [`default_answer_tokens`], so a thinking model
    /// cannot run until the context window is full (ADR 0025) – unless the caller
    /// asks for that with `params.whole_window` (someone watches and can stop it).
    /// Errors are `(code, detail)` with `error_codes`; cancelling returns `interrupted`.
    pub async fn complete(
        self: &Arc<Self>,
        model: &LoadRequest,
        messages: &[ChatMessage],
        params: &ChatParams,
        cancel: &CancellationToken,
        on_status: &mut (dyn FnMut(MessageStatus) + Send),
    ) -> Result<llama::ChatOutcome, (&'static str, String)> {
        self.complete_with(model, messages, params, cancel, on_status, &mut |_, _| {})
            .await
    }

    /// [`Self::complete`] that also hands every fragment `(content, reasoning)`
    /// to `on_delta` as it arrives (the phone's streamed chat, ADR 0046); both
    /// are empty while the model writes a tool call.
    pub async fn complete_with(
        self: &Arc<Self>,
        model: &LoadRequest,
        messages: &[ChatMessage],
        params: &ChatParams,
        cancel: &CancellationToken,
        on_status: &mut (dyn FnMut(MessageStatus) + Send),
        on_delta: &mut (dyn FnMut(&str, &str) + Send),
    ) -> Result<llama::ChatOutcome, (&'static str, String)> {
        let interrupted = || (error_codes::INTERRUPTED, "cancelled".to_owned());
        let (_guard, endpoint) = self.ready(model, cancel, on_status).await?;
        let mut params = self.with_model_defaults(model, params.clone());
        if params.max_tokens.is_none() && !params.whole_window {
            params.max_tokens = Some(default_answer_tokens(messages, model.context(&[])));
        }
        let params = &params;
        tracing::info!(model = %model.model_id, messages = messages.len(), max_tokens = ?params.max_tokens, "completion started");
        tracing::debug!(
            prompt = %lokalsi_core::logging::loggable_content(messages.last().and_then(|m| m.content.as_deref()).unwrap_or("")),
            "completion prompt"
        );
        let started = Instant::now();
        // A client's tools only for a model that can call them (ADR 0051).
        let tools: &[serde_json::Value] = if model.supports_tools {
            &params.client_tools
        } else {
            &[]
        };
        let out = stream_with(
            &self.local,
            &endpoint,
            messages,
            tools,
            params,
            cancel,
            on_delta,
        )
        .await
        .map_err(|failed| {
            let (_, err) = *failed;
            let code = if err.is_context_full() {
                error_codes::CONTEXT_FULL
            } else {
                error_codes::ENGINE_ERROR
            };
            tracing::error!(error = %err, "completion failed");
            (code, err.to_string())
        })?;
        if out.cancelled {
            return Err(interrupted());
        }
        tracing::info!(
            tokens = ?out.tokens,
            elapsed_ms = started.elapsed().as_millis() as u64,
            finish_reason = out.finish_reason.as_deref().unwrap_or("-"),
            "completion finished"
        );
        tracing::debug!(answer = %lokalsi_core::logging::loggable_content(&out.content), "completion answer");
        Ok(out)
    }

    // --- tools (M2b) --------------------------------------------------------------------

    pub fn set_tool_host(&self, host: Arc<dyn ToolHost>) {
        *self.tool_host.lock().unwrap_or_else(|p| p.into_inner()) = Some(host);
    }

    fn tool_host(&self) -> Option<Arc<dyn ToolHost>> {
        self.tool_host
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// The image mode (ADR 0071). The maker usually holds the app's runner and
    /// with it this service: both live as long as the app.
    pub fn set_image_maker(&self, maker: Arc<dyn ImageMaker>) {
        *self.image_maker.lock().unwrap_or_else(|p| p.into_inner()) = Some(maker);
    }

    fn image_maker(&self) -> Option<Arc<dyn ImageMaker>> {
        self.image_maker
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// The chat may offer `image_create`: there is an image mode and a model for it.
    pub fn image_ready(&self) -> bool {
        self.image_maker().is_some_and(|m| m.ready())
    }

    fn publish_tools(&self, message_id: i64, records: &[ToolCallRecord]) {
        let json = serde_json::to_value(records).unwrap_or_else(|_| serde_json::json!([]));
        let chats = Chats::new(&self.db);
        if let Err(e) = chats.save_tool_calls(message_id, &json) {
            tracing::warn!(message_id, error = %e, "cannot save tool calls");
        }
        if let Ok(Some(m)) = chats.message(message_id) {
            self.events.chat_updated(&m);
        }
    }

    /// Waits for the user's answer to a consent prompt; `None` when cancelled.
    async fn wait_for_decision(
        &self,
        call_id: &str,
        cancel: &CancellationToken,
    ) -> Option<Decision> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.consents
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(call_id.to_owned(), tx);
        tracing::info!(call_id, "waiting for the user to allow a tool call");
        let decision = tokio::select! {
            d = rx => d.ok(),
            _ = cancel.cancelled() => None,
        };
        self.consents
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(call_id);
        decision
    }

    /// The user's answer from the UI. Returns false when nothing was waiting.
    pub fn decide_tool(&self, call_id: &str, decision: Decision) -> bool {
        tracing::info!(
            call_id,
            allow = decision.allow,
            remember = decision.remember,
            "tool call decision"
        );
        match self
            .consents
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(call_id)
        {
            Some(tx) => tx.send(decision).is_ok(),
            None => false,
        }
    }
}
/// `stream_chat` against a server identified by `(base_url, token)`, keeping
/// the partial output when the stream breaks.
/// Tokens of the answer that the next prompt will contain: the reasoning is
/// not sent back, so its share (by characters) is left out (ADR 0041).
fn answer_tokens(tokens: Option<i64>, content: &str, reasoning: &str) -> i64 {
    let tokens = tokens.unwrap_or(0);
    let (c, r) = (content.chars().count(), reasoning.chars().count());
    if c + r == 0 {
        return 0;
    }
    (tokens as f64 * c as f64 / (c + r) as f64).round() as i64
}

/// How many times one request may be shortened after "context full".
const MAX_OVERFLOW_TRIMS: u32 = 8;

/// Shortens a conversation that no longer fits the context window
/// (ADR 0044). Whole turns (a user message with the answers and tool
/// results after it) are dropped, oldest first, about a quarter of the
/// droppable text per call. Always kept: the system prompt and the current
/// turn; with [`ContextOverflow::TruncateMiddle`] also the first turn.
/// Returns `false` when nothing can be dropped (or the policy is to stop).
fn trim_history(convo: &mut Vec<ChatMessage>, policy: ContextOverflow) -> bool {
    if policy == ContextOverflow::StopAtLimit {
        return false;
    }
    let len = |m: &ChatMessage| {
        m.content.as_deref().map_or(0, |c| c.chars().count())
            + m.tool_calls
                .as_ref()
                .map_or(0, |t| t.to_string().chars().count())
            + m.images.len() * IMAGE_CHARS
    };
    // Starts of turns (user messages) after the leading system messages.
    let head = convo.iter().take_while(|m| m.role == "system").count();
    let starts: Vec<usize> = (head..convo.len())
        .filter(|&i| convo[i].role == "user")
        .collect();
    let Some(&current) = starts.last() else {
        return false;
    };
    let skip = usize::from(policy == ContextOverflow::TruncateMiddle);
    let droppable: Vec<usize> = starts
        .iter()
        .copied()
        .filter(|&i| i < current)
        .skip(skip)
        .collect();
    let Some(&from) = droppable.first() else {
        return false;
    };
    let region: usize = convo[from..current].iter().map(len).sum();
    let target = region.div_ceil(4);
    let mut to = current;
    let mut dropped = 0;
    for (n, &start) in droppable.iter().enumerate() {
        let end = droppable.get(n + 1).copied().unwrap_or(current);
        dropped += convo[start..end].iter().map(len).sum::<usize>();
        to = end;
        if dropped >= target {
            break;
        }
    }
    convo.drain(from..to);
    true
}

/// An image counted as text when the context is measured: Gemma 4 spends
/// about 280 tokens on an image, a token is about 4 characters (ADR 0054).
const IMAGE_CHARS: usize = 1_100;

/// Characters of the system message, the other messages and the tool
/// definitions of one request, for the context breakdown (ADR 0041).
fn prompt_shape(convo: &[ChatMessage], tools: &[serde_json::Value]) -> (usize, usize, usize) {
    let len = |m: &ChatMessage| {
        m.content.as_deref().map_or(0, |c| c.chars().count())
            + m.tool_calls
                .as_ref()
                .map_or(0, |t| t.to_string().chars().count())
            + m.images.len() * IMAGE_CHARS
    };
    let (system, rest) = match convo.split_first() {
        Some((first, rest)) if first.role == "system" => (len(first), rest),
        _ => (0, convo),
    };
    let tools = if tools.is_empty() {
        0
    } else {
        serde_json::Value::Array(tools.to_vec())
            .to_string()
            .chars()
            .count()
    };
    (system, rest.iter().map(len).sum(), tools)
}

async fn stream_with(
    http: &reqwest::Client,
    (base, token): &(String, String),
    history: &[ChatMessage],
    tools: &[serde_json::Value],
    params: &ChatParams,
    cancel: &CancellationToken,
    on_delta: &mut (dyn FnMut(&str, &str) + Send),
) -> Result<llama::ChatOutcome, Box<(llama::ChatOutcome, ChatError)>> {
    let mut partial = llama::ChatOutcome::default();
    let mut track = |c: &str, r: &str| {
        partial.content.push_str(c);
        partial.reasoning.push_str(r);
        on_delta(c, r);
    };
    let res = llama::stream_chat_at(
        http, base, token, history, tools, params, cancel, &mut track,
    )
    .await;
    res.map_err(|e| Box::new((partial, e)))
}

/// Share of `estimate_mb` on the GPU with `on_gpu` of `total` layers there.
/// Unknown `total`: all of it, unless nothing is on the GPU.
fn gpu_share_mb(estimate_mb: u64, on_gpu: u32, total: Option<u32>) -> u64 {
    match total {
        _ if on_gpu == 0 => 0,
        Some(total) if total > 0 && on_gpu < total => {
            estimate_mb * u64::from(on_gpu) / u64::from(total)
        }
        _ => estimate_mb,
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn overflow_drops_whole_old_turns() {
        let m = |role: &str, text: &str| ChatMessage::text(role, text);
        let convo = vec![
            m("system", "sys"),
            m("user", "first question"),
            m("assistant", "first answer"),
            m("user", "second question"),
            m("assistant", "second answer"),
            m("user", "third question"),
            m("assistant", "third answer"),
            m("user", "now"),
        ];
        let texts = |c: &[ChatMessage]| -> Vec<String> {
            c.iter()
                .map(|m| m.content.clone().unwrap_or_default())
                .collect()
        };

        let mut stop = convo.clone();
        assert!(!trim_history(&mut stop, ContextOverflow::StopAtLimit));
        assert_eq!(stop.len(), convo.len());

        let mut rolling = convo.clone();
        assert!(trim_history(&mut rolling, ContextOverflow::RollingWindow));
        assert_eq!(
            texts(&rolling),
            [
                "sys",
                "second question",
                "second answer",
                "third question",
                "third answer",
                "now"
            ]
        );
        while trim_history(&mut rolling, ContextOverflow::RollingWindow) {}
        assert_eq!(
            texts(&rolling),
            ["sys", "now"],
            "system and the current turn stay"
        );

        let mut middle = convo.clone();
        assert!(trim_history(&mut middle, ContextOverflow::TruncateMiddle));
        assert_eq!(
            texts(&middle),
            [
                "sys",
                "first question",
                "first answer",
                "third question",
                "third answer",
                "now"
            ]
        );
        while trim_history(&mut middle, ContextOverflow::TruncateMiddle) {}
        assert_eq!(
            texts(&middle),
            ["sys", "first question", "first answer", "now"]
        );
    }

    #[test]
    fn answer_tokens_leave_reasoning_out() {
        assert_eq!(answer_tokens(Some(100), "abc", ""), 100);
        assert_eq!(answer_tokens(Some(100), "a", "bcd"), 25);
        assert_eq!(answer_tokens(Some(100), "", ""), 0);
        assert_eq!(answer_tokens(None, "abc", "d"), 0);
    }

    use super::*;

    #[test]
    fn context_choice_max_reads_the_model_file() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("none.gguf");
        assert_eq!(
            chosen_ctx(None, &missing),
            None,
            "automatic stays automatic"
        );
        assert_eq!(chosen_ctx(Some(16384), &missing), Some(16384));
        assert_eq!(
            chosen_ctx(Some(CTX_MAX), &missing),
            Some(CTX_MAX_FALLBACK),
            "unreadable file"
        );

        let mut b = b"GGUF".to_vec();
        b.extend(3u32.to_le_bytes());
        b.extend(0u64.to_le_bytes());
        b.extend(2u64.to_le_bytes());
        for (key, value) in [
            ("general.architecture", None),
            ("qwen3.context_length", Some(40_960u32)),
        ] {
            b.extend((key.len() as u64).to_le_bytes());
            b.extend(key.as_bytes());
            match value {
                None => {
                    b.extend(8u32.to_le_bytes());
                    b.extend(5u64.to_le_bytes());
                    b.extend(b"qwen3");
                }
                Some(n) => {
                    b.extend(4u32.to_le_bytes());
                    b.extend(n.to_le_bytes());
                }
            }
        }
        let model = dir.path().join("m.gguf");
        std::fs::write(&model, b).unwrap();
        assert_eq!(chosen_ctx(Some(CTX_MAX), &model), Some(40_960));
    }

    #[test]
    fn drafter_is_loaded_only_when_everything_fits() {
        // Muse Glimmer 1.5 30B: estimate 19 226 MB, drafter 1 797 MB (ADR 0074).
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dflash.gguf");
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(1_883_980_192).unwrap();
        let plan = |budget, ctx, drafter| {
            plan_drafter(budget, 19_226, Some(20), MAX_TOOLS_CTX, ctx, drafter)
        };
        let some = || Some(path.clone());
        let left = 24_064 - 1_797 - DRAFTER_BUFFERS_MB;
        assert_eq!(plan(Some(24_064), None, some()), (Some(left), some()));
        // A 16 GB card has no room; a huge window leaves none on 24 GB.
        assert_eq!(plan(Some(15_872), None, some()), (Some(15_872), None));
        let huge = Some(1_048_576);
        assert_eq!(plan(Some(24_064), huge, some()), (Some(24_064), None));
        assert_eq!(plan(None, None, some()), (None, None), "unknown budget");
        assert_eq!(plan(Some(24_064), None, None), (Some(24_064), None));
        let gone = Some(dir.path().join("gone.gguf"));
        assert_eq!(plan(Some(24_064), None, gone), (Some(24_064), None));
    }

    #[test]
    fn a_drafter_alone_does_not_reload_the_model() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dflash.gguf");
        std::fs::write(&path, b"x").unwrap();
        let plain = LaunchExtras::default();
        let with = LaunchExtras {
            draft: Some(DraftLaunch::own(path)),
            ..LaunchExtras::default()
        };
        let later = now_secs() + 60;
        assert!(launch_still_good(&plain, &plain, later));
        // The chat has room for it, the server's window has not: both ways.
        assert!(launch_still_good(&with, &plain, later));
        assert!(launch_still_good(&plain, &with, later));
        assert!(!launch_still_good(&plain, &with, 0), "just downloaded");
        // Every other difference still reloads, also a draft model of the user.
        let layers = LaunchExtras {
            gpu_layers: Some(3),
            ..with.clone()
        };
        assert!(!launch_still_good(&with, &layers, later));
        let mut chosen = with.clone();
        chosen.draft.as_mut().unwrap().own_type = false;
        assert!(!launch_still_good(&with, &chosen, later));
        assert!(!launch_still_good(&chosen, &plain, later));
    }

    #[test]
    fn weights_fit_reads_the_estimate_without_its_cache() {
        // Qwen4 35B-A3B UD-IQ4_XS: estimate 23 490 MB, ~19.7 GB of weights.
        assert!(weights_fit(None, 23_490, Some(30)), "unknown budget");
        assert!(weights_fit(Some(23_552), 23_490, Some(30)), "24 GB card");
        assert!(!weights_fit(Some(15_872), 23_490, Some(30)), "16 GB card");
        assert!(!weights_fit(Some(7_680), 23_490, Some(30)), "8 GB card");
        // A small dense model fits an 8 GB card.
        assert!(weights_fit(Some(7_680), 6_000, None));
    }

    #[test]
    fn moe_experts_move_only_on_auto_layers_and_a_new_engine() {
        use llama::MoePlacement::{ExpertsInRam, Fit};
        let mut req = LoadRequest {
            model_id: "m".into(),
            variant_id: "v".into(),
            name: "M".into(),
            path: PathBuf::from("/m/x.gguf"),
            memory_estimate_mb: 20_000,
            supports_tools: false,
            ctx_size: None,
            ctx_limit: 8192,
            kv_compact: false,
            projector: None,
            drafter: None,
            ngram_table: false,
            min_engine_version: None,
            moe: false,
            weights_fit_gpu: false,
        };
        assert_eq!(moe_placement(&req, None, true), None, "dense model");
        req.moe = true;
        assert_eq!(moe_placement(&req, None, true), Some(Fit));
        assert_eq!(
            moe_placement(&req, Some(20), true),
            None,
            "-ngl from the Inspector"
        );
        assert_eq!(
            moe_placement(&req, None, false),
            None,
            "engine without the flag"
        );
        req.ngram_table = true;
        assert_eq!(moe_placement(&req, None, true), Some(ExpertsInRam));
        req.weights_fit_gpu = true;
        assert_eq!(
            moe_placement(&req, None, true),
            None,
            "fits: all on the card"
        );
    }

    #[test]
    fn gpu_share_scales_with_offloaded_layers() {
        assert_eq!(gpu_share_mb(8000, 0, Some(32)), 0, "processor only");
        assert_eq!(gpu_share_mb(8000, 16, Some(32)), 4000);
        assert_eq!(gpu_share_mb(8000, 999, Some(32)), 8000, "all layers");
        assert_eq!(
            gpu_share_mb(8000, 16, None),
            8000,
            "unknown count keeps the estimate"
        );
    }

    struct NoEvents;
    impl EngineEvents for NoEvents {}

    #[test]
    fn one_shot_answers_get_a_limit() {
        let short = [llama::ChatMessage::text(
            "user",
            "Napisz jedno zdanie o górach.",
        )];
        assert_eq!(
            default_answer_tokens(&short, 32_768),
            DEFAULT_ANSWER_TOKENS + 9
        );
        // A long text to translate: room for an answer as long as the text.
        let long = [llama::ChatMessage::text("user", "x".repeat(30_000))];
        assert_eq!(default_answer_tokens(&long, 32_768), 22_768);
        // Never more than what is left of the window.
        assert_eq!(default_answer_tokens(&long, 12_000), 2_000);
        assert_eq!(default_answer_tokens(&long, 8_192), 256);
    }

    #[test]
    fn context_fits_tools_and_memory() {
        let tools = vec![serde_json::json!({ "d": "x".repeat(90_000) })]; // ≈30k tokens
        assert_eq!(context_for(&[]), DEFAULT_CTX);
        assert_eq!(context_for(&tools), MAX_TOOLS_CTX);
        // 24 GB card, 9 GB model → room for the largest automatic window.
        assert_eq!(ctx_limit(Some(24_000), 9_000), MAX_TOOLS_CTX);
        assert!(!ctx_plan(Some(24_000), 9_000).kv_compact);
        // 12 GB card, same model: an f16 cache would give ≈14k tokens (8192);
        // the compact cache takes half the memory → the largest window.
        assert_eq!(
            ctx_plan(Some(12_000), 9_000),
            CtxPlan {
                ctx_limit: MAX_TOOLS_CTX,
                kv_compact: true
            }
        );
        // 8 GB card (7 680 MB budget), Gemma 4 12B IQ4_XS (7 713 MB estimate):
        // f16 leaves no room at all, compact gives 8k (measured: 32k fits).
        assert_eq!(
            ctx_plan(Some(7_680), 7_713),
            CtxPlan {
                ctx_limit: 8192,
                kv_compact: true
            }
        );
        // Bielik 11B Q6_K (10 638 MB) on a 12 GB card: 16k with q8_0 measured
        // at ≈10.9 GB.
        assert_eq!(ctx_limit(Some(11_776), 10_638), 16384);
        // Model does not fit even without a cache: the smallest window.
        assert_eq!(ctx_limit(Some(9_200), 10_500), MIN_CTX);
        assert_eq!(ctx_plan(None, 9_000).ctx_limit, DEFAULT_CTX);
        assert!(!ctx_plan(None, 9_000).kv_compact);
        // The server's larger window: 24 GB card, 9 GB model → 64k compact,
        // 8 GB card → no more than the chat gets.
        assert_eq!(
            ctx_plan_up_to(Some(16_800), 8_500, MAX_SERVER_CTX),
            CtxPlan {
                ctx_limit: MAX_SERVER_CTX,
                kv_compact: true
            }
        );
        assert_eq!(
            ctx_plan_up_to(Some(7_680), 7_713, MAX_SERVER_CTX),
            ctx_plan(Some(7_680), 7_713)
        );
        // Qwen4 35B-A3B IQ4_XS (23 490 MB estimate) on a 24 GB card: the guess
        // (≈470 MB per 1k) gave 16k compact; its 11 attention layers need
        // ≈28 MB per 1k with the margin → the server's whole 64k in f16.
        assert_eq!(
            ctx_plan_up_to(Some(24_000), 23_490, MAX_SERVER_CTX),
            CtxPlan {
                ctx_limit: 16384,
                kv_compact: true
            }
        );
        assert_eq!(
            ctx_plan_measured(Some(24_000), 23_490, MAX_SERVER_CTX, Some(28)),
            CtxPlan {
                ctx_limit: MAX_SERVER_CTX,
                kv_compact: false
            }
        );
        // A small dense model (Qwen3 1.7B) whose real cache is larger than
        // the guess gets less: 16k instead of 64k on a 4 GB budget.
        assert_eq!(
            ctx_plan_up_to(Some(4_000), 1_700, MAX_SERVER_CTX).ctx_limit,
            MAX_SERVER_CTX
        );
        assert_eq!(
            ctx_plan_measured(Some(4_000), 1_700, MAX_SERVER_CTX, Some(135)),
            CtxPlan {
                ctx_limit: 16384,
                kv_compact: true
            }
        );
        // Muse Glimmer 1.5 30B (19 226 MB, 16 MB per 1k): 32k costs less than the
        // 8k cache in its estimate. A dense model and an unknown one keep 8k.
        assert_eq!(reserved_ctx(19_226, Some(16)), MAX_TOOLS_CTX);
        assert_eq!(reserved_ctx(1_700, Some(135)), DEFAULT_CTX);
        assert_eq!(reserved_ctx(19_226, None), DEFAULT_CTX);
        // Without a budget the default stays.
        assert_eq!(
            ctx_plan_measured(None, 23_490, MAX_SERVER_CTX, Some(28)).ctx_limit,
            DEFAULT_CTX
        );

        let mut req = LoadRequest {
            model_id: "m".into(),
            variant_id: "v".into(),
            name: "M".into(),
            path: PathBuf::new(),
            memory_estimate_mb: 9_000,
            supports_tools: true,
            ctx_size: None,
            ctx_limit: 8192,
            kv_compact: true,
            projector: None,
            drafter: None,
            ngram_table: false,
            min_engine_version: None,
            moe: false,
            weights_fit_gpu: true,
        };
        assert_eq!(req.context(&tools), 8192, "auto is capped by memory");
        req.ctx_size = Some(65536);
        assert_eq!(req.context(&tools), 65536, "the user's choice wins");
    }

    fn service(dir: &Path) -> Arc<EngineService> {
        service_on(dir, "windows-x64")
    }

    fn service_on(dir: &Path, platform: &str) -> Arc<EngineService> {
        let db = Arc::new(Db::open(&dir.join("app.db")).unwrap());
        EngineService::new(
            EngineManifest::llama_cpp(),
            db,
            reqwest::Client::new(),
            platform.into(),
            dir.join("engines"),
            &dir.join("logs"),
            Arc::new(NoEvents),
        )
    }

    #[test]
    fn starts_not_installed_with_build_options() {
        let dir = tempfile::tempdir().unwrap();
        let s = service(dir.path());
        let st = s.status(None);
        assert_eq!(st.state, EngineState::NotInstalled);
        assert_eq!(
            st.builds.len(),
            1,
            "without a hardware profile only the CPU build is offered"
        );
        assert!(st.builds[0].recommended);
    }

    /// ADR 0059: a model that needs a newer engine than the installed one
    /// does not count the engine as ready; a need the catalogue cannot meet
    /// is a clear error, not a download.
    #[tokio::test]
    async fn a_model_can_ask_for_a_newer_engine() {
        let dir = tempfile::tempdir().unwrap();
        let s = service(dir.path());
        assert!(!s.engine_ready(None), "nothing installed");
        s.db.conn()
            .execute(
                "INSERT INTO installed_engines (engine_id, build_id, version, backend, dir, installed_at)
                 VALUES ('llama-cpp', 'win-cuda13', 'v0.9.0', 'cuda', ?1, 0)",
                params![dir.path().join("engines").to_string_lossy()],
            )
            .unwrap();
        assert!(s.engine_ready(None));
        assert!(s.engine_ready(Some("v0.9.0")));
        assert!(!s.engine_ready(Some("v1.1.1")), "Qwen4 needs b12977");
        let decider = EngineService::second_slot(&s, "llama-cpp-decision");
        assert!(
            !decider.engine_ready(Some("v1.1.1")),
            "the slots share the install"
        );
        s.ensure_installed_for(Some("v0.9.0")).await.unwrap();
        let err = s.ensure_installed_for(Some("v99.0.0")).await.unwrap_err();
        assert!(matches!(err, EngineError::TooOld { .. }), "{err}");
        assert_eq!(s.installed().unwrap().unwrap().version, "v0.9.0");
    }

    #[tokio::test]
    async fn a_second_slot_shares_the_install_but_not_the_resident() {
        let dir = tempfile::tempdir().unwrap();
        let primary = service(dir.path());
        let scheduler = Scheduler::new();
        primary.set_scheduler(Arc::clone(&scheduler));
        let decider = EngineService::second_slot(&primary, "llama-cpp-decision");
        assert_eq!(decider.slot(), "llama-cpp-decision");
        assert_eq!(primary.slot(), "llama-cpp");
        assert!(decider.log_path.ends_with("engine-llama-cpp-decision.log"));
        assert_eq!(primary.slots.lock().unwrap().len(), 1);
        // Both slots see the same installed build.
        primary
            .db
            .conn()
            .execute(
                "INSERT INTO installed_engines (engine_id, build_id, version, backend, dir, installed_at)
                 VALUES ('llama-cpp', 'b', 'v', 'cpu', ?1, 0)",
                params![dir.path().join("engines").to_string_lossy()],
            )
            .unwrap();
        assert!(decider.installed().unwrap().is_some());
        // Two residents of one engine, released separately.
        scheduler.resident_loaded(primary.slot(), "chat", 1000);
        scheduler.resident_loaded(decider.slot(), "decision", 500);
        let keys: Vec<String> = scheduler
            .status()
            .items
            .into_iter()
            .map(|i| i.key)
            .collect();
        assert!(keys.contains(&"resident:llama-cpp".to_owned()), "{keys:?}");
        assert!(
            keys.contains(&"resident:llama-cpp-decision".to_owned()),
            "{keys:?}"
        );
        // Without a model file the decision fails before any server starts.
        let load = LoadRequest {
            model_id: "basal".into(),
            variant_id: "q8_0".into(),
            name: "Basal".into(),
            path: dir.path().join("missing.gguf"),
            memory_estimate_mb: 500,
            supports_tools: false,
            ctx_size: Some(4096),
            ctx_limit: 4096,
            kv_compact: false,
            projector: None,
            drafter: None,
            ngram_table: false,
            min_engine_version: None,
            moe: false,
            weights_fit_gpu: true,
        };
        let q = lokalsi_core::decisions::Question {
            id: "q".into(),
            instructions: "Spam?".into(),
            kind: lokalsi_core::decisions::QuestionKind::YesNo,
        };
        let err = decider
            .decide(
                &load,
                "",
                std::slice::from_ref(&q),
                &CancellationToken::new(),
                &mut |_| {},
            )
            .await
            .unwrap_err();
        assert_eq!(err.0, error_codes::DECISION_INVALID);
        let err = decider
            .decide(&load, "tekst", &[q], &CancellationToken::new(), &mut |_| {})
            .await
            .unwrap_err();
        assert_eq!(err.0, error_codes::ENGINE_MISSING);
        assert!(primary.loaded().is_none());
    }

    /// A model server whose answers all run out of room in the middle of a tool
    /// call (ADR 0070). Returns its port and the number of requests it got.
    async fn cut_server() -> (u16, Arc<std::sync::atomic::AtomicUsize>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = Arc::clone(&asked);
        tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let mut buf = vec![0u8; 65536];
                let _ = socket.read(&mut buf).await;
                let events = [
                    r#"{"choices":[{"delta":{"reasoning_content":"hmm"}}]}"#,
                    r#"{"choices":[{"delta":{"content":"Oto gra."}}]}"#,
                    r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"artifact_create","arguments":"{\"title\":\"Tet"}}]}}]}"#,
                    r#"{"choices":[{"delta":{},"finish_reason":"length"}]}"#,
                    "[DONE]",
                ];
                let mut reply = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n".to_owned();
                for e in events {
                    reply.push_str(&format!("data: {e}\n\n"));
                }
                let _ = socket.write_all(reply.as_bytes()).await;
            }
        });
        (port, asked)
    }

    #[tokio::test]
    async fn an_answer_without_room_keeps_its_text_and_runs_no_half_tool() {
        let dir = tempfile::tempdir().unwrap();
        let s = service(dir.path());
        let (port, asked) = cut_server().await;
        let req = LoadRequest {
            model_id: "m".into(),
            variant_id: "v".into(),
            name: "M".into(),
            path: dir.path().join("missing.gguf"),
            memory_estimate_mb: 100,
            supports_tools: true,
            ctx_size: None,
            ctx_limit: DEFAULT_CTX,
            kv_compact: false,
            projector: None,
            drafter: None,
            ngram_table: false,
            min_engine_version: None,
            moe: false,
            weights_fit_gpu: true,
        };
        s.pretend_loaded(dir.path(), port, &req);
        // Its own drafter: on a graphics card only (ADR 0074).
        let drafter = dir.path().join("dflash.gguf");
        std::fs::write(&drafter, b"x").unwrap();
        let fast = LoadRequest {
            drafter: Some(drafter),
            ..req.clone()
        };
        assert!(s.launch_extras(&fast).draft.is_some_and(|d| d.own_type));
        let backend = |name: &str| {
            let sql = "UPDATE installed_engines SET backend = ?1";
            s.db.conn().execute(sql, params![name]).unwrap();
        };
        backend("cpu");
        assert_eq!(s.launch_extras(&fast).draft, None);
        backend("cuda");
        // The loaded model stays, unless its file was replaced (ADR 0069).
        let replaced = LoadRequest {
            path: dir.path().join("newer.gguf"),
            ..req.clone()
        };
        assert!(!s.needs_load(&req, DEFAULT_CTX));
        assert!(s.needs_load(&replaced, DEFAULT_CTX));
        let chats = Chats::new(&s.db);
        let session = chats.create_session("t").unwrap();
        chats
            .add_message(session.id, Role::User, "tetris", None, MessageStatus::Done)
            .unwrap();
        let reply = chats
            .add_message(
                session.id,
                Role::Assistant,
                "",
                Some(("m", "v")),
                MessageStatus::Queued,
            )
            .unwrap();
        let params = ChatParams {
            builtin: builtin::BuiltinTools {
                artifacts: true,
                ..Default::default()
            },
            ..ChatParams::default()
        };
        Arc::clone(&s).run_chat(reply.id, req, params).await;
        let m = chats.message(reply.id).unwrap().unwrap();
        assert_eq!(m.status, MessageStatus::Done);
        assert_eq!(m.content, "Oto gra.");
        assert_eq!(m.reasoning, "hmm");
        assert_eq!(m.error.as_deref(), Some(error_codes::ANSWER_CUT));
        assert_eq!(
            asked.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "the half-written tool call was not run"
        );
    }

    #[tokio::test]
    async fn chat_installs_the_engine_first_and_reports_failures() {
        let dir = tempfile::tempdir().unwrap();
        // No build exists for this platform, so the automatic install fails fast (no network).
        let s = service_on(dir.path(), "plan9-x64");
        let chats = Chats::new(&s.db);
        let session = chats.create_session("t").unwrap();
        chats
            .add_message(session.id, Role::User, "hej", None, MessageStatus::Done)
            .unwrap();
        let reply = chats
            .add_message(
                session.id,
                Role::Assistant,
                "",
                Some(("m", "v")),
                MessageStatus::Queued,
            )
            .unwrap();
        let req = LoadRequest {
            model_id: "m".into(),
            variant_id: "v".into(),
            name: "M".into(),
            path: dir.path().join("missing.gguf"),
            memory_estimate_mb: 100,
            supports_tools: false,
            ctx_size: None,
            ctx_limit: DEFAULT_CTX,
            kv_compact: false,
            projector: None,
            drafter: None,
            ngram_table: false,
            min_engine_version: None,
            moe: false,
            weights_fit_gpu: true,
        };
        Arc::clone(&s)
            .run_chat(reply.id, req, ChatParams::default())
            .await;
        let m = chats.message(reply.id).unwrap().unwrap();
        assert_eq!(m.status, MessageStatus::Failed);
        assert!(m.error.unwrap().starts_with(error_codes::ENGINE_INSTALL));
    }
}
