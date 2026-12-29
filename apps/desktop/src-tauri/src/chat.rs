//! IPC for M2: engines (V5), chat sessions and chat jobs (Workshop, Chat mode).

use std::path::PathBuf;
use std::sync::Arc;

use lokalsi_core::catalog::Modality;
use lokalsi_core::chat_images::ImageStore;
use lokalsi_core::chats::{Chats, Message, MessageStatus, Role, Session, title_from};
use lokalsi_core::external::is_external;
use lokalsi_core::library::Library;
use lokalsi_core::model_params::{ModelParams, ModelParamsError, ModelSettings, Preset};
use lokalsi_engines::llama::{self, ChatParams};
use lokalsi_engines::service::{EngineService, EngineStatus, LoadRequest};
use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use crate::AppState;
use crate::models::CmdError;

type Res<T> = Result<T, CmdError>;

fn db_err(e: impl std::fmt::Display) -> CmdError {
    CmdError::new("error", e.to_string())
}

/// Engines directory: `<data_dir>/engines`, or the app home before a data folder is chosen.
pub fn engines_dir(state: &AppState) -> PathBuf {
    state
        .settings()
        .data_dir
        .clone()
        .unwrap_or_else(|| state.home.clone())
        .join("engines")
}

fn llm(state: &AppState) -> Arc<EngineService> {
    Arc::clone(&state.llm)
}

/// The engine `id` (default: llama.cpp); the edition's own engines are handled by its extension.
fn engine(state: &AppState, id: Option<&str>) -> Res<Arc<EngineService>> {
    let id = id.unwrap_or("llama-cpp");
    if id == "llama-cpp" {
        return Ok(llm(state));
    }
    Err(CmdError::new("not_found", id.to_owned()))
}

// --- engines -----------------------------------------------------------------------

#[tauri::command]
pub fn get_engines(state: State<'_, AppState>) -> Vec<EngineStatus> {
    tracing::trace!(command = "get_engines");
    let profile = state.hardware();
    let mut list = vec![state.llm.status(profile.as_ref())];
    list.extend(state.ext.engine_statuses(profile.as_ref()));
    list
}

/// "Napraw środowisko" (Expert): rebuilds a Python environment from scratch.
#[tauri::command]
pub fn repair_engine(engine_id: String, app: AppHandle) -> Res<()> {
    tracing::debug!(command = "repair_engine", %engine_id);
    let state = app.state::<AppState>();
    if state
        .ext
        .install_engine(&engine_id, None, engines_dir(&state), None, true)
    {
        Ok(())
    } else {
        Err(CmdError::new("not_found", engine_id))
    }
}

/// Starts the installation in the background; progress arrives as `engines://changed`.
#[tauri::command]
pub fn install_engine(
    engine_id: Option<String>,
    build_id: Option<String>,
    app: AppHandle,
) -> Res<()> {
    tracing::debug!(command = "install_engine", ?engine_id, ?build_id);
    let state = app.state::<AppState>();
    let profile = state.hardware();
    if let Some(id) = engine_id.as_deref()
        && state.ext.install_engine(
            id,
            build_id.clone(),
            engines_dir(&state),
            profile.clone(),
            false,
        )
    {
        return Ok(());
    }
    let service = engine(&state, engine_id.as_deref())?;
    service.set_engines_dir(engines_dir(&state));
    tauri::async_runtime::spawn(async move {
        if let Err(e) = service.install(build_id.as_deref(), profile.as_ref()).await {
            tracing::warn!(error = %e, "engine install did not complete");
        }
    });
    Ok(())
}

#[tauri::command]
pub fn cancel_engine_install(engine_id: Option<String>, state: State<'_, AppState>) -> Res<()> {
    tracing::debug!(command = "cancel_engine_install", ?engine_id);
    if let Some(id) = engine_id.as_deref()
        && state.ext.cancel_engine_install(id)
    {
        return Ok(());
    }
    engine(&state, engine_id.as_deref())?.cancel_install();
    Ok(())
}

