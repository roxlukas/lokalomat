//! Runs one Workshop mode to completion: used by pipelines (M5) and by the
//! local API for the phone. Chat uses a one-shot completion and decisions go through the
//! [`JobQueue`]; the media modes (image, speech, transcription, songs) are in
//! `media_modes.rs`.
//!
//! Which model to use is answered by a [`ModelResolver`]: the app resolves
//! like its own commands do (default model, else the first installed one);
//! [`LibraryResolver`] does the same from the catalog and the database.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use lokalsi_core::catalog::ModelRef;
use lokalsi_core::catalog::{Catalog, Modality, Model, Variant};
use lokalsi_core::chats::MessageStatus;
use lokalsi_core::db::Db;
use lokalsi_core::decisions::{self, Decision, Question};
use lokalsi_core::jobs::{Job, JobStatus, Jobs};
use lokalsi_core::library::Library;
use serde::Serialize;
use tokio_util::sync::CancellationToken;

use crate::activity::{Activity, Tracked};
use crate::llama::{ChatMessage, ChatOutcome, ChatParams};
use crate::queue::{DecisionRequest, JobQueue};
use crate::service::{
    EngineService, LoadRequest, MAX_SERVER_CTX, MAX_TOOLS_CTX, SlotView, Upstream, chosen_ctx,
    ctx_plan_measured, error_codes, measured_kv_per_1k_mb, plan_drafter, weights_fit,
};

/// A failure with a code the UI translates (`jobs.errors.*` / `errors.*`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModeError {
    pub code: String,
    pub detail: String,
}

impl ModeError {
    pub fn new(code: &str, detail: impl Into<String>) -> Self {
        ModeError {
            code: code.to_owned(),
            detail: detail.into(),
        }
    }

    /// From a job's stored error (`"code: detail"`).
    pub fn from_job(job: &Job) -> Self {
        if job.status == JobStatus::Cancelled {
            return ModeError::new(error_codes::INTERRUPTED, "cancelled");
        }
        let raw = job.error.clone().unwrap_or_default();
        match raw.split_once(": ") {
            Some((code, detail)) => ModeError::new(code, detail),
            None => ModeError::new(if raw.is_empty() { "error" } else { &raw }, ""),
        }
    }
}

impl std::fmt::Display for ModeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.detail)
    }
}

/// A downloaded model with the local path of every file (`(role, path)`).
#[derive(Debug, Clone)]
pub struct Resolved {
    pub model: Model,
    pub variant: Variant,
    pub files: Vec<(String, PathBuf)>,
}

impl Resolved {
    pub fn display_name(&self) -> String {
        format!("{} {}", self.model.name, self.variant.label)
    }

    /// The vision projector of a model that can see (ADR 0054), when downloaded.
    pub fn projector(&self) -> Option<PathBuf> {
        if !self.model.features.iter().any(|f| f == "vision") {
            return None;
        }
        self.files
            .iter()
            .find(|(role, _)| role == lokalsi_core::catalog::ROLE_MMPROJ)
            .map(|(_, p)| p.clone())
    }

    /// The drafter made for the model (ADR 0074), when downloaded.
    pub fn drafter(&self) -> Option<PathBuf> {
        self.files
            .iter()
            .find(|(role, _)| role == lokalsi_core::catalog::ROLE_DRAFTER)
            .map(|(_, p)| p.clone())
    }

    /// The variant is a split GGUF with an n-gram embedding table (ADR 0058).
    pub fn has_ngram_table(&self) -> bool {
        self.variant.ngram_table().is_some()
    }

    pub fn main_file(&self) -> Option<PathBuf> {
        self.files
            .iter()
            .find(|(role, _)| role == "model")
            .or(self.files.first())
            .map(|(_, p)| p.clone())
    }
}

pub trait ModelResolver: Send + Sync + 'static {
    /// The requested model, else the default of `modality`, else the first
    /// installed one. `cloning`: speech needs a model that clones voices.
    fn resolve(
        &self,
        modality: Modality,
        requested: Option<&ModelRef>,
        cloning: bool,
    ) -> Result<Resolved, ModeError>;
    /// Every installed model of `modality` that `resolve` would accept when
    /// asked for it by name (model pickers on the phone).
    fn installed(&self, _modality: Modality) -> Vec<Resolved> {
        Vec::new()
    }
    /// Context window chosen in the settings (`None` = automatic,
    /// [`crate::service::CTX_MAX`] = the model's own maximum).
    fn context_size(&self) -> Option<u32> {
        None
    }
    /// Context window chosen for the local server, like [`Self::context_size`].
    fn server_context_size(&self) -> Option<u32> {
        None
    }
    /// GPU memory budget in MB, used for the automatic context window.
    fn budget_mb(&self) -> Option<u64> {
        None
    }
}

pub fn has_cloning(model: &Model) -> bool {
    model.features.iter().any(|f| f == "voice_cloning")
}

/// Resolves models from the catalog and the database (examples, tests).
pub struct LibraryResolver {
    pub catalog: Catalog,
    pub db: Arc<Db>,
    pub budget_mb: Option<u64>,
}

