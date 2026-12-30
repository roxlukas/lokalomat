//! One MCP connection (rmcp): local process over stdio or remote Streamable HTTP.

use std::fs::File;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use rmcp::ServiceExt;
use rmcp::model::{CallToolRequestParams, Tool};
use rmcp::service::{RoleClient, RunningService};
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::transport::{StreamableHttpClientTransport, TokioChildProcess};
use serde::{Deserialize, Serialize};

use crate::config::{ServerConfig, Transport};

pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
pub const CALL_TIMEOUT: Duration = Duration::from_secs(120);
/// Tool results longer than this are cut before they reach the model or the UI.
pub const MAX_RESULT_CHARS: usize = 16_000;

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("cannot start the server process: {0}")]
    Spawn(String),
    #[error("cannot connect: {0}")]
    Connect(String),
    #[error("the server did not answer within {0} s")]
    Timeout(u64),
    #[error("tool call failed: {0}")]
    Call(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolInfo {
    pub name: String,
    pub description: String,
    /// JSON Schema of the arguments.
    pub input_schema: serde_json::Value,
}

impl From<&Tool> for ToolInfo {
    fn from(t: &Tool) -> Self {
        ToolInfo {
            name: t.name.to_string(),
            description: t.description.as_deref().unwrap_or_default().to_owned(),
            input_schema: serde_json::Value::Object((*t.input_schema).clone()),
        }
    }
}

pub struct Connection {
    service: RunningService<RoleClient, ()>,
    pub server_name: String,
    pub server_version: String,
    pub tools: Vec<ToolInfo>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CallOutcome {
    pub text: String,
    pub is_error: bool,
}

/// Connects, initialises and lists tools. `config` must carry resolved secrets.
pub async fn connect(config: &ServerConfig, log_file: &Path) -> Result<Connection, ClientError> {
    let service = tokio::time::timeout(CONNECT_TIMEOUT, open(config, log_file))
        .await
        .map_err(|_| ClientError::Timeout(CONNECT_TIMEOUT.as_secs()))??;
    let (server_name, server_version) = service
        .peer_info()
        .and_then(|i| i.server_info.clone())
        .map(|s| (s.name.to_string(), s.version.to_string()))
        .unwrap_or_default();
    let tools = tokio::time::timeout(CONNECT_TIMEOUT, service.list_all_tools())
        .await
        .map_err(|_| ClientError::Timeout(CONNECT_TIMEOUT.as_secs()))?
        .map_err(|e| ClientError::Connect(e.to_string()))?;
    let tools: Vec<ToolInfo> = tools.iter().map(ToolInfo::from).collect();
    tracing::info!(server = %config.name, %server_name, %server_version, tools = tools.len(), "MCP server connected");
    Ok(Connection {
        service,
        server_name,
        server_version,
        tools,
    })
}

async fn open(
    config: &ServerConfig,
    log_file: &Path,
) -> Result<RunningService<RoleClient, ()>, ClientError> {
    match &config.transport {
        Transport::Stdio {
            command,
            args,
            env,
            cwd,
        } => {
            if let Some(parent) = log_file.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let log = File::create(log_file).map_err(|e| ClientError::Spawn(e.to_string()))?;
            let mut cmd = tokio::process::Command::new(command);
            cmd.args(args);
            for e in env {
                cmd.env(&e.key, &e.value);
            }
            if let Some(dir) = cwd.as_deref().filter(|d| !d.is_empty()) {
                cmd.current_dir(dir);
            }
            #[cfg(windows)]
            {
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                cmd.creation_flags(CREATE_NO_WINDOW);
            }
            tracing::debug!(
                server = %config.name,
                %command,
                args = %lokalsi_core::redact::redact(&args.join(" ")),
                env = ?env.iter().map(|e| e.key.as_str()).collect::<Vec<_>>(),
                "starting MCP server process"
            );
            let (transport, _stderr) = TokioChildProcess::builder(cmd)
                .stderr(Stdio::from(log))
                .spawn()
                .map_err(|e| ClientError::Spawn(e.to_string()))?;
            ().serve(transport)
                .await
                .map_err(|e| ClientError::Connect(e.to_string()))
        }
        Transport::Http {
            url,
            bearer,
            headers,
        } => {
            let mut custom = std::collections::HashMap::new();
            for h in headers {
                let name = http::HeaderName::from_bytes(h.key.as_bytes())
                    .map_err(|e| ClientError::Connect(e.to_string()))?;
                let value = http::HeaderValue::from_str(&h.value)
                    .map_err(|e| ClientError::Connect(e.to_string()))?;
                custom.insert(name, value);
            }
            let mut cfg =
                StreamableHttpClientTransportConfig::with_uri(url.as_str()).custom_headers(custom);
            if let Some(token) = bearer.as_deref().filter(|t| !t.is_empty()) {
                cfg = cfg.auth_header(token);
            }
            tracing::debug!(server = %config.name, %url, headers = ?headers.iter().map(|h| h.key.as_str()).collect::<Vec<_>>(), "connecting to remote MCP server");
            let transport = StreamableHttpClientTransport::from_config(cfg);
            ().serve(transport)
                .await
                .map_err(|e| ClientError::Connect(e.to_string()))
        }
    }
}

impl Connection {
    pub fn is_closed(&self) -> bool {
        self.service.is_closed()
    }

    pub async fn call(
        &self,
        tool: &str,
        arguments: serde_json::Value,
    ) -> Result<CallOutcome, ClientError> {
        let args = match arguments {
            serde_json::Value::Object(map) => map,
            serde_json::Value::Null => serde_json::Map::new(),
            other => {
                return Err(ClientError::Call(format!(
                    "arguments must be an object, got {other}"
                )));
            }
        };
        let params = CallToolRequestParams::new(tool.to_owned()).with_arguments(args);
        let result = tokio::time::timeout(CALL_TIMEOUT, self.service.call_tool(params))
            .await
            .map_err(|_| ClientError::Timeout(CALL_TIMEOUT.as_secs()))?
            .map_err(|e| ClientError::Call(e.to_string()))?;
        let mut parts: Vec<String> = Vec::new();
        for content in &result.content {
            match content.as_text() {
                Some(t) => parts.push(t.text.clone()),
                None => parts.push("[non-text content]".to_owned()),
            }
        }
        if parts.is_empty()
            && let Some(structured) = &result.structured_content
        {
            parts.push(structured.to_string());
        }
        Ok(CallOutcome {
            text: truncate(parts.join("\n")),
            is_error: result.is_error.unwrap_or(false),
        })
    }

    pub async fn close(self) {
        let _ = self.service.cancel().await;
    }
}

fn truncate(mut s: String) -> String {
    if let Some((idx, _)) = s.char_indices().nth(MAX_RESULT_CHARS) {
        s.truncate(idx);
        s.push_str("\n…[truncated]");
    }
    s
}