#[tauri::command]
pub async fn uninstall_engine(engine_id: Option<String>, state: State<'_, AppState>) -> Res<()> {
    tracing::debug!(command = "uninstall_engine", ?engine_id);
    if let Some(id) = engine_id.as_deref()
        && let Some(work) = state.ext.uninstall_engine(id)
    {
        return work.await.map_err(db_err);
    }
    engine(&state, engine_id.as_deref())?
        .uninstall()
        .await
        .map_err(db_err)
}

/// Unloads the model ("Zwolnij" in the memory meter).
#[tauri::command]
pub async fn stop_engine(state: State<'_, AppState>) -> Res<()> {
    tracing::debug!(command = "stop_engine");
    llm(&state).stop_server().await;
    Ok(())
}

#[tauri::command]
pub async fn restart_engine(engine_id: Option<String>, state: State<'_, AppState>) -> Res<()> {
    tracing::debug!(command = "restart_engine", ?engine_id);
    if let Some(id) = engine_id.as_deref()
        && let Some(work) = state.ext.restart_engine(id)
    {
        return work
            .await
            .map_err(|(code, detail)| CmdError::new(code, detail));
    }
    engine(&state, engine_id.as_deref())?
        .restart()
        .await
        .map_err(|(code, detail)| CmdError::new(code, detail))
}

#[tauri::command]
pub fn get_engine_log(
    engine_id: Option<String>,
    lines: usize,
    state: State<'_, AppState>,
) -> Res<String> {
    tracing::trace!(command = "get_engine_log", ?engine_id, lines);
    let path = match engine_id
        .as_deref()
        .and_then(|id| state.ext.engine_log_path(id))
    {
        Some(path) => path,
        None => engine(&state, engine_id.as_deref())?.status(None).log_path,
    };
    Ok(lokalsi_core::redact::redact(&llama::log_tail(
        &path,
        lines.clamp(1, 2000),
    )))
}

// --- sessions --------------------------------------------------------------------------

#[tauri::command]
pub fn list_sessions(query: Option<String>, state: State<'_, AppState>) -> Res<Vec<Session>> {
    tracing::trace!(command = "list_sessions");
    Chats::new(&state.db)
        .list_sessions(query.as_deref())
        .map_err(db_err)
}

#[tauri::command]
pub fn get_messages(session_id: i64, state: State<'_, AppState>) -> Res<Vec<Message>> {
    tracing::trace!(command = "get_messages", session_id);
    Chats::new(&state.db).messages(session_id).map_err(db_err)
}

#[tauri::command]
pub fn rename_session(id: i64, title: String, state: State<'_, AppState>) -> Res<()> {
    tracing::debug!(command = "rename_session", id);
    Chats::new(&state.db)
        .rename_session(id, &title)
        .map_err(db_err)
}

#[tauri::command]
pub fn pin_session(id: i64, pinned: bool, state: State<'_, AppState>) -> Res<()> {
    tracing::debug!(command = "pin_session", id, pinned);
    Chats::new(&state.db)
        .pin_session(id, pinned)
        .map_err(db_err)
}

#[tauri::command]
pub fn delete_session(id: i64, state: State<'_, AppState>) -> Res<()> {
    tracing::debug!(command = "delete_session", id);
    let chats = Chats::new(&state.db);
    chats.delete_session(id).map_err(db_err)?;
    // Images no other chat uses go with it (ADR 0054).
    match chats.used_images() {
        Ok(used) => {
            ImageStore::new(&state.home).remove_unused(&used);
        }
        Err(e) => tracing::warn!(error = %e, "cannot list chat images in use"),
    }
    Ok(())
}

/// An image of a chat message as a `data:` URI (ADR 0054).
#[tauri::command]
pub fn get_chat_image(file: String, state: State<'_, AppState>) -> Res<String> {
    ImageStore::new(&state.home)
        .data_uri(&file)
        .map_err(|e| CmdError::new(e.code(), e.to_string()))
}

// --- chat ------------------------------------------------------------------------------------