impl LibraryResolver {
    fn local(&self, m: &Model, v: &Variant) -> Option<Vec<(String, PathBuf)>> {
        let installed = self.db.installed_files().ok()?;
        let mut out = Vec::new();
        for f in &v.files {
            let found = installed
                .iter()
                .find(|i| i.model_id == m.id && i.variant_id == v.id && i.file_path == f.path);
            match found {
                Some(i) => out.push((
                    f.role.clone().unwrap_or_else(|| "model".into()),
                    PathBuf::from(&i.local_path),
                )),
                // Without its projector or drafter the model still chats (ADR 0054, 0074).
                None if f.is_optional() => {}
                None => return None,
            }
        }
        Some(out)
    }
}

impl ModelResolver for LibraryResolver {
    fn resolve(
        &self,
        modality: Modality,
        requested: Option<&ModelRef>,
        cloning: bool,
    ) -> Result<Resolved, ModeError> {
        let lib = Library::new(&self.catalog, &self.db);
        let all = lib
            .all_models()
            .map_err(|e| ModeError::new("error", e.to_string()))?;
        let pick = |model_id: &str, variant_id: &str| -> Result<Resolved, ModeError> {
            let (model, _) = all
                .iter()
                .find(|(m, _)| m.id == model_id)
                .ok_or_else(|| ModeError::new("no_model", model_id))?;
            let variant = model
                .variant(variant_id)
                .ok_or_else(|| ModeError::new("no_model", variant_id))?;
            if model.modality != modality {
                return Err(ModeError::new("no_media_model", "wrong kind of model"));
            }
            let files = self
                .local(model, variant)
                .ok_or_else(|| ModeError::new("model_not_installed", model.name.clone()))?;
            Ok(Resolved {
                model: model.clone(),
                variant: variant.clone(),
                files,
            })
        };
        if let Some(r) = requested {
            return pick(&r.model_id, &r.variant_id);
        }
        let default = self
            .db
            .default_models()
            .ok()
            .and_then(|d| d.into_iter().find(|(k, _, _)| k == modality.as_str()));
        if let Some((_, m, v)) = default
            && let Ok(r) = pick(&m, &v)
            && (!cloning || has_cloning(&r.model))
        {
            return Ok(r);
        }
        all.iter()
            .filter(|(m, _)| m.modality == modality && (!cloning || has_cloning(m)))
            .find_map(|(m, _)| m.variants.iter().find_map(|v| pick(&m.id, &v.id).ok()))
            .ok_or_else(|| {
                if cloning {
                    ModeError::new("no_cloning_model", "no voice cloning model installed")
                } else if modality == Modality::Llm {
                    ModeError::new("no_model", "no chat model installed")
                } else {
                    ModeError::new("no_media_model", "no model installed")
                }
            })
    }

    fn installed(&self, modality: Modality) -> Vec<Resolved> {
        let lib = Library::new(&self.catalog, &self.db);
        let Ok(all) = lib.all_models() else {
            return Vec::new();
        };
        all.iter()
            .filter(|(m, _)| m.modality == modality)
            .flat_map(|(m, _)| {
                m.variants.iter().filter_map(|v| {
                    self.resolve(
                        modality,
                        Some(&ModelRef {
                            model_id: m.id.clone(),
                            variant_id: v.id.clone(),
                        }),
                        false,
                    )
                    .ok()
                })
            })
            .collect()
    }

    fn budget_mb(&self) -> Option<u64> {
        self.budget_mb
    }
}

/// Scheduler resident and log name of the decision models' llama-server.
pub const DECISION_SLOT: &str = "llama-cpp-decision";
/// Largest context window of the decision slot (states are short texts).
pub const DECISION_CTX: u32 = 16_384;

pub struct ModeRunner {
    db: Arc<Db>,
    queue: Arc<JobQueue>,
    llm: Arc<EngineService>,
    /// Second llama.cpp slot for decision models, so chat stays loaded (ADR 0024).
    decider: Arc<EngineService>,
    resolver: Arc<dyn ModelResolver>,
}

/// Status callback of a step: the job id once created, then status changes.
pub trait Progress: Send {
    fn job(&mut self, _job_id: i64) {}
    fn status(&mut self, _status: MessageStatus) {}
    /// Tokens of a chat answer: `add` more, or the engine's own `total` and speed at the end.
    fn tokens(&mut self, _add: u64, _total: Option<u64>, _tps: Option<f64>) {}
}

impl Progress for () {}

/// The Serwer view follows the answer (ADR 0072).
impl Progress for Tracked {
    fn status(&mut self, status: MessageStatus) {
        Tracked::status(self, status);
    }
    fn tokens(&mut self, add: u64, total: Option<u64>, tps: Option<f64>) {
        Tracked::tokens(self, add, total, tps);
    }
}

impl ModeRunner {
    pub fn new(
        db: Arc<Db>,
        queue: Arc<JobQueue>,
        llm: Arc<EngineService>,
        resolver: Arc<dyn ModelResolver>,
    ) -> Arc<Self> {
        let decider = EngineService::second_slot(&llm, DECISION_SLOT);
        Arc::new(ModeRunner {
            db,
            queue,
            llm,
            decider,
            resolver,
        })
    }

    pub fn db(&self) -> &Arc<Db> {
        &self.db
    }

    pub fn queue(&self) -> &Arc<JobQueue> {
        &self.queue
    }

    pub fn resolver(&self) -> &Arc<dyn ModelResolver> {
        &self.resolver
    }

    /// The decision models' llama.cpp slot (memory meter, stop, tests).
    pub fn decider(&self) -> &Arc<EngineService> {
        &self.decider
    }

