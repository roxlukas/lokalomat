//! MCP server configuration: stored in SQLite without secrets; secret values
//! (tokens, env vars marked secret, auth headers) live in the OS credential
//! store and never reach the database or logs (plan M2b).

use std::collections::BTreeMap;

use lokalsi_core::db::{Db, DbError, now_secs};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

const KEYRING_SERVICE: &str = "Studio Lokalsi MCP";

/// Whether a tool may run without asking (per tool, per server).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ToolPolicy {
    #[default]
    Ask,
    Allow,
    Block,
}

/// A key–value pair whose value may be secret. Secret values are blanked
/// before saving and kept in the credential store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyValue {
    pub key: String,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub secret: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Transport {
    /// Local process speaking MCP over stdin/stdout (e.g. `mcp-grafana.exe`).
    Stdio {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env: Vec<KeyValue>,
        #[serde(default)]
        cwd: Option<String>,
    },
    /// Remote server over Streamable HTTP.
    Http {
        url: String,
        /// Sent as `Authorization: Bearer …` (stored as a secret).
        #[serde(default)]
        bearer: Option<String>,
        #[serde(default)]
        headers: Vec<KeyValue>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerConfig {
    #[serde(default)]
    pub id: i64,
    pub name: String,
    pub transport: Transport,
    #[serde(default)]
    pub enabled: bool,
    /// Tool name → policy; missing tools use `Ask`.
    #[serde(default)]
    pub policies: BTreeMap<String, ToolPolicy>,
}

impl ServerConfig {
    pub fn policy(&self, tool: &str) -> ToolPolicy {
        self.policies.get(tool).copied().unwrap_or_default()
    }

    /// Remote servers always send data off the device; the UI shows a badge.
    pub fn is_remote(&self) -> bool {
        matches!(self.transport, Transport::Http { .. })
    }

    /// Short, ASCII prefix used to make tool names unique for the model.
    pub fn slug(&self) -> String {
        let s: String = self
            .name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '_'
                }
            })
            .collect();
        let s = s
            .split('_')
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join("_");
        let s = if s.is_empty() {
            format!("mcp{}", self.id)
        } else {
            s
        };
        s.chars()
            .take(20)
            .collect::<String>()
            .trim_end_matches('_')
            .to_owned()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error(transparent)]
    Db(#[from] DbError),
    #[error("invalid configuration: {0}")]
    Invalid(String),
    #[error("system credential store: {0}")]
    Secret(String),
    #[error("stored configuration is unreadable: {0}")]
    Json(#[from] serde_json::Error),
}

impl From<rusqlite::Error> for ConfigError {
    fn from(e: rusqlite::Error) -> Self {
        ConfigError::Db(DbError::Sql(e))
    }
}

fn secret_entry(server_id: i64, key: &str) -> Result<keyring::Entry, ConfigError> {
    keyring::Entry::new(KEYRING_SERVICE, &format!("{server_id}:{key}"))
        .map_err(|e| ConfigError::Secret(e.to_string()))
}

const BEARER_KEY: &str = "__bearer";

fn store_secret(server_id: i64, key: &str, value: &str) -> Result<(), ConfigError> {
    if value.is_empty() {
        return Ok(()); // keep the stored value (form left blank = unchanged)
    }
    secret_entry(server_id, key)?
        .set_password(value)
        .map_err(|e| ConfigError::Secret(e.to_string()))
}

fn read_secret(server_id: i64, key: &str) -> Result<Option<String>, ConfigError> {
    match secret_entry(server_id, key)?.get_password() {
        Ok(v) => Ok(Some(v)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(ConfigError::Secret(e.to_string())),
    }
}

fn delete_secret(server_id: i64, key: &str) {
    if let Ok(entry) = secret_entry(server_id, key) {
        let _ = entry.delete_credential();
    }
}

/// Removes secret values so the config can be stored or shown in the UI.
pub fn without_secrets(config: &ServerConfig) -> ServerConfig {
    let mut c = config.clone();
    match &mut c.transport {
        Transport::Stdio { env, .. } => env
            .iter_mut()
            .filter(|e| e.secret)
            .for_each(|e| e.value.clear()),
        Transport::Http {
            bearer, headers, ..
        } => {
            if bearer.is_some() {
                *bearer = Some(String::new());
            }
            headers
                .iter_mut()
                .filter(|h| h.secret)
                .for_each(|h| h.value.clear());
        }
    }
    c
}

fn validate(config: &ServerConfig) -> Result<(), ConfigError> {
    if config.name.trim().is_empty() {
        return Err(ConfigError::Invalid("name".into()));
    }
    match &config.transport {
        Transport::Stdio { command, env, .. } => {
            if command.trim().is_empty() {
                return Err(ConfigError::Invalid("command".into()));
            }
            if env
                .iter()
                .any(|e| e.key.trim().is_empty() || e.key.contains('='))
            {
                return Err(ConfigError::Invalid("env".into()));
            }
        }
        Transport::Http { url, headers, .. } => {
            if !(url.starts_with("http://") || url.starts_with("https://")) {
                return Err(ConfigError::Invalid("url".into()));
            }
            if headers
                .iter()
                .any(|h| http::HeaderName::from_bytes(h.key.as_bytes()).is_err())
            {
                return Err(ConfigError::Invalid("headers".into()));
            }
        }
    }
    Ok(())
}

pub struct Store<'a> {
    db: &'a Db,
}

impl<'a> Store<'a> {
    pub fn new(db: &'a Db) -> Self {
        Store { db }
    }

    pub fn list(&self) -> Result<Vec<ServerConfig>, ConfigError> {
        let conn = self.db.conn();
        let mut stmt = conn.prepare("SELECT id, config, enabled FROM mcp_servers ORDER BY id")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, json, enabled) = row?;
            let mut c: ServerConfig = serde_json::from_str(&json)?;
            c.id = id;
            c.enabled = enabled != 0;
            out.push(c);
        }
        Ok(out)
    }

    pub fn get(&self, id: i64) -> Result<Option<ServerConfig>, ConfigError> {
        let row: Option<(String, i64)> = self
            .db
            .conn()
            .query_row(
                "SELECT config, enabled FROM mcp_servers WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(match row {
            Some((json, enabled)) => {
                let mut c: ServerConfig = serde_json::from_str(&json)?;
                c.id = id;
                c.enabled = enabled != 0;
                Some(c)
            }
            None => None,
        })
    }

    /// Inserts (`id == 0`) or updates a server. Secret values go to the
    /// credential store; blank secret fields keep the stored value.
    pub fn save(&self, config: &ServerConfig) -> Result<ServerConfig, ConfigError> {
        validate(config)?;
        let now = now_secs();
        let id = if config.id == 0 {
            let conn = self.db.conn();
            conn.execute(
                "INSERT INTO mcp_servers (name, config, enabled, created_at, updated_at) VALUES (?1, '{}', ?2, ?3, ?3)",
                params![config.name, config.enabled as i64, now],
            )?;
            conn.last_insert_rowid()
        } else {
            config.id
        };
        match &config.transport {
            Transport::Stdio { env, .. } => {
                for e in env.iter().filter(|e| e.secret) {
                    store_secret(id, &e.key, &e.value)?;
                }
            }
            Transport::Http {
                bearer, headers, ..
            } => {
                match bearer {
                    Some(b) => store_secret(id, BEARER_KEY, b)?,
                    None => delete_secret(id, BEARER_KEY),
                }
                for h in headers.iter().filter(|h| h.secret) {
                    store_secret(id, &h.key, &h.value)?;
                }
            }
        }
        let mut stored = without_secrets(config);
        stored.id = id;
        self.db.conn().execute(
            "UPDATE mcp_servers SET name = ?2, config = ?3, enabled = ?4, updated_at = ?5 WHERE id = ?1",
            params![id, stored.name, serde_json::to_string(&stored)?, stored.enabled as i64, now],
        )?;
        tracing::info!(id, name = %stored.name, remote = stored.is_remote(), "MCP server saved");
        Ok(stored)
    }

    pub fn set_enabled(&self, id: i64, enabled: bool) -> Result<(), ConfigError> {
        self.db.conn().execute(
            "UPDATE mcp_servers SET enabled = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, enabled as i64, now_secs()],
        )?;
        Ok(())
    }

    pub fn set_policy(&self, id: i64, tool: &str, policy: ToolPolicy) -> Result<(), ConfigError> {
        if let Some(mut c) = self.get(id)? {
            c.policies.insert(tool.to_owned(), policy);
            self.db.conn().execute(
                "UPDATE mcp_servers SET config = ?2, updated_at = ?3 WHERE id = ?1",
                params![id, serde_json::to_string(&without_secrets(&c))?, now_secs()],
            )?;
        }
        Ok(())
    }

    pub fn delete(&self, id: i64) -> Result<(), ConfigError> {
        if let Some(c) = self.get(id)? {
            match &c.transport {
                Transport::Stdio { env, .. } => env
                    .iter()
                    .filter(|e| e.secret)
                    .for_each(|e| delete_secret(id, &e.key)),
                Transport::Http { headers, .. } => {
                    delete_secret(id, BEARER_KEY);
                    headers
                        .iter()
                        .filter(|h| h.secret)
                        .for_each(|h| delete_secret(id, &h.key));
                }
            }
        }
        self.db
            .conn()
            .execute("DELETE FROM mcp_servers WHERE id = ?1", params![id])?;
        tracing::info!(id, "MCP server deleted");
        Ok(())
    }

    /// The config with secret values filled in from the credential store
    /// (only used to connect; never serialised to the UI).
    pub fn resolved(&self, id: i64) -> Result<Option<ServerConfig>, ConfigError> {
        let Some(mut c) = self.get(id)? else {
            return Ok(None);
        };
        match &mut c.transport {
            Transport::Stdio { env, .. } => {
                for e in env.iter_mut().filter(|e| e.secret) {
                    e.value = read_secret(id, &e.key)?.unwrap_or_default();
                }
            }
            Transport::Http {
                bearer, headers, ..
            } => {
                if bearer.is_some() {
                    *bearer = read_secret(id, BEARER_KEY)?;
                }
                for h in headers.iter_mut().filter(|h| h.secret) {
                    h.value = read_secret(id, &h.key)?.unwrap_or_default();
                }
            }
        }
        Ok(Some(c))
    }
}