/// Chooses the model for a chat: the requested one, the default chat model,
/// or the first installed chat model.
///
/// Another program may have removed its model a moment ago (ADR 0069): then the
/// folders are checked again before giving up.
fn resolve_model(state: &AppState, requested: Option<(String, String)>) -> Res<LoadRequest> {
    let found = find_model(state, requested.clone());
    let gone = |m: &LoadRequest| crate::external::refresh_if_gone(state, &m.model_id, &m.path);
    let found = match found {
        Ok(m) if gone(&m) => find_model(state, requested.clone()),
        other => other,
    };
    found.map_err(|e| match requested {
        // Still there, but not a file Lubito can run (any more).
        Some((id, _)) if is_external(&id) && e.code() == "model_not_installed" => {
            CmdError::new("model_unsupported", e.message())
        }
        Some((id, _)) if is_external(&id) => CmdError::new("external_missing", e.message()),
        _ => e,
    })
}

fn find_model(state: &AppState, requested: Option<(String, String)>) -> Res<LoadRequest> {
    let lib = Library::new(&state.catalog, &state.db);
    let defaults = state.db.default_models().map_err(db_err)?;
    let installed = state.db.installed_files().map_err(db_err)?;
    // Installed: every file except an optional projector or drafter (ADR 0054, 0074).
    let is_installed = |m: &lokalsi_core::catalog::Model, v: &lokalsi_core::catalog::Variant| {
        v.files.iter().filter(|f| !f.is_optional()).all(|f| {
            installed
                .iter()
                .any(|i| i.model_id == m.id && i.variant_id == v.id && i.file_path == f.path)
        })
    };
    let models = lib.all_models().unwrap_or_default();
    let (model_id, variant_id) = match requested {
        Some(m) => m,
        // The default only while it is installed, as the chat page picks it.
        None => defaults
            .into_iter()
            .find(|(modality, m, v)| {
                modality == Modality::Llm.as_str()
                    && models.iter().any(|(model, _)| {
                        &model.id == m
                            && model.variant(v).is_some_and(|var| is_installed(model, var))
                    })
            })
            .map(|(_, m, v)| (m, v))
            .or_else(|| {
                models.iter().find_map(|(m, _)| {
                    (m.modality == Modality::Llm).then_some(())?;
                    m.variants
                        .iter()
                        .find(|v| is_installed(m, v))
                        .map(|v| (m.id.clone(), v.id.clone()))
                })
            })
            .ok_or_else(|| CmdError::new("no_model", "no chat model installed"))?,
    };
    let (model, _) = lib
        .find(&model_id)
        .map_err(|_| CmdError::new("no_model", model_id.clone()))?;
    if model.modality != Modality::Llm {
        return Err(CmdError::new("no_model", "not a chat model"));
    }
    let variant = model
        .variant(&variant_id)
        .ok_or_else(|| CmdError::new("no_model", variant_id.clone()))?;
    let file = variant
        .files
        .iter()
        .find(|f| f.role.as_deref().is_none_or(|r| r == "model"))
        .ok_or_else(|| CmdError::new("no_model", "variant without a model file"))?;
    let local = installed
        .iter()
        .find(|i| i.model_id == model.id && i.variant_id == variant.id && i.file_path == file.path)
        .ok_or_else(|| {
            CmdError::new(
                "model_not_installed",
                format!("{} {}", model.name, variant.label),
            )
        })?;
    // Read separately: the settings guard must be dropped before `budget_of`
    // locks the settings again (a temporary in the struct literal would deadlock).
    let ctx_size = state.settings().context_size;
    let budget_mb = crate::models::budget_of(state).map(|b| b.main_mb);
    // Automatic windows grow only as far as free GPU memory allows; tight
    // cards get the compact KV cache (ADR 0021).
    let path = PathBuf::from(&local.local_path);
    let local_file = |f: &lokalsi_core::catalog::ModelFile| {
        installed
            .iter()
            .find(|i| i.model_id == model.id && i.variant_id == variant.id && i.file_path == f.path)
            .map(|i| PathBuf::from(&i.local_path))
    };
    let kv_per_1k = lokalsi_engines::service::measured_kv_per_1k_mb(&path);
    let ctx_size = lokalsi_engines::service::chosen_ctx(ctx_size, &path);
    // The model's own drafter, when there is room for it (ADR 0074).
    let drafter = variant.files.iter().find(|f| f.is_drafter());
    let drafter = drafter.filter(|_| state.llm.allows_drafter());
    let (ctx_budget_mb, drafter) = lokalsi_engines::service::plan_drafter(
        budget_mb,
        variant.memory_estimate_mb,
        kv_per_1k,
        lokalsi_engines::service::MAX_TOOLS_CTX,
        ctx_size,
        drafter.and_then(local_file),
    );
    let plan = lokalsi_engines::service::ctx_plan_measured(
        ctx_budget_mb,
        variant.memory_estimate_mb,
        lokalsi_engines::service::MAX_TOOLS_CTX,
        kv_per_1k,
    );
    // Whether a MoE model with an n-gram table keeps its experts on the card (ADR 0067).
    let weights_fit_gpu =
        lokalsi_engines::service::weights_fit(budget_mb, variant.memory_estimate_mb, kv_per_1k);
    // A model that can see loads its projector when it is downloaded (ADR 0054).
    let projector = model
        .features
        .iter()
        .any(|f| f == "vision")
        .then(|| variant.files.iter().find(|f| f.is_projector()))
        .flatten()
        .and_then(local_file);
    Ok(LoadRequest {
        model_id: model.id.clone(),
        variant_id: variant.id.clone(),
        name: format!("{} {}", model.name, variant.label),
        path,
        memory_estimate_mb: variant.memory_estimate_mb,
        supports_tools: model.features.iter().any(|f| f == "tools"),
        ctx_size,
        ctx_limit: plan.ctx_limit,
        kv_compact: plan.kv_compact,
        projector,
        drafter,
        // Its second shard must be installed too: llama.cpp loads it next to the first.
        ngram_table: variant.ngram_table().is_some_and(|t| {
            installed.iter().any(|i| {
                i.model_id == model.id && i.variant_id == variant.id && i.file_path == t.path
            })
        }),
        min_engine_version: model.min_engine_version.clone(),
        moe: model.tags.iter().any(|t| t == "moe"),
        weights_fit_gpu,
    })
}

