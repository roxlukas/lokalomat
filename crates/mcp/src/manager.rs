//! Keeps MCP connections and their state for the UI. Servers connect on
//! demand (enable, test, chat); a dead server is marked `error` and is
//! reconnected on the next use – it never takes the app down.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use lokalsi_core::db::Db;
use serde::{Deserialize, Serialize};

use crate::client::{self, CallOutcome, ClientError, Connection, ToolInfo};
use crate::config::{ConfigError, ServerConfig, Store, ToolPolicy, Transport, without_secrets};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnState {
    Disconnected,
    Connecting,
    Connected,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolView {
    pub name: String,
    pub description: String,
    pub policy: ToolPolicy,
}

/// What the UI shows for one server (no secret values).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServerStatus {
    pub config: ServerConfig,
    pub remote: bool,
    pub state: ConnState,
    pub error: Option<String>,
    pub server_name: Option<String>,
    pub server_version: Option<String>,
    pub tools: Vec<ToolView>,
    pub log_path: Option<PathBuf>,
}

/// Result of "Test connection" for a config that is not saved yet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TestResult {
    pub server_name: String,
    pub server_version: String,
    pub tools: Vec<ToolInfo>,
}

/// A tool offered to the chat model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolSpec {
    pub server_id: i64,
    pub server_name: String,
    pub remote: bool,
    pub tool: String,
    /// Unique name for the model: `<server slug>__<tool>`.
    pub function_name: String,
    pub description: String,
    pub parameters: serde_json::Value,
    pub policy: ToolPolicy,
}

pub trait McpEvents: Send + Sync + 'static {
    fn server_changed(&self, _status: &ServerStatus) {}
}

/// Prefix of `command` for servers the app installs itself, e.g. `builtin:mcp-grafana`.
pub const BUILTIN_PREFIX: &str = "builtin:";

type ResolveFuture<'a> =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<PathBuf, String>> + Send + 'a>>;

/// Installs (if needed) and locates built-in server programs (plug and play).
pub trait BinaryResolver: Send + Sync + 'static {
    fn resolve<'a>(&'a self, name: &'a str) -> ResolveFuture<'a>;
}

#[derive(Debug, thiserror::Error)]
pub enum McpError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error(transparent)]
    Client(#[from] ClientError),
    #[error("MCP server {0} not found")]
    NotFound(i64),
}

#[derive(Default)]
struct Runtime {
    state: Option<ConnState>,
    error: Option<String>,
    server_name: Option<String>,
    server_version: Option<String>,
    tools: Vec<ToolInfo>,
}

pub struct McpManager {
    db: Arc<Db>,
    logs_dir: PathBuf,
    events: Arc<dyn McpEvents>,
    runtime: Mutex<HashMap<i64, Runtime>>,
    connections: tokio::sync::Mutex<HashMap<i64, Arc<Connection>>>,
    resolver: Mutex<Option<Arc<dyn BinaryResolver>>>,
}

fn function_name(slug: &str, tool: &str) -> String {
    let tool: String = tool
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mut name = format!("{slug}__{tool}");
    name.truncate(64); // OpenAI-style function names: max 64 chars
    name
}

impl McpManager {
    pub fn new(db: Arc<Db>, logs_dir: PathBuf, events: Arc<dyn McpEvents>) -> Arc<Self> {
        Arc::new(McpManager {
            db,
            logs_dir,
            events,
            runtime: Mutex::new(HashMap::new()),
            connections: tokio::sync::Mutex::new(HashMap::new()),
            resolver: Mutex::new(None),
        })
    }

    pub fn set_resolver(&self, resolver: Arc<dyn BinaryResolver>) {
        *self.resolver.lock().unwrap_or_else(|p| p.into_inner()) = Some(resolver);
    }

