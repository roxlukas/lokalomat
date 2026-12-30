//! IPC for the "Agenci" tab of the Serwer view (PRD §15 point 11, ADR 0026).
//! Logic lives in `lokalsi_agents`; this layer adds what only the app knows:
//! the server address, the agent's key and the chosen model.

use std::path::PathBuf;
use std::sync::Arc;

use lokalsi_agents::catalog::AgentManifest;
use lokalsi_agents::service::{AgentStatus, StartRequest};
use lokalsi_core::api_keys::ApiKeys;
use lokalsi_core::catalog::ModelRef;
use lokalsi_core::{secrets, settings};
use serde::Serialize;
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

use super::StudioAccess;
use crate::AppState;
use crate::models::CmdError;

type Res<T> = Result<T, CmdError>;

#[derive(Debug, Serialize)]
pub struct AgentView {
    #[serde(flatten)]
    manifest: AgentManifest,
    status: AgentStatus,
}

fn err(e: lokalsi_agents::service::AgentError) -> CmdError {
    CmdError::new(e.code(), e.to_string())
}

#[tauri::command]
pub fn list_agents(state: State<'_, AppState>) -> Vec<AgentView> {
    tracing::trace!(command = "list_agents");
    state
        .studio()
        .agents
        .catalog()
        .agents
        .iter()
        .filter_map(|m| {
            state.studio().agents.status(&m.id).map(|status| AgentView {
                manifest: m.clone(),
                status,
            })
        })
        .collect()
}

fn sync_dirs(state: &AppState) {
    let data = state
        .settings()
        .data_dir
        .clone()
        .unwrap_or_else(|| state.home.clone());
    state.studio().agents.set_dirs(data.join("engines"), data);
}

/// "Zainstaluj": runs in the background; progress arrives as `agents://changed`.
#[tauri::command]
pub fn install_agent(id: String, state: State<'_, AppState>) -> Res<()> {
    tracing::info!(command = "install_agent", agent = %id);
    sync_dirs(&state);
    let agents = Arc::clone(&state.studio().agents);
    tauri::async_runtime::spawn(async move {
        if let Err(e) = agents.install(&id).await {
            tracing::warn!(agent = %id, error = %e, "agent installation did not complete");
        }
    });
    Ok(())
}

#[tauri::command]
pub async fn uninstall_agent(id: String, state: State<'_, AppState>) -> Res<()> {
    tracing::info!(command = "uninstall_agent", agent = %id);
    sync_dirs(&state);
    state.studio().agents.uninstall(&id).await.map_err(err)
}

/// The agent's own key: made on first start and kept in the credential store.
fn agent_key(state: &AppState, id: &str, name: &str) -> Res<String> {
    let keys = ApiKeys::new(&state.db);
    if let Some(k) = keys
        .for_agent(id)
        .map_err(|e| CmdError::new("error", e.to_string()))?
        && let Ok(Some(secret)) = secrets::api_key(&k.id)
    {
        return Ok(secret);
    }
    let (key, secret) = keys
        .create(&format!("Agent {name}"), Some(id))
        .map_err(|e| CmdError::new("error", e.to_string()))?;
    secrets::set_api_key(&key.id, &secret)
        .map_err(|e| CmdError::new("secret_store", e.to_string()))?;
    Ok(secret)
}

/// "Uruchom": makes sure the server runs on this computer, gives the agent its
/// key and the chosen model, then opens it in a terminal window. An agent
/// with a web panel (OpenClaw) is also opened in the browser once the panel
/// answers, in the background; returns whether that will happen.
#[tauri::command]
pub async fn start_agent(
    id: String,
    model_id: Option<String>,
    variant_id: Option<String>,
    cwd: Option<String>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Res<bool> {
    tracing::info!(command = "start_agent", agent = %id, model = ?model_id);
    sync_dirs(&state);
    let manifest = state
        .studio()
        .agents
        .catalog()
        .get(&id)
        .cloned()
        .ok_or_else(|| CmdError::new("not_found", id.clone()))?;

    // Plug and play: the server is switched on (on 127.0.0.1) when needed.
    if state.server.lock().await.is_none() {
        let updated = {
            let mut s = state.settings();
            s.server_enabled = true;
            s.clone()
        };
        settings::save(&state.settings_path, &updated)
            .map_err(|e| CmdError::new("error", e.to_string()))?;
        crate::server::start_server(&app).await;
    }
    let port = state
        .server
        .lock()
        .await
        .as_ref()
        .map(|s| s.addr().port())
        .ok_or_else(|| CmdError::new("server_off", "the local server could not start"))?;

    let model = model_id
        .zip(variant_id)
        .map(|(model_id, variant_id)| ModelRef {
            model_id,
            variant_id,
        });
    let load = state
        .modes
        .server_load_request(model.as_ref())
        .map_err(|e| CmdError::new(e.code, e.detail))?;
    let context = load.ctx_size.unwrap_or(load.ctx_limit);
    // Agents such as Hermes stop working below their window (ADR 0028).
    if context < manifest.needs.min_context {
        return Err(CmdError::new(
            "agent_context_small",
            format!(
                "{} needs a {} token context, this computer gives {}",
                manifest.name, manifest.needs.min_context, context
            ),
        ));
    }
    let key = agent_key(&state, &id, &manifest.name)?;
    let cwd = cwd
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .or_else(dirs_documents)
        .unwrap_or_else(|| state.home.clone());
    let req = StartRequest {
        base_url: format!("http://127.0.0.1:{port}/v1"),
        key,
        model_id: format!("{}:{}", load.model_id, load.variant_id),
        model_name: load.name.clone(),
        context,
        cwd,
    };
    let agents = Arc::clone(&state.studio().agents);
    agents.start(&id, &req).await.map_err(err)?;
    if manifest.launch.web.is_none() {
        return Ok(false);
    }
    tauri::async_runtime::spawn(async move {
        let wait = std::time::Duration::from_secs(PANEL_WAIT_S);
        match agents.panel_url(&id, &req, wait).await {
            Ok(Some(url)) => {
                if let Err(e) = app.opener().open_url(url, None::<&str>) {
                    tracing::warn!(agent = %id, error = %e, "cannot open the agent panel");
                }
            }
            Ok(None) => {}
            Err(e) => tracing::warn!(agent = %id, error = %e, "agent panel not reached"),
        }
    });
    Ok(true)
}

/// How long to wait for an agent's web panel (OpenClaw's first start on
/// Windows took about 4 minutes, ADR 0028).
const PANEL_WAIT_S: u64 = 600;

/// The user's Documents folder, the default working folder of agents.
fn dirs_documents() -> Option<PathBuf> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?;
    let docs = PathBuf::from(home).join("Documents");
    docs.is_dir().then_some(docs)
}