#[derive(Debug, Serialize)]
pub struct ChatSent {
    session: Session,
    user: Message,
    assistant: Message,
}

/// Tools of the chat that depend on the edition and the installed models (ADR 0071).
#[derive(Debug, Serialize)]
pub struct ChatToolsReady {
    /// The model can make pictures: the picture button shows.
    image: bool,
}

#[tauri::command]
pub fn get_chat_tools(state: State<'_, AppState>) -> ChatToolsReady {
    ChatToolsReady {
        image: state.llm.image_ready(),
    }
}

/// Saves the user's message, creates the assistant message (the job) and
/// starts generation in the background; output arrives as `chat://delta`.
#[tauri::command]
pub fn chat_send(
    session_id: Option<i64>,
    text: String,
    model_id: Option<String>,
    variant_id: Option<String>,
    tools: Option<lokalsi_engines::builtin::BuiltinTools>,
    images: Option<Vec<String>>,
    state: State<'_, AppState>,
) -> Res<ChatSent> {
    let text = text.trim().to_owned();
    let images = images.unwrap_or_default();
    tracing::debug!(
        command = "chat_send",
        ?session_id,
        chars = text.chars().count(),
        images = images.len(),
        ?model_id
    );
    // An image alone comes with the UI's "Describe this image." as the text.
    if text.is_empty() {
        return Err(CmdError::new("empty", "empty message"));
    }
    if state.llm.installed().ok().flatten().is_none() {
        return Err(CmdError::new(
            "engine_missing",
            "llama.cpp is not installed",
        ));
    }
    let model = resolve_model(&state, model_id.zip(variant_id))?;
    if !images.is_empty() && model.projector.is_none() {
        return Err(CmdError::new("no_vision", "the model cannot see images"));
    }
    let store = ImageStore::new(&state.home);
    let saved = store
        .save_all(&images)
        .map_err(|e| CmdError::new(e.code(), e.to_string()))?;
    let chats = Chats::new(&state.db);
    let session = match session_id {
        Some(id) => chats
            .session(id)
            .map_err(db_err)?
            .ok_or_else(|| CmdError::new("not_found", "session"))?,
        None => chats.create_session(&title_from(&text)).map_err(db_err)?,
    };
    let mut user = chats
        .add_message(session.id, Role::User, &text, None, MessageStatus::Done)
        .map_err(db_err)?;
    if !saved.is_empty() {
        chats.save_images(user.id, &saved).map_err(db_err)?;
        user.images = saved;
    }
    let assistant = chats
        .add_message(
            session.id,
            Role::Assistant,
            "",
            Some((&model.model_id, &model.variant_id)),
            MessageStatus::Queued,
        )
        .map_err(db_err)?;
    let service = llm(&state);
    let id = assistant.id;
    // Built-in tools (ADR 0051): documents unless turned off, the web with the globe on.
    let params = ChatParams {
        builtin: tools.unwrap_or(lokalsi_engines::builtin::BuiltinTools {
            artifacts: true,
            ..Default::default()
        }),
        made_images_dir: Some(store.dir().to_path_buf()),
        images_dir: model.projector.is_some().then(|| store.dir().to_path_buf()),
        ..ChatParams::default()
    };
    tauri::async_runtime::spawn(async move { service.run_chat(id, model, params).await });
    let session = chats
        .session(session.id)
        .map_err(db_err)?
        .unwrap_or(session);
    Ok(ChatSent {
        session,
        user,
        assistant,
    })
}