/// Parses the common `{"mcpServers": {...}}` format used by other MCP clients.
/// Values of env vars and headers whose names look secret are marked secret.
pub fn import_mcp_servers(json: &str) -> Result<Vec<ServerConfig>, ConfigError> {
    let v: serde_json::Value = serde_json::from_str(json)?;
    let servers = v
        .get("mcpServers")
        .or_else(|| v.get("servers"))
        .and_then(|s| s.as_object())
        .ok_or_else(|| ConfigError::Invalid("mcpServers".into()))?;
    let looks_secret = |k: &str| {
        let k = k.to_lowercase();
        ["token", "key", "secret", "password", "authorization"]
            .iter()
            .any(|s| k.contains(s))
    };
    let mut out = Vec::new();
    for (name, s) in servers {
        let transport = if let Some(url) = s.get("url").and_then(|u| u.as_str()) {
            let headers = s
                .get("headers")
                .and_then(|h| h.as_object())
                .map(|h| {
                    h.iter()
                        .map(|(k, v)| KeyValue {
                            key: k.clone(),
                            value: v.as_str().unwrap_or_default().to_owned(),
                            secret: looks_secret(k),
                        })
                        .collect()
                })
                .unwrap_or_default();
            Transport::Http {
                url: url.to_owned(),
                bearer: None,
                headers,
            }
        } else if let Some(command) = s.get("command").and_then(|c| c.as_str()) {
            Transport::Stdio {
                command: command.to_owned(),
                args: s
                    .get("args")
                    .and_then(|a| a.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default(),
                env: s
                    .get("env")
                    .and_then(|e| e.as_object())
                    .map(|e| {
                        e.iter()
                            .map(|(k, v)| KeyValue {
                                key: k.clone(),
                                value: v.as_str().unwrap_or_default().to_owned(),
                                secret: looks_secret(k),
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                cwd: s.get("cwd").and_then(|c| c.as_str()).map(str::to_owned),
            }
        } else {
            return Err(ConfigError::Invalid(format!("{name}: no command or url")));
        };
        out.push(ServerConfig {
            id: 0,
            name: name.clone(),
            transport,
            enabled: false,
            policies: BTreeMap::new(),
        });
    }
    Ok(out)
}

/// `{"mcpServers": {...}}` export without secret values.
pub fn export_mcp_servers(configs: &[ServerConfig]) -> serde_json::Value {
    let mut servers = serde_json::Map::new();
    for c in configs.iter().map(without_secrets) {
        let entry = match &c.transport {
            Transport::Stdio {
                command,
                args,
                env,
                cwd,
            } => serde_json::json!({
                "command": command,
                "args": args,
                "env": env.iter().map(|e| (e.key.clone(), serde_json::Value::String(e.value.clone()))).collect::<serde_json::Map<_, _>>(),
                "cwd": cwd,
            }),
            Transport::Http { url, headers, .. } => serde_json::json!({
                "url": url,
                "headers": headers.iter().map(|h| (h.key.clone(), serde_json::Value::String(h.value.clone()))).collect::<serde_json::Map<_, _>>(),
            }),
        };
        servers.insert(c.name.clone(), entry);
    }
    serde_json::json!({ "mcpServers": servers })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grafana() -> ServerConfig {
        ServerConfig {
            id: 0,
            name: "Grafana".into(),
            transport: Transport::Stdio {
                command: r"C:\tools\mcp-grafana.exe".into(),
                args: vec![],
                env: vec![
                    KeyValue {
                        key: "GRAFANA_URL".into(),
                        value: "http://localhost:3000".into(),
                        secret: false,
                    },
                    KeyValue {
                        key: "GRAFANA_SERVICE_ACCOUNT_TOKEN".into(),
                        value: "glsa_secret".into(),
                        secret: true,
                    },
                ],
                cwd: None,
            },
            enabled: true,
            policies: BTreeMap::new(),
        }
    }

    #[test]
    fn secrets_are_blanked_for_storage() {
        let stored = without_secrets(&grafana());
        let json = serde_json::to_string(&stored).unwrap();
        assert!(!json.contains("glsa_secret"), "{json}");
        assert!(json.contains("http://localhost:3000"));
    }

    #[test]
    fn validates_configs() {
        let mut c = grafana();
        c.name = " ".into();
        assert!(validate(&c).is_err());
        let http = ServerConfig {
            transport: Transport::Http {
                url: "ftp://x".into(),
                bearer: None,
                headers: vec![],
            },
            ..grafana()
        };
        assert!(validate(&http).is_err());
    }

    #[test]
    fn imports_and_exports_mcp_servers_json() {
        let json = r#"{"mcpServers": {
            "grafana": {"command": "mcp-grafana", "args": [], "env": {"GRAFANA_URL": "http://localhost:3000", "GRAFANA_SERVICE_ACCOUNT_TOKEN": "glsa_x"}},
            "remote": {"url": "https://example.com/mcp", "headers": {"X-Api-Key": "k"}}
        }}"#;
        let servers = import_mcp_servers(json).unwrap();
        assert_eq!(servers.len(), 2);
        let g = servers.iter().find(|s| s.name == "grafana").unwrap();
        let Transport::Stdio { env, .. } = &g.transport else {
            panic!()
        };
        assert!(
            env.iter()
                .find(|e| e.key == "GRAFANA_SERVICE_ACCOUNT_TOKEN")
                .unwrap()
                .secret
        );
        assert!(!env.iter().find(|e| e.key == "GRAFANA_URL").unwrap().secret);
        let out = export_mcp_servers(&servers).to_string();
        assert!(!out.contains("glsa_x") && !out.contains("\"k\""), "{out}");
    }

    #[test]
    fn slugs_are_safe_tool_prefixes() {
        let mut c = grafana();
        c.name = "Grafana (prod) – EU".into();
        assert_eq!(c.slug(), "grafana_prod_eu");
    }

    #[test]
    fn store_roundtrip_without_secrets() {
        let db = Db::open_in_memory().unwrap();
        let store = Store::new(&db);
        let mut c = grafana();
        // no secret values, so the credential store is not touched in tests
        if let Transport::Stdio { env, .. } = &mut c.transport {
            env.retain(|e| !e.secret);
        }
        let saved = store.save(&c).unwrap();
        assert!(saved.id > 0);
        store
            .set_policy(saved.id, "search_dashboards", ToolPolicy::Allow)
            .unwrap();
        let loaded = store.get(saved.id).unwrap().unwrap();
        assert_eq!(loaded.policy("search_dashboards"), ToolPolicy::Allow);
        assert_eq!(loaded.policy("other"), ToolPolicy::Ask);
        store.delete(saved.id).unwrap();
        assert!(store.list().unwrap().is_empty());
    }
}
