//! IPC for M2b: MCP servers (Tools view) and tool consent in chat.

use std::sync::Arc;

use lokalsi_engines::tools::{BoxFuture, Decision, ToolDef, ToolHost};
use lokalsi_mcp::config::{ServerConfig, ToolPolicy, export_mcp_servers, import_mcp_servers};
use lokalsi_mcp::manager::{McpError, McpManager, ServerStatus, TestResult, ToolSpec};
use tauri::{AppHandle, Manager, State};

use super::StudioAccess;
use crate::AppState;
use crate::models::CmdError;

type Res<T> = Result<T, CmdError>;

fn mcp_err(e: McpError) -> CmdError {
    let code = match &e {
        McpError::Config(lokalsi_mcp::config::ConfigError::Invalid(_)) => "mcp_invalid",
        McpError::Config(lokalsi_mcp::config::ConfigError::Secret(_)) => "secret_store",
        McpError::Client(_) => "mcp_connect",
        _ => "error",
    };
    CmdError::new(code, e.to_string())
}

/// Installs built-in MCP servers (e.g. `mcp-grafana`) into `<data_dir>/tools`
/// the first time they are needed – the user never downloads them by hand.
pub struct BuiltinResolver(pub AppHandle);

impl lokalsi_mcp::manager::BinaryResolver for BuiltinResolver {
    fn resolve<'a>(
        &'a self,
        name: &'a str,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<std::path::PathBuf, String>> + Send + 'a>,
    > {
        Box::pin(async move {
            let manifest = lokalsi_engines::manifest::EngineManifest::builtin(name)
                .ok_or_else(|| format!("unknown built-in server {name}"))?;
            let state = self.0.state::<AppState>();
            let dir = state
                .settings()
                .data_dir
                .clone()
                .unwrap_or_else(|| state.home.clone())
                .join("tools");
            lokalsi_engines::install::ensure_package(
                &state.http,
                &manifest,
                &lokalsi_core::library::platform_key(),
                &dir,
                &tokio_util::sync::CancellationToken::new(),
            )
            .await
            .map_err(|e| e.to_string())
        })
    }
}

/// Chat tools backed by the MCP manager.
pub struct McpToolHost(pub Arc<McpManager>);

fn spec_of(def: &ToolDef) -> ToolSpec {
    ToolSpec {
        server_id: def.server_id,
        server_name: def.server_name.clone(),
        remote: def.remote,
        tool: def.tool.clone(),
        function_name: def.function_name.clone(),
        description: def.description.clone(),
        parameters: def.parameters.clone(),
        policy: if def.ask {
            ToolPolicy::Ask
        } else {
            ToolPolicy::Allow
        },
    }
}

impl ToolHost for McpToolHost {
    fn tools(&self) -> BoxFuture<'_, Vec<ToolDef>> {
        Box::pin(async move {
            self.0
                .tool_specs()
                .await
                .into_iter()
                .map(|s| ToolDef {
                    function_name: s.function_name,
                    server_id: s.server_id,
                    server_name: s.server_name,
                    tool: s.tool,
                    description: s.description,
                    parameters: s.parameters,
                    ask: s.policy == ToolPolicy::Ask,
                    remote: s.remote,
                })
                .collect()
        })
    }

    fn call<'a>(
        &'a self,
        def: &'a ToolDef,
        arguments: serde_json::Value,
    ) -> BoxFuture<'a, Result<(String, bool), String>> {
        Box::pin(async move {
            self.0
                .call(&spec_of(def), arguments)
                .await
                .map(|o| (o.text, o.is_error))
                .map_err(|e| e.to_string())
        })
    }

    fn remember_allow(&self, def: &ToolDef) {
        if let Err(e) = self
            .0
            .set_policy(def.server_id, &def.tool, ToolPolicy::Allow)
        {
            tracing::warn!(error = %e, "cannot save tool policy");
        }
    }
}

#[tauri::command]
pub fn mcp_list(state: State<'_, AppState>) -> Res<Vec<ServerStatus>> {
    tracing::trace!(command = "mcp_list");
    state.studio().mcp.statuses().map_err(mcp_err)
}

