//! IPC for MCP clients (PRD §15 point 15, ADR 0034): the question "may this
//! program use Lokalomat?" the first time it connects, the list of allowed
//! clients, and the ready-made setup for Claude Code and other MCP clients.
//! The rules live in `lokalsi_api_gateway` and `lokalsi_core::mcp_clients`.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lokalsi_api_gateway::openai::{BoxFut, Caller};
use lokalsi_api_gateway_media::ConsentPrompt;
use lokalsi_api_gateway_media::media_server::McpClientInfo;
use lokalsi_core::api_keys::ApiKeys;
use lokalsi_core::mcp_clients::{McpClient, McpClients};
use lokalsi_core::secrets;
use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::oneshot;

use super::StudioAccess;
use super::events::{MCP_CONSENT, MCP_CONSENT_CLOSED};
use crate::AppState;
use crate::models::CmdError;

type Res<T> = Result<T, CmdError>;

/// How long the question stays open before the client is refused.
const ASK_TIMEOUT: Duration = Duration::from_secs(120);

/// A question for the user, as the dialog shows it.
#[derive(Debug, Clone, Serialize)]
pub struct ConsentRequest {
    pub id: String,
    pub client: String,
    pub version: Option<String>,
    pub key_name: String,
}

struct Pending {
    request: ConsentRequest,
    key_id: String,
    waiters: Vec<oneshot::Sender<bool>>,
}

/// Open questions. Clients that connect at once share one question.
#[derive(Default)]
pub struct ConsentBroker {
    pending: Mutex<Vec<Pending>>,
}

impl ConsentBroker {
    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Pending>> {
        self.pending.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Joins the open question about this client or opens a new one.
    /// The flag says whether it is new (the dialog has to be shown).
    fn open(
        &self,
        caller: &Caller,
        client: &McpClientInfo,
    ) -> (ConsentRequest, oneshot::Receiver<bool>, bool) {
        let (tx, rx) = oneshot::channel();
        let mut pending = self.lock();
        if let Some(p) = pending
            .iter_mut()
            .find(|p| p.key_id == caller.key_id && p.request.client == client.name)
        {
            p.waiters.push(tx);
            return (p.request.clone(), rx, false);
        }
        let mut id = [0u8; 6];
        let _ = getrandom::fill(&mut id);
        let request = ConsentRequest {
            id: id.iter().map(|b| format!("{b:02x}")).collect(),
            client: lokalsi_core::mcp_clients::clean(&client.name),
            version: client
                .version
                .as_deref()
                .map(lokalsi_core::mcp_clients::clean),
            key_name: caller.name.clone(),
        };
        pending.push(Pending {
            request: request.clone(),
            key_id: caller.key_id.clone(),
            waiters: vec![tx],
        });
        (request, rx, true)
    }

    /// Answers a question; `false` when it is not open any more.
    pub fn answer(&self, id: &str, allow: bool) -> bool {
        let found = {
            let mut pending = self.lock();
            pending
                .iter()
                .position(|p| p.request.id == id)
                .map(|i| pending.remove(i))
        };
        match found {
            Some(p) => {
                for w in p.waiters {
                    let _ = w.send(allow);
                }
                true
            }
            None => false,
        }
    }

    pub fn open_requests(&self) -> Vec<ConsentRequest> {
        self.lock().iter().map(|p| p.request.clone()).collect()
    }
}

/// [`ConsentPrompt`] that asks in the app window.
pub struct TauriConsent {
    pub app: AppHandle,
    pub broker: Arc<ConsentBroker>,
}

impl ConsentPrompt for TauriConsent {
    fn ask(&self, caller: &Caller, client: &McpClientInfo) -> BoxFut<'_, bool> {
        let (request, rx, new) = self.broker.open(caller, client);
        Box::pin(async move {
            if new {
                tracing::info!(client = %request.client, key = %request.key_name, "asking the user about a new MCP client");
                if let Err(e) = self.app.emit(MCP_CONSENT, request.clone()) {
                    tracing::warn!(error = %e, "cannot show the MCP question");
                }
                for window in self.app.webview_windows().values() {
                    let _ = window
                        .request_user_attention(Some(tauri::UserAttentionType::Informational));
                }
            }
            let allowed = match tokio::time::timeout(ASK_TIMEOUT, rx).await {
                Ok(Ok(answer)) => answer,
                _ => {
                    // Nobody answered: close the question and refuse.
                    if self.broker.answer(&request.id, false) {
                        tracing::info!(client = %request.client, "MCP client not answered in time");
                    }
                    false
                }
            };
            let _ = self.app.emit(MCP_CONSENT_CLOSED, request.id.clone());
            allowed
        })
    }
}