    /// Replaces `builtin:<name>` with the installed program, installing it first.
    async fn resolve_builtin(&self, mut config: ServerConfig) -> Result<ServerConfig, McpError> {
        if let Transport::Stdio { command, .. } = &mut config.transport
            && let Some(name) = command.strip_prefix(BUILTIN_PREFIX).map(str::to_owned)
        {
            let resolver = self
                .resolver
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone();
            let resolver =
                resolver.ok_or_else(|| ClientError::Spawn(format!("no installer for {name}")))?;
            let path = resolver.resolve(&name).await.map_err(ClientError::Spawn)?;
            *command = path.to_string_lossy().into_owned();
        }
        Ok(config)
    }

    fn store(&self) -> Store<'_> {
        Store::new(&self.db)
    }

    fn log_path(&self, id: i64) -> PathBuf {
        self.logs_dir.join(format!("mcp-{id}.log"))
    }

    fn status_of(&self, config: &ServerConfig) -> ServerStatus {
        let runtime = self.runtime.lock().unwrap_or_else(|p| p.into_inner());
        let rt = runtime.get(&config.id);
        let stdio = matches!(config.transport, Transport::Stdio { .. });
        ServerStatus {
            config: without_secrets(config),
            remote: config.is_remote(),
            state: rt.and_then(|r| r.state).unwrap_or(ConnState::Disconnected),
            error: rt.and_then(|r| r.error.clone()),
            server_name: rt.and_then(|r| r.server_name.clone()),
            server_version: rt.and_then(|r| r.server_version.clone()),
            tools: rt
                .map(|r| {
                    r.tools
                        .iter()
                        .map(|t| ToolView {
                            name: t.name.clone(),
                            description: t.description.clone(),
                            policy: config.policy(&t.name),
                        })
                        .collect()
                })
                .unwrap_or_default(),
            log_path: stdio.then(|| self.log_path(config.id)),
        }
    }

    pub fn statuses(&self) -> Result<Vec<ServerStatus>, McpError> {
        Ok(self
            .store()
            .list()?
            .iter()
            .map(|c| self.status_of(c))
            .collect())
    }

    fn update(&self, id: i64, f: impl FnOnce(&mut Runtime)) {
        {
            let mut runtime = self.runtime.lock().unwrap_or_else(|p| p.into_inner());
            f(runtime.entry(id).or_default());
        }
        if let Ok(Some(c)) = self.store().get(id) {
            self.events.server_changed(&self.status_of(&c));
        }
    }

    pub fn save(&self, config: &ServerConfig) -> Result<ServerStatus, McpError> {
        let saved = self.store().save(config)?;
        Ok(self.status_of(&saved))
    }

    pub async fn delete(&self, id: i64) -> Result<(), McpError> {
        self.disconnect(id).await;
        self.store().delete(id)?;
        self.runtime
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&id);
        Ok(())
    }

    pub async fn set_enabled(&self, id: i64, enabled: bool) -> Result<ServerStatus, McpError> {
        self.store().set_enabled(id, enabled)?;
        if enabled {
            // Connect right away so the user sees the tools (or the error).
            let _ = self.connect(id).await;
        } else {
            self.disconnect(id).await;
        }
        let c = self.store().get(id)?.ok_or(McpError::NotFound(id))?;
        Ok(self.status_of(&c))
    }

    pub fn set_policy(&self, id: i64, tool: &str, policy: ToolPolicy) -> Result<(), McpError> {
        self.store().set_policy(id, tool, policy)?;
        tracing::info!(server = id, tool, ?policy, "MCP tool policy changed");
        self.update(id, |_| {});
        Ok(())
    }

    /// Connects (or returns the live connection).
    pub async fn connect(&self, id: i64) -> Result<Arc<Connection>, McpError> {
        let mut conns = self.connections.lock().await;
        if let Some(c) = conns.get(&id) {
            if !c.is_closed() {
                return Ok(Arc::clone(c));
            }
            tracing::warn!(server = id, "MCP connection was closed, reconnecting");
            conns.remove(&id);
        }
        let config = self.store().resolved(id)?.ok_or(McpError::NotFound(id))?;
        self.update(id, |r| {
            r.state = Some(ConnState::Connecting);
            r.error = None;
        });
        let config = match self.resolve_builtin(config).await {
            Ok(c) => c,
            Err(e) => {
                let msg = e.to_string();
                tracing::warn!(server = id, error = %msg, "cannot install the built-in MCP server");
                self.update(id, |r| {
                    r.state = Some(ConnState::Error);
                    r.error = Some(msg);
                });
                return Err(e);
            }
        };
        match client::connect(&config, &self.log_path(id)).await {
            Ok(conn) => {
                let conn = Arc::new(conn);
                let (name, version, tools) = (
                    conn.server_name.clone(),
                    conn.server_version.clone(),
                    conn.tools.clone(),
                );
                self.update(id, |r| {
                    r.state = Some(ConnState::Connected);
                    r.server_name = Some(name);
                    r.server_version = Some(version);
                    r.tools = tools;
                });
                conns.insert(id, Arc::clone(&conn));
                Ok(conn)
            }
            Err(e) => {
                tracing::warn!(server = id, name = %config.name, error = %e, "MCP server connection failed");
                let msg = e.to_string();
                self.update(id, |r| {
                    r.state = Some(ConnState::Error);
                    r.error = Some(msg);
                });
                Err(e.into())
            }
        }
    }

    pub async fn disconnect(&self, id: i64) {
        let conn = self.connections.lock().await.remove(&id);
        if let Some(conn) = conn {
            if let Ok(conn) = Arc::try_unwrap(conn) {
                conn.close().await;
            }
            tracing::info!(server = id, "MCP server disconnected");
        }
        self.update(id, |r| r.state = Some(ConnState::Disconnected));
    }

    pub async fn reconnect(&self, id: i64) -> Result<ServerStatus, McpError> {
        self.disconnect(id).await;
        let _ = self.connect(id).await;
        let c = self.store().get(id)?.ok_or(McpError::NotFound(id))?;
        Ok(self.status_of(&c))
    }

    /// Connects every enabled server, e.g. at app start, so the Tools view
    /// shows the real state (connected or the error) instead of "off" for a
    /// server whose switch is on. Failures only set the error state.
    pub async fn connect_enabled(&self) {
        let configs = match self.store().list() {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!(error = %e, "cannot list MCP servers");
                return;
            }
        };
        for config in configs.into_iter().filter(|c| c.enabled) {
            let _ = self.connect(config.id).await;
        }
    }

    pub async fn disconnect_all(&self) {
        let ids: Vec<i64> = self.connections.lock().await.keys().copied().collect();
        for id in ids {
            self.disconnect(id).await;
        }
    }

    /// "Test connection" for an unsaved config (secrets as typed in the form).
    pub async fn test(&self, config: &ServerConfig) -> Result<TestResult, McpError> {
        let log = self.logs_dir.join("mcp-test.log");
        let config = self.resolve_builtin(config.clone()).await?;
        let conn = client::connect(&config, &log).await?;
        let result = TestResult {
            server_name: conn.server_name.clone(),
            server_version: conn.server_version.clone(),
            tools: conn.tools.clone(),
        };
        conn.close().await;
        Ok(result)
    }

    /// Tools of all enabled servers, connecting them if needed. Servers that
    /// fail are skipped (their card shows the error). Blocked tools are left out.
    pub async fn tool_specs(&self) -> Vec<ToolSpec> {
        let Ok(configs) = self.store().list() else {
            return Vec::new();
        };
        let mut specs = Vec::new();
        for config in configs.into_iter().filter(|c| c.enabled) {
            let Ok(conn) = self.connect(config.id).await else {
                continue;
            };
            let slug = config.slug();
            for t in &conn.tools {
                let policy = config.policy(&t.name);
                if policy == ToolPolicy::Block {
                    continue;
                }
                specs.push(ToolSpec {
                    server_id: config.id,
                    server_name: config.name.clone(),
                    remote: config.is_remote(),
                    tool: t.name.clone(),
                    function_name: function_name(&slug, &t.name),
                    description: t.description.clone(),
                    parameters: t.input_schema.clone(),
                    policy,
                });
            }
        }
        specs
    }

    pub async fn call(
        &self,
        spec: &ToolSpec,
        arguments: serde_json::Value,
    ) -> Result<CallOutcome, McpError> {
        let conn = self.connect(spec.server_id).await?;
        tracing::info!(server = %spec.server_name, tool = %spec.tool, "MCP tool call");
        tracing::debug!(arguments = %lokalsi_core::logging::loggable_content(&arguments.to_string()), "MCP tool arguments");
        let started = std::time::Instant::now();
        match conn.call(&spec.tool, arguments).await {
            Ok(out) => {
                tracing::info!(
                    server = %spec.server_name,
                    tool = %spec.tool,
                    is_error = out.is_error,
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    "MCP tool call finished"
                );
                tracing::debug!(result = %lokalsi_core::logging::loggable_content(&out.text), "MCP tool result");
                Ok(out)
            }
            Err(e) => {
                if conn.is_closed() {
                    let msg = e.to_string();
                    self.connections.lock().await.remove(&spec.server_id);
                    self.update(spec.server_id, |r| {
                        r.state = Some(ConnState::Error);
                        r.error = Some(msg);
                    });
                }
                Err(e.into())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn function_names_are_unique_and_safe() {
        assert_eq!(
            function_name("grafana", "search_dashboards"),
            "grafana__search_dashboards"
        );
        assert_eq!(function_name("g", "a.b c"), "g__a_b_c");
        assert!(function_name("x", &"y".repeat(100)).len() <= 64);
    }

    #[tokio::test]
    async fn unreachable_server_is_an_error_state_not_a_crash() {
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(Db::open(&dir.path().join("app.db")).unwrap());
        struct NoEvents;
        impl McpEvents for NoEvents {}
        let m = McpManager::new(db, dir.path().join("logs"), Arc::new(NoEvents));
        let saved = m
            .save(&ServerConfig {
                id: 0,
                name: "missing".into(),
                transport: Transport::Stdio {
                    command: dir
                        .path()
                        .join("does-not-exist.exe")
                        .to_string_lossy()
                        .into_owned(),
                    args: vec![],
                    env: vec![],
                    cwd: None,
                },
                enabled: false,
                policies: Default::default(),
            })
            .unwrap();
        let status = m.set_enabled(saved.config.id, true).await.unwrap();
        assert_eq!(status.state, ConnState::Error);
        assert!(status.error.is_some());
        assert!(
            m.tool_specs().await.is_empty(),
            "failing servers are skipped"
        );
    }

    #[tokio::test]
    async fn enabled_servers_connect_at_start_and_show_their_state() {
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(Db::open(&dir.path().join("app.db")).unwrap());
        struct NoEvents;
        impl McpEvents for NoEvents {}
        let missing = |name: &str, enabled: bool| ServerConfig {
            id: 0,
            name: name.into(),
            transport: Transport::Stdio {
                command: dir
                    .path()
                    .join("does-not-exist.exe")
                    .to_string_lossy()
                    .into_owned(),
                args: vec![],
                env: vec![],
                cwd: None,
            },
            enabled,
            policies: Default::default(),
        };
        // A fresh manager, as after an app restart: nothing connected yet.
        let m = McpManager::new(db, dir.path().join("logs"), Arc::new(NoEvents));
        let on = m.save(&missing("on", true)).unwrap().config.id;
        let off = m.save(&missing("off", false)).unwrap().config.id;
        m.connect_enabled().await;
        let statuses = m.statuses().unwrap();
        let state = |id| statuses.iter().find(|s| s.config.id == id).unwrap();
        assert_eq!(
            state(on).state,
            ConnState::Error,
            "enabled server was started"
        );
        assert!(state(on).error.is_some(), "and its error is shown");
        assert_eq!(state(off).state, ConnState::Disconnected);
    }
}