#[tauri::command]
pub async fn mcp_save(config: ServerConfig, state: State<'_, AppState>) -> Res<ServerStatus> {
    tracing::debug!(command = "mcp_save", id = config.id, name = %config.name);
    let mcp = Arc::clone(&state.studio().mcp);
    let status = mcp.save(&config).map_err(mcp_err)?;
    // Apply the new settings to a live connection.
    if status.config.enabled {
        return mcp.reconnect(status.config.id).await.map_err(mcp_err);
    }
    Ok(status)
}

#[tauri::command]
pub async fn mcp_delete(id: i64, state: State<'_, AppState>) -> Res<()> {
    tracing::debug!(command = "mcp_delete", id);
    Arc::clone(&state.studio().mcp)
        .delete(id)
        .await
        .map_err(mcp_err)
}

#[tauri::command]
pub async fn mcp_set_enabled(
    id: i64,
    enabled: bool,
    state: State<'_, AppState>,
) -> Res<ServerStatus> {
    tracing::debug!(command = "mcp_set_enabled", id, enabled);
    Arc::clone(&state.studio().mcp)
        .set_enabled(id, enabled)
        .await
        .map_err(mcp_err)
}

#[tauri::command]
pub fn mcp_set_policy(
    id: i64,
    tool: String,
    policy: ToolPolicy,
    state: State<'_, AppState>,
) -> Res<()> {
    tracing::debug!(command = "mcp_set_policy", id, %tool, ?policy);
    state
        .studio()
        .mcp
        .set_policy(id, &tool, policy)
        .map_err(mcp_err)
}

#[tauri::command]
pub async fn mcp_reconnect(id: i64, state: State<'_, AppState>) -> Res<ServerStatus> {
    tracing::debug!(command = "mcp_reconnect", id);
    Arc::clone(&state.studio().mcp)
        .reconnect(id)
        .await
        .map_err(mcp_err)
}

/// "Test connection" for the form, before saving.
#[tauri::command]
pub async fn mcp_test(config: ServerConfig, state: State<'_, AppState>) -> Res<TestResult> {
    tracing::debug!(command = "mcp_test", name = %config.name);
    Arc::clone(&state.studio().mcp)
        .test(&config)
        .await
        .map_err(mcp_err)
}

/// Imports `{"mcpServers": {...}}`; servers are added switched off.
#[tauri::command]
pub fn mcp_import(json: String, state: State<'_, AppState>) -> Res<Vec<ServerStatus>> {
    tracing::debug!(command = "mcp_import", bytes = json.len());
    let configs = import_mcp_servers(&json).map_err(|e| mcp_err(e.into()))?;
    configs
        .iter()
        .map(|c| state.studio().mcp.save(c).map_err(mcp_err))
        .collect()
}

/// Exports all servers as `{"mcpServers": {...}}` without secret values.
#[tauri::command]
pub fn mcp_export(state: State<'_, AppState>) -> Res<String> {
    tracing::debug!(command = "mcp_export");
    let configs: Vec<ServerConfig> = state
        .studio()
        .mcp
        .statuses()
        .map_err(mcp_err)?
        .into_iter()
        .map(|s| s.config)
        .collect();
    serde_json::to_string_pretty(&export_mcp_servers(&configs))
        .map_err(|e| CmdError::new("error", e.to_string()))
}

#[tauri::command]
pub fn mcp_log(id: i64, lines: usize, state: State<'_, AppState>) -> Res<String> {
    tracing::trace!(command = "mcp_log", id);
    let status = state
        .studio()
        .mcp
        .statuses()
        .map_err(mcp_err)?
        .into_iter()
        .find(|s| s.config.id == id)
        .ok_or_else(|| CmdError::new("not_found", "server"))?;
    Ok(status
        .log_path
        .map(|p| {
            lokalsi_core::redact::redact(&lokalsi_engines::llama::log_tail(
                &p,
                lines.clamp(1, 2000),
            ))
        })
        .unwrap_or_default())
}

/// Consent for a tool call the model wants to make.
#[tauri::command]
pub fn chat_tool_decision(
    call_id: String,
    allow: bool,
    remember: bool,
    state: State<'_, AppState>,
) -> bool {
    tracing::debug!(command = "chat_tool_decision", %call_id, allow, remember);
    state
        .llm
        .decide_tool(&call_id, Decision { allow, remember })
}