fn err(e: impl std::fmt::Display) -> CmdError {
    CmdError::new("error", e.to_string())
}

/// Questions that are open now (the window may have been reloaded meanwhile).
#[tauri::command]
pub fn mcp_consents_pending(state: State<'_, AppState>) -> Vec<ConsentRequest> {
    tracing::trace!(command = "mcp_consents_pending");
    state.studio().consents.open_requests()
}

/// "Zezwól" / "Nie zezwalaj" in the dialog.
#[tauri::command]
pub fn answer_mcp_consent(id: String, allow: bool, app: AppHandle, state: State<'_, AppState>) {
    tracing::info!(command = "answer_mcp_consent", allow);
    if state.studio().consents.answer(&id, allow) {
        let _ = app.emit(MCP_CONSENT_CLOSED, id);
    }
}

#[tauri::command]
pub fn list_mcp_clients(state: State<'_, AppState>) -> Res<Vec<McpClient>> {
    tracing::trace!(command = "list_mcp_clients");
    McpClients::new(&state.db).list().map_err(err)
}

/// "Cofnij zgodę": the program is asked about again the next time it connects.
#[tauri::command]
pub fn revoke_mcp_client(
    key_id: String,
    name: String,
    state: State<'_, AppState>,
) -> Res<Vec<McpClient>> {
    tracing::info!(command = "revoke_mcp_client");
    let clients = McpClients::new(&state.db);
    clients.revoke(&key_id, &name).map_err(err)?;
    clients.list().map_err(err)
}

/// Everything a user needs to connect an MCP client with one access key.
#[derive(Debug, Serialize)]
pub struct McpSetup {
    /// `http://127.0.0.1:<port>/mcp`.
    pub url: String,
    pub key_name: String,
    pub claude_found: bool,
    /// The bridge program, when it ships with this installation.
    pub bridge_path: Option<String>,
    pub http_command: String,
    pub stdio_command: Option<String>,
    pub http_json: String,
    pub stdio_json: Option<String>,
}

fn bridge_name() -> &'static str {
    if cfg!(windows) {
        "lokalomat-mcp.exe"
    } else {
        "lokalomat-mcp"
    }
}

/// `lokalomat-mcp` next to the installation (the release build puts it into the resources).
fn bridge_path(app: &AppHandle) -> Option<PathBuf> {
    let mut places: Vec<PathBuf> = Vec::new();
    if let Ok(dir) = app.path().resource_dir() {
        places.push(dir);
    }
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(PathBuf::from))
    {
        places.push(dir);
    }
    places
        .into_iter()
        .map(|d| d.join(bridge_name()))
        .find(|p| p.is_file())
}

/// `claude` as it can be started (a `.cmd` shim on some Windows installs).
fn claude_program() -> Option<&'static str> {
    ["claude", "claude.cmd"].into_iter().find(|p| {
        std::process::Command::new(p)
            .arg("--version")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    })
}

fn quote(s: &str) -> String {
    format!("\"{s}\"")
}

fn secret_of(key_id: &str) -> Res<String> {
    secrets::api_key(key_id)
        .map_err(err)?
        .ok_or_else(|| CmdError::new("key_not_stored", "key"))
}

fn base_url(state: &AppState) -> String {
    format!("http://127.0.0.1:{}", state.settings().server_port)
}