/// Inspector defaults of a chat model variant (ADR 0036); Auto when none are saved.
#[tauri::command]
pub fn get_model_params(
    model_id: String,
    variant_id: String,
    state: State<'_, AppState>,
) -> Res<ModelParams> {
    tracing::debug!(command = "get_model_params", %model_id, %variant_id);
    ModelSettings::new(&state.db)
        .get(&model_id, &variant_id)
        .map_err(db_err)
}

/// Saves the Inspector defaults of a chat model variant; all Auto clears them.
#[tauri::command]
pub fn set_model_params(
    model_id: String,
    variant_id: String,
    params: ModelParams,
    state: State<'_, AppState>,
) -> Res<ModelParams> {
    // The values themselves are logged by `ModelSettings::set` without the prompt's text.
    tracing::debug!(command = "set_model_params", %model_id, %variant_id);
    let store = ModelSettings::new(&state.db);
    store
        .set(&model_id, &variant_id, &params)
        .map_err(params_err)?;
    store.get(&model_id, &variant_id).map_err(db_err)
}

fn params_err(e: ModelParamsError) -> CmdError {
    match e {
        ModelParamsError::OutOfRange(_) => CmdError::new("invalid_params", e.to_string()),
        ModelParamsError::PresetName => CmdError::new("preset_name", e.to_string()),
        ModelParamsError::PresetMissing => CmdError::new("not_found", e.to_string()),
        ModelParamsError::Db(e) => db_err(e),
    }
}

// --- presets (ADR 0044) ------------------------------------------------------------------------

#[tauri::command]
pub fn list_param_presets(state: State<'_, AppState>) -> Res<Vec<Preset>> {
    tracing::debug!(command = "list_param_presets");
    ModelSettings::new(&state.db).presets().map_err(db_err)
}

#[tauri::command]
pub fn create_param_preset(
    name: String,
    params: ModelParams,
    state: State<'_, AppState>,
) -> Res<Preset> {
    tracing::debug!(command = "create_param_preset");
    ModelSettings::new(&state.db)
        .create_preset(&name, &params)
        .map_err(params_err)
}