    /// What programs, phones and the chat are asking the slots now (ADR 0072).
    pub fn activity(&self) -> &Arc<Activity> {
        self.llm.activity()
    }

    /// The chat and decision slots of llama.cpp, as the Serwer view lists them (ADR 0058).
    pub fn slots(&self) -> [SlotView; 2] {
        [self.llm.slot_view(), self.decider.slot_view()]
    }

    /// Waits for a media job: cancels it when `cancel` fires, then returns the stored job.
    pub async fn wait_job(
        &self,
        job_id: i64,
        run: impl std::future::Future<Output = ()>,
        cancel: &CancellationToken,
    ) -> Result<Job, ModeError> {
        let queue = Arc::clone(&self.queue);
        let watcher_cancel = cancel.clone();
        let done = CancellationToken::new();
        let done_watch = done.clone();
        let watcher = tokio::spawn(async move {
            tokio::select! {
                _ = watcher_cancel.cancelled() => { queue.cancel(job_id); }
                _ = done_watch.cancelled() => {}
            }
        });
        run.await;
        done.cancel();
        let _ = watcher.await;
        let job = Jobs::new(&self.db)
            .get(job_id)
            .map_err(|e| ModeError::new("error", e.to_string()))?
            .ok_or_else(|| ModeError::new("not_found", "job"))?;
        if job.status == JobStatus::Done {
            Ok(job)
        } else {
            Err(ModeError::from_job(&job))
        }
    }

    pub fn tag(&self, job_id: i64, source: Option<&serde_json::Value>) {
        if let Some(src) = source
            && let Err(e) = Jobs::new(&self.db).set_source(job_id, src)
        {
            tracing::warn!(job_id, error = %e, "cannot record the job source");
        }
    }

    // --- chat ----------------------------------------------------------------------

    /// What `llama-server` needs to load the chat model.
    pub fn load_request(&self, model: Option<&ModelRef>) -> Result<LoadRequest, ModeError> {
        let r = self.resolver.resolve(Modality::Llm, model, false)?;
        let path = r
            .main_file()
            .ok_or_else(|| ModeError::new("no_model", "variant without a model file"))?;
        let kv = measured_kv_per_1k_mb(&path);
        let ctx_size = chosen_ctx(self.resolver.context_size(), &path);
        let (budget, drafter) = plan_drafter(
            self.resolver.budget_mb(),
            r.variant.memory_estimate_mb,
            kv,
            MAX_TOOLS_CTX,
            ctx_size,
            r.drafter().filter(|_| self.llm.allows_drafter()),
        );
        let plan = ctx_plan_measured(budget, r.variant.memory_estimate_mb, MAX_TOOLS_CTX, kv);
        let weights_fit_gpu = weights_fit(
            self.resolver.budget_mb(),
            r.variant.memory_estimate_mb,
            measured_kv_per_1k_mb(&path),
        );
        Ok(LoadRequest {
            model_id: r.model.id.clone(),
            variant_id: r.variant.id.clone(),
            name: r.display_name(),
            path,
            memory_estimate_mb: r.variant.memory_estimate_mb,
            supports_tools: r.model.features.iter().any(|f| f == "tools"),
            ctx_size,
            ctx_limit: plan.ctx_limit,
            kv_compact: plan.kv_compact,
            projector: r.projector(),
            drafter,
            ngram_table: r.has_ngram_table(),
            min_engine_version: r.model.min_engine_version.clone(),
            moe: r.model.tags.iter().any(|t| t == "moe"),
            weights_fit_gpu,
        })
    }

    /// [`Self::load_request`] for the local server (ADR 0025/0028): agents get
    /// the largest window that fits, up to [`MAX_SERVER_CTX`], unless the
    /// server's own setting fixes one (ADR 0042).
    pub fn server_load_request(&self, model: Option<&ModelRef>) -> Result<LoadRequest, ModeError> {
        let mut load = self.load_request(model)?;
        let kv = measured_kv_per_1k_mb(&load.path);
        let chosen = chosen_ctx(self.resolver.server_context_size(), &load.path);
        // The server's window is larger, so the drafter is weighed again.
        let drafter = self
            .resolver
            .resolve(Modality::Llm, model, false)?
            .drafter()
            .filter(|_| self.llm.allows_drafter());
        let (budget, drafter) = plan_drafter(
            self.resolver.budget_mb(),
            load.memory_estimate_mb,
            kv,
            MAX_SERVER_CTX,
            chosen,
            drafter,
        );
        let plan = ctx_plan_measured(budget, load.memory_estimate_mb, MAX_SERVER_CTX, kv);
        load.drafter = drafter;
        load.ctx_limit = plan.ctx_limit;
        load.kv_compact = plan.kv_compact;
        load.ctx_size = chosen.or(Some(plan.ctx_limit));
        Ok(load)
    }

    /// One answer to `messages` (no session, no tools). Returns `(answer, model name)`.
    pub async fn chat(
        &self,
        messages: &[ChatMessage],
        model: Option<&ModelRef>,
        params: &ChatParams,
        progress: &mut dyn Progress,
        cancel: &CancellationToken,
    ) -> Result<(String, String), ModeError> {
        let (answer, name, out) = self
            .answer(messages, model, params, progress, cancel, &mut |_| {})
            .await?;
        if answer.is_empty() {
            // A thinking model can use the whole answer limit before it answers.
            let detail = if out.is_cut() {
                "the answer limit was used up before the answer"
            } else {
                "empty answer"
            };
            return Err(ModeError::new(
                crate::service::job_errors::NO_RESULT,
                detail,
            ));
        }
        Ok((answer, name))
    }