/// The commands and snippets for one key (the secret is inside them).
#[tauri::command]
pub fn mcp_setup(key_id: String, app: AppHandle, state: State<'_, AppState>) -> Res<McpSetup> {
    tracing::debug!(command = "mcp_setup", key = %key_id);
    let key = ApiKeys::new(&state.db)
        .get(&key_id)
        .map_err(err)?
        .ok_or_else(|| CmdError::new("not_found", "key"))?;
    let secret = secret_of(&key_id)?;
    let base = base_url(&state);
    let url = format!("{base}/mcp");
    let bridge = bridge_path(&app);
    let http_command = format!(
        "claude mcp add --transport http lokalomat {url} --header {}",
        quote(&format!("Authorization: Bearer {secret}"))
    );
    let stdio_command = bridge.as_ref().map(|b| {
        format!(
            "claude mcp add lokalomat -e LOKALOMAT_API_KEY={secret} -e LOKALOMAT_URL={base} -- {}",
            quote(&b.to_string_lossy())
        )
    });
    let http_json = serde_json::to_string_pretty(&json!({
        "mcpServers": { "lokalomat": {
            "type": "http",
            "url": url,
            "headers": { "Authorization": format!("Bearer {secret}") },
        } }
    }))
    .map_err(err)?;
    let stdio_json = bridge
        .as_ref()
        .map(|b| {
            serde_json::to_string_pretty(&json!({
                "mcpServers": { "lokalomat": {
                    "command": b.to_string_lossy(),
                    "env": { "LOKALOMAT_API_KEY": secret, "LOKALOMAT_URL": base },
                } }
            }))
        })
        .transpose()
        .map_err(err)?;
    Ok(McpSetup {
        url,
        key_name: key.name,
        claude_found: claude_program().is_some(),
        bridge_path: bridge.map(|b| b.to_string_lossy().into_owned()),
        http_command,
        stdio_command,
        http_json,
        stdio_json,
    })
}

/// "Dodaj do Claude Code": runs `claude mcp add` for the user (user scope, so it
/// works in every project). `transport` is `http` or `stdio`.
#[tauri::command]
pub async fn add_to_claude_code(
    key_id: String,
    transport: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Res<()> {
    tracing::info!(command = "add_to_claude_code", %transport);
    let secret = secret_of(&key_id)?;
    let base = base_url(&state);
    let program = claude_program().ok_or_else(|| CmdError::new("claude_missing", "claude"))?;
    let mut args: Vec<String> = ["mcp", "add", "--scope", "user"].map(String::from).to_vec();
    match transport.as_str() {
        "stdio" => {
            let bridge =
                bridge_path(&app).ok_or_else(|| CmdError::new("bridge_missing", "bridge"))?;
            args.extend([
                "lokalomat".to_owned(),
                "-e".into(),
                format!("LOKALOMAT_API_KEY={secret}"),
                "-e".into(),
                format!("LOKALOMAT_URL={base}"),
                "--".into(),
                bridge.to_string_lossy().into_owned(),
            ]);
        }
        _ => args.extend([
            "--transport".to_owned(),
            "http".into(),
            "lokalomat".into(),
            format!("{base}/mcp"),
            "--header".into(),
            format!("Authorization: Bearer {secret}"),
        ]),
    }
    // An earlier "lokalomat" entry (maybe with an old key) is replaced.
    let _ = tokio::process::Command::new(program)
        .args(["mcp", "remove", "--scope", "user", "lokalomat"])
        .stdin(std::process::Stdio::null())
        .output()
        .await;
    let out = tokio::process::Command::new(program)
        .args(&args)
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .map_err(err)?;
    if out.status.success() {
        tracing::info!("Lubito added to Claude Code");
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr);
        tracing::warn!(code = ?out.status.code(), stderr = %lokalsi_core::redact::redact(&stderr), "claude mcp add failed");
        Err(CmdError::new("claude_failed", "claude mcp add"))
    }
}