#[tauri::command]
pub fn update_param_preset(id: i64, params: ModelParams, state: State<'_, AppState>) -> Res<()> {
    tracing::debug!(command = "update_param_preset", id);
    ModelSettings::new(&state.db)
        .update_preset(id, &params)
        .map_err(params_err)
}

#[tauri::command]
pub fn rename_param_preset(id: i64, name: String, state: State<'_, AppState>) -> Res<()> {
    tracing::debug!(command = "rename_param_preset", id);
    ModelSettings::new(&state.db)
        .rename_preset(id, &name)
        .map_err(params_err)
}

#[tauri::command]
pub fn delete_param_preset(id: i64, state: State<'_, AppState>) -> Res<()> {
    tracing::debug!(command = "delete_param_preset", id);
    ModelSettings::new(&state.db)
        .delete_preset(id)
        .map_err(db_err)
}

// --- conversation notes (ADR 0044) ---------------------------------------------------------------

/// Longest conversation note accepted (characters).
const NOTES_MAX: usize = 100_000;

#[tauri::command]
pub fn get_session_notes(session_id: i64, state: State<'_, AppState>) -> Res<String> {
    tracing::debug!(command = "get_session_notes", session_id);
    Chats::new(&state.db)
        .notes(session_id)
        .map_err(db_err)?
        .ok_or_else(|| CmdError::new("not_found", "session"))
}

#[tauri::command]
pub fn set_session_notes(session_id: i64, notes: String, state: State<'_, AppState>) -> Res<()> {
    tracing::debug!(
        command = "set_session_notes",
        session_id,
        chars = notes.chars().count()
    );
    if notes.chars().count() > NOTES_MAX {
        return Err(CmdError::new("invalid_params", "notes too long"));
    }
    if !Chats::new(&state.db)
        .set_notes(session_id, &notes)
        .map_err(db_err)?
    {
        return Err(CmdError::new("not_found", "session"));
    }
    Ok(())
}

// --- draft models (ADR 0044) -------------------------------------------------------------------

/// An installed chat model that can draft for another one.
#[derive(Debug, Serialize)]
pub struct DraftCandidate {
    model_id: String,
    variant_id: String,
    name: String,
    memory_estimate_mb: u64,
}

/// Installed chat models with the same vocabulary as `model_id`/`variant_id`
/// and a smaller memory estimate, smallest first: the draft models offered
/// for speculative decoding.
#[tauri::command]
pub fn list_draft_models(
    model_id: String,
    variant_id: String,
    state: State<'_, AppState>,
) -> Res<Vec<DraftCandidate>> {
    let main = resolve_model(&state, Some((model_id.clone(), variant_id.clone())))?;
    let signature = |path: &std::path::Path| {
        lokalsi_core::gguf::tokenizer_signature(path)
            .inspect_err(
                |e| tracing::debug!(error = %e, path = %path.display(), "cannot read tokenizer"),
            )
            .ok()
            .flatten()
    };
    let Some(vocab) = signature(&main.path) else {
        tracing::debug!(command = "list_draft_models", model = %model_id, "main model has no tokenizer metadata");
        return Ok(Vec::new());
    };
    let lib = Library::new(&state.catalog, &state.db);
    let models = lib.all_models().map_err(db_err)?;
    let mut out = Vec::new();
    // Other programs' models are left out: reading dozens of vocabularies takes long.
    let own = |m: &lokalsi_core::catalog::Model| m.modality == Modality::Llm && !is_external(&m.id);
    for (model, _) in models.iter().filter(|(m, _)| own(m)) {
        for variant in &model.variants {
            if (model.id == model_id && variant.id == variant_id)
                || variant.memory_estimate_mb >= main.memory_estimate_mb
            {
                continue;
            }
            // Not installed (or not a chat model file): not offered.
            let Ok(candidate) = resolve_model(&state, Some((model.id.clone(), variant.id.clone())))
            else {
                continue;
            };
            if signature(&candidate.path).as_ref() == Some(&vocab) {
                out.push(DraftCandidate {
                    model_id: candidate.model_id,
                    variant_id: candidate.variant_id,
                    name: candidate.name,
                    memory_estimate_mb: candidate.memory_estimate_mb,
                });
            }
        }
    }
    out.sort_by_key(|c| c.memory_estimate_mb);
    tracing::debug!(command = "list_draft_models", model = %model_id, found = out.len());
    Ok(out)
}