    /// [`Self::chat`] that reports the answer to `on_piece` while it is written:
    /// [`Piece::Thinking`] once when the model starts to reason (the reasoning
    /// itself is left out), then the text. Returns the whole answer too.
    ///
    /// An answer that ran out of room ends with the error `answer_cut` after its
    /// pieces (ADR 0070): the reader keeps the text and can say what happened.
    /// It may fill the whole context window, like a chat on the computer: the reader
    /// sees it being written and can stop it.
    pub async fn chat_stream(
        &self,
        messages: &[ChatMessage],
        model: Option<&ModelRef>,
        params: &ChatParams,
        progress: &mut dyn Progress,
        cancel: &CancellationToken,
        on_piece: &mut (dyn FnMut(Piece<'_>) + Send),
    ) -> Result<(String, String), ModeError> {
        let params = ChatParams {
            whole_window: true,
            ..params.clone()
        };
        let (answer, name, out) = self
            .answer(messages, model, &params, progress, cancel, on_piece)
            .await?;
        for call in calls_at_end(&answer, &out)? {
            on_piece(Piece::ToolCall(call));
        }
        Ok((answer, name))
    }

    /// One answer: its text without the reasoning, the model's name and how it ended.
    async fn answer(
        &self,
        messages: &[ChatMessage],
        model: Option<&ModelRef>,
        params: &ChatParams,
        progress: &mut dyn Progress,
        cancel: &CancellationToken,
        on_piece: &mut (dyn FnMut(Piece<'_>) + Send),
    ) -> Result<(String, String, ChatOutcome), ModeError> {
        let load = self.load_request(model)?;
        // Images need a model that sees (ADR 0054); the phone hides the button otherwise.
        if load.projector.is_none() && messages.iter().any(|m| !m.images.is_empty()) {
            return Err(ModeError::new("no_vision", "the model cannot see images"));
        }
        let mut filter = ThinkFilter::default();
        let mut said_thinking = false;
        // The status and the token count come from two callbacks of one request.
        let progress = Mutex::new(progress);
        let report = |f: &mut dyn FnMut(&mut dyn Progress)| {
            f(&mut **progress.lock().unwrap_or_else(|p| p.into_inner()));
        };
        let out = self
            .llm
            .complete_with(
                &load,
                messages,
                params,
                cancel,
                &mut |s| report(&mut |p| p.status(s)),
                &mut |content, reasoning| {
                    // One event of the engine is one token (ADR 0058).
                    report(&mut |p| p.tokens(1, None, None));
                    let shown = filter.push(content);
                    if !said_thinking
                        && shown.is_empty()
                        && (!reasoning.is_empty() || filter.thinking())
                    {
                        said_thinking = true;
                        on_piece(Piece::Thinking);
                    }
                    if !shown.is_empty() {
                        on_piece(Piece::Text(&shown));
                    }
                },
            )
            .await
            .map_err(|(code, detail)| ModeError::new(code, detail))?;
        let total = out.tokens.and_then(|n| u64::try_from(n).ok());
        report(&mut |p| p.tokens(0, total, out.tokens_per_second));
        let tail = filter.finish();
        if !tail.is_empty() {
            on_piece(Piece::Text(&tail));
        }
        let answer = strip_think(&out.content);
        Ok((answer, load.name, out))
    }
}

impl ModeRunner {
    // --- decisions (ADR 0024) ----------------------------------------------------------

    /// What the decision slot needs to load a decision model.
    pub fn decision_load_request(
        &self,
        model: Option<&ModelRef>,
    ) -> Result<LoadRequest, ModeError> {
        let r = self.resolver.resolve(Modality::Decision, model, false)?;
        let path = r
            .main_file()
            .ok_or_else(|| ModeError::new("no_model", "variant without a model file"))?;
        let plan = ctx_plan_measured(
            self.resolver.budget_mb(),
            r.variant.memory_estimate_mb,
            MAX_TOOLS_CTX,
            measured_kv_per_1k_mb(&path),
        );
        let ctx = plan.ctx_limit.min(DECISION_CTX);
        Ok(LoadRequest {
            model_id: r.model.id.clone(),
            variant_id: r.variant.id.clone(),
            name: r.display_name(),
            path,
            memory_estimate_mb: r.variant.memory_estimate_mb,
            supports_tools: false,
            ctx_size: Some(ctx),
            ctx_limit: ctx,
            kv_compact: plan.kv_compact,
            projector: None,
            drafter: None,
            ngram_table: false,
            min_engine_version: r.model.min_engine_version.clone(),
            moe: r.model.tags.iter().any(|t| t == "moe"),
            // No n-gram table: llama.cpp decides by itself (ADR 0067).
            weights_fit_gpu: true,
        })
    }

    /// Creates a decision job and returns it with its request; run it with
    /// [`JobQueue::run_decision`] in [`Self::decider`].
    pub fn create_decision(
        &self,
        state: &str,
        questions: Vec<Question>,
        model: Option<&ModelRef>,
    ) -> Result<(Job, DecisionRequest), ModeError> {
        decisions::validate(state, &questions)
            .map_err(|e| ModeError::new(error_codes::DECISION_INVALID, e.to_string()))?;
        let req = DecisionRequest {
            load: self.decision_load_request(model)?,
            state: state.to_owned(),
            questions,
        };
        let job = self
            .queue
            .create_decision(&req)
            .map_err(|e| ModeError::new("error", e.to_string()))?;
        Ok((job, req))
    }

    // --- local server (ADR 0025) ---------------------------------------------------------

    /// The chat model loaded and reserved for one proxied request. Agents send
    /// long prompts with tool descriptions, so the server loads with the
    /// largest window that fits (or the one set in the settings).
    pub async fn chat_upstream(
        &self,
        model: Option<&ModelRef>,
        cancel: &CancellationToken,
    ) -> Result<Upstream, ModeError> {
        let load = self.server_load_request(model)?;
        self.llm
            .upstream(&load, cancel, &mut |_| {})
            .await
            .map_err(|(code, detail)| ModeError::new(code, detail))
    }

    /// The decision model loaded in its own slot for one proxied `/v1/systemone`.
    pub async fn decision_upstream(
        &self,
        model: Option<&ModelRef>,
        cancel: &CancellationToken,
    ) -> Result<Upstream, ModeError> {
        let load = self.decision_load_request(model)?;
        self.decider
            .upstream(&load, cancel, &mut |_| {})
            .await
            .map_err(|(code, detail)| ModeError::new(code, detail))
    }

    /// Answers `questions` about `state` as a job and waits for it (pipelines).
    pub async fn decide(
        &self,
        state: &str,
        questions: Vec<Question>,
        model: Option<&ModelRef>,
        progress: &mut dyn Progress,
        cancel: &CancellationToken,
    ) -> Result<(Job, Decision), ModeError> {
        let (job, req) = self.create_decision(state, questions, model)?;
        progress.job(job.id);
        let run = Arc::clone(&self.queue).run_decision(job.id, Arc::clone(&self.decider), req);
        let job = self.wait_job(job.id, run, cancel).await?;
        let decision: Decision = serde_json::from_value(job.outputs.clone())
            .map_err(|e| ModeError::new(error_codes::ENGINE_ERROR, e.to_string()))?;
        Ok((job, decision))
    }
}

/// The client's tools to run after a streamed answer, or why it is not a whole
/// answer: `answer_cut` when it ran out of room (its last tool call is then
/// incomplete, ADR 0070), `no_result` when the model said nothing.
fn calls_at_end<'a>(
    answer: &str,
    out: &'a ChatOutcome,
) -> Result<&'a [crate::llama::ToolCall], ModeError> {
    if out.is_cut() {
        return Err(ModeError::new(
            error_codes::ANSWER_CUT,
            "the context window or the answer limit is full",
        ));
    }
    if answer.is_empty() && out.tool_calls.is_empty() {
        return Err(ModeError::new(
            crate::service::job_errors::NO_RESULT,
            "empty answer",
        ));
    }
    Ok(&out.tool_calls)
}

/// What a streamed answer reports while it is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Piece<'a> {
    /// The model is reasoning before it answers (sent once, without the reasoning itself).
    Thinking,
    /// A piece of the answer.
    Text(&'a str),
    /// The model wants a tool of the client (ADR 0051); sent after the text.
    ToolCall(&'a crate::llama::ToolCall),
}

/// Hides a leading `<think>…</think>` block of a streamed answer and the
/// blank space before the answer, like [`strip_think`] does for a whole one.
/// Most engines send the reasoning separately; this is for those that do not.
#[derive(Debug, Default)]
pub struct ThinkFilter {
    state: ThinkState,
    held: String,
}

#[derive(Debug, Default, PartialEq, Eq)]
enum ThinkState {
    /// Nothing decided yet: the start may still turn out to be `<think>`.
    #[default]
    Start,
    InThink,
    /// After the block: only the blank space before the answer is cut.
    Lead,
    Answer,
}

impl ThinkFilter {
    const OPEN: &'static str = "<think>";
    const CLOSE: &'static str = "</think>";

    /// The part of `piece` (and of what was held back) that belongs to the answer.
    pub fn push(&mut self, piece: &str) -> String {
        self.held.push_str(piece);
        loop {
            match self.state {
                ThinkState::Answer => return std::mem::take(&mut self.held),
                ThinkState::Lead => {
                    let rest = self.held.trim_start().to_owned();
                    self.held.clear();
                    if !rest.is_empty() {
                        self.state = ThinkState::Answer;
                    }
                    return rest;
                }
                ThinkState::Start => {
                    let text = self.held.trim_start();
                    if text.is_empty() || Self::OPEN.starts_with(text) {
                        // Could still become `<think>`: wait for more.
                        return String::new();
                    }
                    if let Some(rest) = text.strip_prefix(Self::OPEN) {
                        self.held = rest.to_owned();
                        self.state = ThinkState::InThink;
                    } else {
                        self.held = text.to_owned();
                        self.state = ThinkState::Answer;
                    }
                }
                ThinkState::InThink => {
                    if let Some(end) = self.held.find(Self::CLOSE) {
                        self.held = self.held[end + Self::CLOSE.len()..].to_owned();
                        self.state = ThinkState::Lead;
                    } else {
                        // Keep only what could be the start of the closing tag.
                        let keep = (1..Self::CLOSE.len())
                            .rev()
                            .find(|&n| {
                                self.held.len() >= n
                                    && self.held.is_char_boundary(self.held.len() - n)
                                    && Self::CLOSE.starts_with(&self.held[self.held.len() - n..])
                            })
                            .unwrap_or(0);
                        let cut = self.held.len() - keep;
                        self.held.drain(..cut);
                        return String::new();
                    }
                }
            }
        }
    }

    /// Inside a `<think>` block now.
    pub fn thinking(&self) -> bool {
        self.state == ThinkState::InThink
    }

    /// What is still held back when the stream ends (a start like `<th` that
    /// never became a tag). An unclosed block stays hidden.
    pub fn finish(&mut self) -> String {
        let held = std::mem::take(&mut self.held);
        match self.state {
            ThinkState::Start => held.trim_start().to_owned(),
            _ => String::new(),
        }
    }
}

/// Drops a leading `<think>…</think>` block some models put in the content.
pub fn strip_think(text: &str) -> String {
    let t = text.trim();
    if let Some(rest) = t.strip_prefix("<think>")
        && let Some(end) = rest.find("</think>")
    {
        return rest[end + "</think>".len()..].trim().to_owned();
    }
    t.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn think_blocks_are_removed() {
        assert_eq!(strip_think("<think>hmm</think>\n Wynik"), "Wynik");
        assert_eq!(strip_think(" Wynik "), "Wynik");
    }

    #[test]
    fn an_answer_that_ran_out_of_room_says_so() {
        let call = crate::llama::ToolCall {
            id: "c1".into(),
            name: "artifact_create".into(),
            arguments: r#"{"title":"Tetris","content":"<!doctype"#.into(),
        };
        let end = |reason: &str, calls: &[crate::llama::ToolCall]| ChatOutcome {
            finish_reason: Some(reason.into()),
            tool_calls: calls.to_vec(),
            ..ChatOutcome::default()
        };
        let code = |answer: &str, out: &ChatOutcome| {
            calls_at_end(answer, out)
                .map(<[_]>::len)
                .map_err(|e| e.code)
        };
        let cut = Err("answer_cut".to_owned());
        // Only reasoning (the reported case), half a text, half a tool call.
        assert_eq!(code("", &end("length", &[])), cut);
        assert_eq!(code("Oto gra", &end("length", &[])), cut);
        assert_eq!(code("", &end("length", std::slice::from_ref(&call))), cut);
        // Whole answers stay as they were.
        assert_eq!(code("Oto gra", &end("stop", &[])), Ok(0));
        assert_eq!(code("", &end("tool_calls", &[call])), Ok(1));
        assert_eq!(code("", &end("stop", &[])), Err("no_result".to_owned()));
    }

    fn filtered(pieces: &[&str]) -> String {
        let mut f = ThinkFilter::default();
        let mut out: String = pieces.iter().map(|p| f.push(p)).collect();
        out.push_str(&f.finish());
        out
    }

    #[test]
    fn streamed_think_blocks_are_hidden() {
        assert_eq!(filtered(&["<think>hmm</think>\n Wynik"]), "Wynik");
        assert_eq!(
            filtered(&["<th", "ink>hm", "m</thi", "nk>", "\n", "Wy", "nik"]),
            "Wynik"
        );
        assert_eq!(filtered(&["  Wy", "nik "]), "Wynik ");
        // Not a tag after all.
        assert_eq!(filtered(&["<th", "e end"]), "<the end");
        assert_eq!(filtered(&["<th"]), "<th");
        // Never closed: nothing to show (the caller reports an empty answer).
        assert_eq!(filtered(&["<think>no end"]), "");
    }

    /// One installed chat model with tools.
    struct OneModel(PathBuf);
    impl ModelResolver for OneModel {
        fn resolve(
            &self,
            modality: Modality,
            _: Option<&ModelRef>,
            _: bool,
        ) -> Result<Resolved, ModeError> {
            let model: Model = serde_json::from_value(serde_json::json!({
                "id": "m", "name": "M", "publisher": "p", "modality": modality,
                "engine": "llama-cpp", "description_pl": "", "description_en": "",
                "languages": [], "features": ["tools"], "tags": [],
                "license": { "name": "MIT", "url": "", "commercial": "yes", "eu_allowed": true, "gated": false },
                "variants": [{
                    "id": "v", "label": "Q4", "files": [], "memory_estimate_mb": 100,
                    "platforms": [], "recommended_backends": []
                }]
            }))
            .unwrap();
            Ok(Resolved {
                variant: model.variants[0].clone(),
                model,
                files: vec![("model".into(), self.0.clone())],
            })
        }
    }

    struct Quiet;
    impl crate::service::EngineEvents for Quiet {}
    impl crate::queue::MediaEvents for Quiet {}

    /// A runner whose chat model is already loaded on a fake engine. The engine
    /// sends the next event of its answer each time `next` is notified; `asked` gets
    /// the bodies of the requests.
    async fn loaded_runner(
        dir: &std::path::Path,
        events: &'static [&'static str],
    ) -> (
        Arc<ModeRunner>,
        Arc<tokio::sync::Notify>,
        Arc<Mutex<Vec<String>>>,
    ) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let next = Arc::new(tokio::sync::Notify::new());
        let go = Arc::clone(&next);
        let asked = Arc::new(Mutex::new(Vec::new()));
        let heard = Arc::clone(&asked);
        tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 65536];
                // The head and the body may come apart.
                let mut request = String::new();
                while !request.ends_with('}') {
                    match socket.read(&mut buf).await {
                        Ok(n) if n > 0 => request.push_str(&String::from_utf8_lossy(&buf[..n])),
                        _ => break,
                    }
                }
                let body = request.split("\r\n\r\n").nth(1).unwrap_or_default();
                heard.lock().unwrap().push(body.to_owned());
                let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
                let _ = socket.write_all(head.as_bytes()).await;
                for e in events {
                    go.notified().await;
                    let _ = socket.write_all(format!("data: {e}\n\n").as_bytes()).await;
                }
            }
        });
        let db = Arc::new(Db::open(&dir.join("app.db")).unwrap());
        let queue = JobQueue::new(
            db.clone(),
            crate::scheduler::Scheduler::new(),
            Arc::new(Quiet),
            dir.to_path_buf(),
            dir.join("logs"),
        );
        let llm = EngineService::new(
            crate::manifest::EngineManifest::llama_cpp(),
            db.clone(),
            reqwest::Client::new(),
            "windows-x64".into(),
            dir.join("engines"),
            &dir.join("logs"),
            Arc::new(Quiet),
        );
        let resolver = Arc::new(OneModel(dir.join("m.gguf")));
        let runner = ModeRunner::new(db, queue, llm, resolver);
        let load = runner.load_request(None).unwrap();
        runner.llm.pretend_loaded(dir, port, &load);
        (runner, next, asked)
    }

    /// Asks like the phone does: the answer runs in its own task, followed by the activity.
    fn ask(
        runner: &Arc<ModeRunner>,
        cancel: &CancellationToken,
    ) -> tokio::task::JoinHandle<Result<(String, String), ModeError>> {
        use crate::activity::{Slot, Source};
        let mut tracked =
            runner
                .activity()
                .track(Slot::Chat, Source::Phone(Some("Pixel".into())), None);
        let (runner, cancel) = (Arc::clone(runner), cancel.clone());
        tokio::spawn(async move {
            let params = ChatParams {
                client_tools: vec![serde_json::json!({ "type": "function" })],
                ..ChatParams::default()
            };
            let question = [ChatMessage::text("user", "hej")];
            runner
                .chat_stream(&question, None, &params, &mut tracked, &cancel, &mut |_| {})
                .await
        })
    }

    /// Waits until the requests in flight are in `phases` (with their tokens), by age.
    async fn until(runner: &ModeRunner, phases: &[(crate::activity::Phase, u64)]) {
        let now = || {
            let mut live: Vec<_> = runner.activity().snapshot().live.into_iter().collect();
            live.sort_by_key(|(id, _)| *id);
            live.iter()
                .map(|(_, l)| (l.phase, l.tokens))
                .collect::<Vec<_>>()
        };
        for _ in 0..1000 {
            if now() == phases {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        panic!("expected {phases:?}, got {:?}", now());
    }

    #[tokio::test]
    async fn a_phone_answer_is_followed_to_its_end() {
        use crate::activity::{Phase, Slot};
        let dir = tempfile::tempdir().unwrap();
        let (runner, next, _) = loaded_runner(
            dir.path(),
            &[
                r#"{"choices":[{"delta":{"reasoning_content":"hmm"}}]}"#,
                r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"web_fetch","arguments":"{}"}}]}}]}"#,
                r#"{"choices":[{"delta":{},"finish_reason":"tool_calls"}],"timings":{"predicted_n":7,"predicted_per_second":41.5}}"#,
                "[DONE]",
            ],
        )
        .await;
        let cancel = CancellationToken::new();

        // A program holds the model: the phone waits for its turn.
        let program = runner.chat_upstream(None, &cancel).await.unwrap();
        let answer = ask(&runner, &cancel);
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        until(&runner, &[(Phase::Waiting, 0)]).await;
        drop(program);
        until(&runner, &[(Phase::Prompt, 0)]).await;
        // Reasoning and a tool call are writing too, though the phone gets no text.
        next.notify_one();
        until(&runner, &[(Phase::Generating, 1)]).await;
        next.notify_one();
        until(&runner, &[(Phase::Generating, 2)]).await;
        next.notify_one();
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        next.notify_one();
        answer.await.unwrap().unwrap();
        let now = runner.activity().snapshot();
        assert!(now.live.is_empty());
        let last = now.last[&Slot::Chat];
        assert_eq!(
            (last.tokens, last.tps),
            (7, Some(41.5)),
            "the engine's count"
        );
    }

    /// A long answer to the phone stopped at 16k tokens in a window of 32k (ADR 0070).
    #[tokio::test]
    async fn a_phone_answer_may_fill_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let (runner, next, asked) = loaded_runner(
            dir.path(),
            &[
                r#"{"choices":[{"delta":{"content":"Cześć"},"finish_reason":"stop"}]}"#,
                "[DONE]",
            ],
        )
        .await;
        let question = [ChatMessage::text("user", "hej")];
        let cancel = CancellationToken::new();
        let limit = |i: usize| {
            let body: serde_json::Value = serde_json::from_str(&asked.lock().unwrap()[i]).unwrap();
            body.get("max_tokens").and_then(|v| v.as_u64())
        };
        let go = |next: Arc<tokio::sync::Notify>| {
            tokio::spawn(async move {
                loop {
                    next.notify_one();
                    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                }
            })
        };
        let events = go(next);
        let free = ChatParams::default();
        runner
            .chat_stream(&question, None, &free, &mut (), &cancel, &mut |_| {})
            .await
            .unwrap();
        assert_eq!(limit(0), None, "only the window ends it");
        // A limit set by the user still counts.
        let set = ChatParams {
            max_tokens: Some(300),
            ..ChatParams::default()
        };
        runner
            .chat_stream(&question, None, &set, &mut (), &cancel, &mut |_| {})
            .await
            .unwrap();
        assert_eq!(limit(1), Some(300));
        // An answer in one piece (automations) keeps its own limit.
        runner
            .chat(&question, None, &free, &mut (), &cancel)
            .await
            .unwrap();
        assert!(limit(2).is_some());
        events.abort();
    }

    /// The chat on this computer is on the same list, one entry per question to
    /// the model: a tool round starts a new one.
    #[tokio::test]
    async fn the_desktop_chat_is_followed_too() {
        use crate::activity::{Phase, Slot, Source};
        use lokalsi_core::chats::{Chats, Role};
        let dir = tempfile::tempdir().unwrap();
        let (runner, next, _) = loaded_runner(
            dir.path(),
            &[
                r#"{"choices":[{"delta":{"content":"Cze"}}]}"#,
                r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"nope","arguments":"{}"}}]}}]}"#,
                "[DONE]",
            ],
        )
        .await;
        let chats = Chats::new(&runner.db);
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
        let mut load = runner.load_request(None).unwrap();
        load.ctx_size = Some(load.context(&[]));
        let params = ChatParams {
            builtin: crate::builtin::BuiltinTools {
                artifacts: true,
                ..Default::default()
            },
            ..ChatParams::default()
        };

        // A program holds the model: the chat waits for its turn.
        let program = runner
            .chat_upstream(None, &CancellationToken::new())
            .await
            .unwrap();
        let chat = tokio::spawn(Arc::clone(&runner.llm).run_chat(reply.id, load, params));
        until(&runner, &[(Phase::Waiting, 0)]).await;
        let now = runner.activity().snapshot();
        let live = now.live.values().next().unwrap();
        assert_eq!(live.source, Source::Desktop);
        assert_eq!(live.model.as_deref(), Some("m:v"));
        drop(program);
        until(&runner, &[(Phase::Prompt, 0)]).await;
        next.notify_one();
        until(&runner, &[(Phase::Generating, 1)]).await;
        next.notify_one();
        until(&runner, &[(Phase::Generating, 2)]).await;
        // The tool's result goes back to the model: it reads again.
        next.notify_one();
        until(&runner, &[(Phase::Prompt, 0)]).await;
        assert_eq!(runner.activity().snapshot().last[&Slot::Chat].tokens, 2);

        // The user stops the answer.
        assert!(runner.llm.cancel_job(reply.id));
        chat.await.unwrap();
        until(&runner, &[]).await;
    }

    #[tokio::test]
    async fn a_stopped_phone_answer_leaves_nothing_behind() {
        use crate::activity::Phase;
        let dir = tempfile::tempdir().unwrap();
        let (runner, next, _) = loaded_runner(
            dir.path(),
            &[r#"{"choices":[{"delta":{"content":"Cze"}}]}"#, "[DONE]"],
        )
        .await;
        // One writes, one waits behind it; the phone stops both.
        let cancel = CancellationToken::new();
        let writing = ask(&runner, &cancel);
        until(&runner, &[(Phase::Prompt, 0)]).await;
        next.notify_one();
        until(&runner, &[(Phase::Generating, 1)]).await;
        let waiting = ask(&runner, &cancel);
        until(&runner, &[(Phase::Generating, 1), (Phase::Waiting, 0)]).await;
        cancel.cancel();
        for stopped in [writing, waiting] {
            assert_eq!(stopped.await.unwrap().unwrap_err().code, "interrupted");
        }
        until(&runner, &[]).await;
    }

    #[tokio::test]
    async fn a_failed_phone_answer_leaves_nothing_behind() {
        use crate::activity::Phase;
        let dir = tempfile::tempdir().unwrap();
        // The engine writes one word and dies.
        let (runner, next, _) = loaded_runner(
            dir.path(),
            &[r#"{"choices":[{"delta":{"content":"Cze"}}]}"#],
        )
        .await;
        let failing = ask(&runner, &CancellationToken::new());
        until(&runner, &[(Phase::Prompt, 0)]).await;
        next.notify_one();
        assert_eq!(failing.await.unwrap().unwrap_err().code, "engine_error");
        until(&runner, &[]).await;
    }

    #[test]
    fn job_errors_keep_their_code() {
        let mut job = Job {
            id: 1,
            kind: lokalsi_core::jobs::JobKind::Stt,
            status: JobStatus::Failed,
            progress: None,
            model_id: None,
            variant_id: None,
            model_name: String::new(),
            engine: String::new(),
            params: serde_json::Value::Null,
            inputs: serde_json::Value::Null,
            outputs: serde_json::Value::Null,
            text: String::new(),
            error: Some("out_of_memory: CUDA error".into()),
            created_at: 0,
            started_at: None,
            finished_at: None,
            duration_ms: None,
        };
        assert_eq!(ModeError::from_job(&job).code, "out_of_memory");
        job.status = JobStatus::Cancelled;
        assert_eq!(ModeError::from_job(&job).code, "interrupted");
    }
}