/// Number of layers of an installed chat model (GGUF `block_count`), the top
/// of the GPU offload slider (ADR 0036); `None` when the file does not say.
#[tauri::command]
pub fn get_model_layers(
    model_id: String,
    variant_id: String,
    state: State<'_, AppState>,
) -> Res<Option<u32>> {
    let model = resolve_model(&state, Some((model_id, variant_id)))?;
    let layers = lokalsi_core::gguf::block_count(&model.path)
        .inspect_err(
            |e| tracing::warn!(error = %e, path = %model.path.display(), "cannot read layer count"),
        )
        .ok()
        .flatten();
    tracing::debug!(command = "get_model_layers", model = %model.model_id, ?layers);
    Ok(layers)
}

#[tauri::command]
pub fn chat_cancel(message_id: i64, state: State<'_, AppState>) -> bool {
    tracing::debug!(command = "chat_cancel", message_id);
    state.llm.cancel_job(message_id)
}

/// Installs the chat engine in the background when it is missing
/// (plug and play, PRD §15). Safe to call often: it returns at once when the
/// engine is installed and waits for an installation already running.
pub fn ensure_chat_engine(app: &AppHandle) {
    let state = app.state::<AppState>();
    if state.llm.installed().ok().flatten().is_some() {
        return;
    }
    let service = llm(&state);
    service.set_engines_dir(engines_dir(&state));
    tauri::async_runtime::spawn(async move {
        if let Err(e) = service.ensure_installed().await {
            tracing::warn!(error = %e, "automatic engine installation failed");
        }
    });
}

/// Installs the engine for `modality` in the background when a model of that
/// kind is present (PRD §15). Chat and decision models use llama.cpp; the
/// edition's extension handles the other kinds.
pub fn ensure_engine_for(app: &AppHandle, modality: Modality) {
    match modality {
        Modality::Llm | Modality::Decision => ensure_chat_engine(app),
        other => app.state::<AppState>().ext.ensure_engine_for(app, other),
    }
}

/// True when there is a chat model to run. A model of another program counts
/// only after the first-run wizard, where the user picks what to download (ADR 0069).
pub fn needs_chat_engine(state: &AppState) -> bool {
    resolve_model(state, None)
        .is_ok_and(|m| state.settings().onboarded || !is_external(&m.model_id))
}

/// Used by the first-run wizard: prepare the chat engine together with the models.
#[tauri::command]
pub fn ensure_engines(app: AppHandle) {
    tracing::debug!(command = "ensure_engines");
    ensure_chat_engine(&app);
}

/// Download of an artifact (ADR 0051): the text goes where the user picks in the save
/// dialog. `false` when the dialog was closed.
#[tauri::command]
pub async fn save_text(file_name: String, content: String, app: AppHandle) -> Res<bool> {
    use tauri_plugin_dialog::DialogExt as _;
    let name: String = file_name
        .chars()
        .filter(|c| {
            !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') && !c.is_control()
        })
        .take(120)
        .collect();
    let dialog = app.dialog().file().set_file_name(name.trim());
    let picked = tauri::async_runtime::spawn_blocking(move || dialog.blocking_save_file())
        .await
        .map_err(db_err)?;
    let Some(path) = picked.and_then(|p| p.into_path().ok()) else {
        tracing::debug!("artifact save cancelled");
        return Ok(false);
    };
    tokio::fs::write(&path, content.as_bytes())
        .await
        .map_err(|e| CmdError::new("save_failed", e.to_string()))?;
    tracing::info!(bytes = content.len(), "artifact saved");
    Ok(true)
}
