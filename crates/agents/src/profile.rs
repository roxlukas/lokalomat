//! Separate profiles (owner decision, ADR 0026): every agent runs with its own
//! settings folder inside the Lokalomat data folder, chosen through the
//! agent's own environment variable, and points at the local server
//! (ADR 0025). The user's own agent configuration is never read or written.
//! The access key goes in an environment variable wherever the agent can
//! read it from there, so no settings file holds it.
//!
//! Droid has no variable for its folder, so (owner decision) Lokalomat adds
//! one "Lokalomat" model to the user's `~/.factory/settings.json`, after a
//! one-time backup, and removes it again when Droid is uninstalled.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

/// Environment variable that carries the access key into config files that
/// interpolate variables (OpenCode, Pi).
pub const KEY_ENV: &str = "LOKALOMAT_API_KEY";

/// What a profile is made from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileContext {
    /// The agent's own settings folder (created if missing).
    pub dir: PathBuf,
    /// `http://127.0.0.1:<port>/v1`.
    pub base_url: String,
    /// The agent's access key (`lk-…`).
    pub key: String,
    /// `<model>:<variant>` as listed by `/v1/models`.
    pub model_id: String,
    pub model_name: String,
    /// Context window the server loads the model with.
    pub context: u32,
    /// The user's home folder (Droid's `~/.factory`).
    pub user_home: Option<PathBuf>,
}

/// The ready profile: environment for the start script and commands to run
/// once before the agent starts (`argv` without the program itself).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Prepared {
    pub env: Vec<(String, String)>,
    pub setup: Vec<Vec<String>>,
    /// The agent's own name for the model (`{model}` in launch arguments).
    pub model_ref: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    Goose,
    OpenCode,
    Pi,
    Cline,
    Hermes,
    OpenClaw,
    Droid,
}

/// Name of the Lubito model in Droid's `customModels`.
pub const DROID_NAME: &str = "Lubito";
/// The name before the rename (ADR 0060): such an entry is replaced too.
const OLD_DROID_NAMES: &[&str] = &["Lokalomat"];

/// A `customModels` entry added by this app, under the current or an old name.
fn is_ours(m: &Value) -> bool {
    m["displayName"] == DROID_NAME || OLD_DROID_NAMES.iter().any(|n| m["displayName"] == *n)
}
/// Backup of the user's Droid settings, made before the first change.
pub const DROID_BACKUP: &str = "settings.json.lokalomat-backup";
/// OpenClaw's sign-in token for its local panel, kept in its profile.
const OPENCLAW_TOKEN_FILE: &str = ".lokalomat-gateway-token";
/// Port of OpenClaw's own gateway in its Lokalomat profile (not its default
/// 18789, so a user's own OpenClaw keeps working).
pub const OPENCLAW_PORT: u16 = 47823;

/// Longest answer an agent asks for (the context window is shared with the prompt).
const MAX_OUTPUT: u32 = 8192;

#[derive(Debug, thiserror::Error)]
pub enum ProfileError {
    #[error("cannot write the agent profile: {0}")]
    Io(#[from] std::io::Error),
    #[error("cannot read the agent profile: {0}")]
    Json(#[from] serde_json::Error),
    #[error("the home folder is unknown")]
    NoHome,
    #[error("no random numbers: {0}")]
    Random(String),
}

impl Profile {
    pub fn for_agent(id: &str) -> Option<Profile> {
        Some(match id {
            "goose" => Profile::Goose,
            "opencode" => Profile::OpenCode,
            "pi" => Profile::Pi,
            "cline" => Profile::Cline,
            "hermes" => Profile::Hermes,
            "openclaw" => Profile::OpenClaw,
            "droid" => Profile::Droid,
            _ => return None,
        })
    }

    /// Writes the agent's settings into `ctx.dir` and returns what the start
    /// script needs. Settings the agent saved itself in its folder are kept;
    /// only the Lokalomat provider and the default model are (re)written.
    pub fn prepare(self, ctx: &ProfileContext) -> Result<Prepared, ProfileError> {
        std::fs::create_dir_all(&ctx.dir)?;
        let dir = ctx.dir.display().to_string();
        let output = MAX_OUTPUT.min(ctx.context / 2).max(1024);
        Ok(match self {
            Profile::Goose => {
                // Goose reads the OpenAI provider from the environment; its
                // config, sessions and memory live under GOOSE_PATH_ROOT.
                let (host, path) = split_base(&ctx.base_url);
                Prepared {
                    env: vec![
                        ("GOOSE_PATH_ROOT".into(), dir),
                        ("GOOSE_PROVIDER".into(), "openai".into()),
                        ("GOOSE_MODEL".into(), ctx.model_id.clone()),
                        ("OPENAI_HOST".into(), host),
                        (
                            "OPENAI_BASE_PATH".into(),
                            format!("{path}/chat/completions"),
                        ),
                        ("OPENAI_API_KEY".into(), ctx.key.clone()),
                        ("GOOSE_CONTEXT_LIMIT".into(), ctx.context.to_string()),
                        ("GOOSE_DISABLE_KEYRING".into(), "true".into()),
                        ("GOOSE_TELEMETRY_ENABLED".into(), "false".into()),
                        ("GOOSE_TELEMETRY_OFF".into(), "true".into()),
                    ],
                    setup: Vec::new(),
                    model_ref: ctx.model_id.clone(),
                }
            }
            Profile::OpenCode => {
                let path = ctx.dir.join("opencode.json");
                let mut cfg = read_json(&path)?;
                cfg["$schema"] = json!("https://opencode.ai/config.json");
                cfg["provider"]["lokalomat"] = json!({
                    "npm": "@ai-sdk/openai-compatible",
                    "name": "Lubito",
                    "options": { "baseURL": ctx.base_url, "apiKey": format!("{{env:{KEY_ENV}}}") },
                    "models": { ctx.model_id.clone(): {
                        "name": ctx.model_name,
                        "tool_call": true,
                        "limit": { "context": ctx.context, "output": output }
                    } }
                });
                cfg["model"] = json!(format!("lokalomat/{}", ctx.model_id));
                cfg["autoupdate"] = json!(false);
                write_json(&path, &cfg)?;
                Prepared {
                    env: vec![
                        ("OPENCODE_CONFIG_DIR".into(), dir),
                        (KEY_ENV.into(), ctx.key.clone()),
                    ],
                    setup: Vec::new(),
                    model_ref: ctx.model_id.clone(),
                }
            }
            Profile::Pi => {
                let models_path = ctx.dir.join("models.json");
                let mut models = read_json(&models_path)?;
                models["providers"]["lokalomat"] = json!({
                    "baseUrl": ctx.base_url,
                    "api": "openai-completions",
                    "apiKey": format!("${{{KEY_ENV}}}"),
                    "models": [{
                        "id": ctx.model_id,
                        "name": ctx.model_name,
                        "contextWindow": ctx.context,
                        "maxTokens": output
                    }]
                });
                write_json(&models_path, &models)?;
                let settings_path = ctx.dir.join("settings.json");
                let mut settings = read_json(&settings_path)?;
                settings["defaultProvider"] = json!("lokalomat");
                settings["defaultModel"] = json!(ctx.model_id);
                write_json(&settings_path, &settings)?;
                Prepared {
                    env: vec![
                        ("PI_CODING_AGENT_DIR".into(), dir),
                        (KEY_ENV.into(), ctx.key.clone()),
                    ],
                    setup: Vec::new(),
                    model_ref: ctx.model_id.clone(),
                }
            }
            Profile::Cline => Prepared {
                // Cline keeps its provider in CLINE_DIR; `cline auth` writes it.
                env: vec![("CLINE_DIR".into(), dir)],
                setup: vec![vec![
                    "auth".into(),
                    "--provider".into(),
                    "openai".into(),
                    "--apikey".into(),
                    ctx.key.clone(),
                    "--modelid".into(),
                    ctx.model_id.clone(),
                    "--baseurl".into(),
                    ctx.base_url.clone(),
                ]],
                model_ref: ctx.model_id.clone(),
            },
            Profile::Hermes => {
                // Hermes resolves `${VAR}` in config.yaml from its own `.env`
                // (its secrets file) when it runs a task, not from the
                // process environment, so the key goes there too.
                set_env_line(&ctx.dir.join(".env"), KEY_ENV, &ctx.key)?;
                Prepared {
                    // HERMES_HOME holds config.yaml, memory and skills; `hermes
                    // config set` writes the provider without touching the rest.
                    env: vec![
                        ("HERMES_HOME".into(), dir),
                        (KEY_ENV.into(), ctx.key.clone()),
                    ],
                    setup: [
                        ("model.provider", "custom".to_owned()),
                        ("model.base_url", ctx.base_url.clone()),
                        ("model.api_key", format!("${{{KEY_ENV}}}")),
                        ("model.default", ctx.model_id.clone()),
                        ("model.context_length", ctx.context.to_string()),
                    ]
                    .into_iter()
                    .map(|(k, v)| vec!["config".into(), "set".into(), k.into(), v])
                    .collect(),
                    model_ref: ctx.model_id.clone(),
                }
            }
            Profile::OpenClaw => {
                let path = ctx.dir.join("openclaw.json");
                let mut cfg = read_json(&path)?;
                let model_ref = format!("lokalomat/{}", ctx.model_id);
                cfg["models"]["mode"] = json!("merge");
                cfg["models"]["providers"]["lokalomat"] = json!({
                    "baseUrl": ctx.base_url,
                    "apiKey": format!("${{{KEY_ENV}}}"),
                    "api": "openai-completions",
                    "timeoutSeconds": 900,
                    "models": [{
                        "id": ctx.model_id,
                        "name": ctx.model_name,
                        // Thinking models (Qwen3.5) send reasoning first;
                        // with `false` OpenClaw treats that as a failed turn.
                        "reasoning": true,
                        "input": ["text"],
                        "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 },
                        "contextWindow": ctx.context,
                        "maxTokens": output
                    }]
                });
                cfg["agents"]["defaults"]["model"]["primary"] = json!(model_ref);
                cfg["agents"]["defaults"]["experimental"]["localModelLean"] = json!(true);
                cfg["gateway"]["mode"] = json!("local");
                cfg["gateway"]["bind"] = json!("loopback");
                cfg["gateway"]["port"] = json!(OPENCLAW_PORT);
                cfg["gateway"]["auth"] =
                    json!({ "mode": "token", "token": "${OPENCLAW_GATEWAY_TOKEN}" });
                cfg["update"]["checkOnStart"] = json!(false);
                cfg["telemetry"]["enabled"] = json!(false);
                write_json(&path, &cfg)?;
                let token = openclaw_token(&ctx.dir)?;
                Prepared {
                    env: vec![
                        ("OPENCLAW_STATE_DIR".into(), dir),
                        ("OPENCLAW_CONFIG_PATH".into(), path.display().to_string()),
                        ("OPENCLAW_GATEWAY_TOKEN".into(), token),
                        (KEY_ENV.into(), ctx.key.clone()),
                        ("OPENCLAW_NO_AUTO_UPDATE".into(), "1".into()),
                        ("DO_NOT_TRACK".into(), "1".into()),
                    ],
                    setup: Vec::new(),
                    model_ref,
                }
            }
            Profile::Droid => {
                let factory = ctx
                    .user_home
                    .as_ref()
                    .ok_or(ProfileError::NoHome)?
                    .join(".factory");
                std::fs::create_dir_all(&factory)?;
                let path = factory.join("settings.json");
                let backup = factory.join(DROID_BACKUP);
                if path.is_file() && !backup.exists() {
                    std::fs::copy(&path, &backup)?;
                }
                let mut cfg = read_json(&path)?;
                let mut models: Vec<Value> = cfg["customModels"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|m| !is_ours(m))
                    .collect();
                let index = models.len();
                models.push(json!({
                    "model": ctx.model_id,
                    "displayName": DROID_NAME,
                    "baseUrl": ctx.base_url,
                    "apiKey": format!("${{{KEY_ENV}}}"),
                    "provider": "generic-chat-completion-api",
                    "maxOutputTokens": output,
                    "maxContextLimit": ctx.context.saturating_sub(output)
                }));
                cfg["customModels"] = json!(models);
                write_json(&path, &cfg)?;
                Prepared {
                    env: vec![
                        (KEY_ENV.into(), ctx.key.clone()),
                        ("FACTORY_DROID_AUTO_UPDATE_ENABLED".into(), "false".into()),
                    ],
                    setup: Vec::new(),
                    // Droid names custom models `custom:<name>-<index>`.
                    model_ref: format!("custom:{DROID_NAME}-{index}"),
                }
            }
        })
    }

    /// Undoes changes outside Lokalomat's folder when the agent is removed:
    /// the Lokalomat model leaves Droid's settings (the backup stays).
    pub fn cleanup(self, user_home: Option<&Path>) -> Result<(), ProfileError> {
        if self != Profile::Droid {
            return Ok(());
        }
        let Some(home) = user_home else {
            return Ok(());
        };
        let path = home.join(".factory").join("settings.json");
        if !path.is_file() {
            return Ok(());
        }
        let mut cfg = read_json(&path)?;
        if let Some(models) = cfg["customModels"].as_array() {
            let kept: Vec<Value> = models.iter().filter(|m| !is_ours(m)).cloned().collect();
            cfg["customModels"] = json!(kept);
            write_json(&path, &cfg)?;
        }
        Ok(())
    }
}

/// Sets `KEY=value` in a dotenv file, keeping its other lines.
fn set_env_line(path: &Path, key: &str, value: &str) -> Result<(), ProfileError> {
    let old = std::fs::read_to_string(path).unwrap_or_default();
    let prefix = format!("{key}=");
    let mut lines: Vec<String> = old
        .lines()
        .filter(|l| !l.trim_start().starts_with(&prefix))
        .map(str::to_owned)
        .collect();
    lines.push(format!("{key}={value}"));
    std::fs::write(path, lines.join("\n") + "\n")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// The panel token: made once, then kept in the profile folder.
fn openclaw_token(dir: &Path) -> Result<String, ProfileError> {
    let path = dir.join(OPENCLAW_TOKEN_FILE);
    if let Ok(t) = std::fs::read_to_string(&path)
        && t.trim().len() >= 32
    {
        return Ok(t.trim().to_owned());
    }
    let mut buf = [0u8; 24];
    getrandom::fill(&mut buf).map_err(|e| ProfileError::Random(e.to_string()))?;
    let token: String = buf.iter().map(|b| format!("{b:02x}")).collect();
    std::fs::write(&path, &token)?;
    Ok(token)
}

/// `http://127.0.0.1:47822/v1` → (`http://127.0.0.1:47822`, `v1`).
fn split_base(base_url: &str) -> (String, String) {
    let trimmed = base_url.trim_end_matches('/');
    let after_scheme = trimmed.find("://").map(|i| i + 3).unwrap_or(0);
    match trimmed[after_scheme..].find('/') {
        Some(i) => (
            trimmed[..after_scheme + i].to_owned(),
            trimmed[after_scheme + i + 1..].to_owned(),
        ),
        None => (trimmed.to_owned(), String::new()),
    }
}

fn read_json(path: &Path) -> Result<Value, ProfileError> {
    match std::fs::read_to_string(path) {
        Ok(text) if !text.trim().is_empty() => {
            let v: Value = serde_json::from_str(&text)?;
            Ok(if v.is_object() { v } else { json!({}) })
        }
        Ok(_) => Ok(json!({})),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(e.into()),
    }
}

fn write_json(path: &Path, value: &Value) -> Result<(), ProfileError> {
    std::fs::write(path, serde_json::to_string_pretty(value)? + "\n")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(dir: &Path) -> ProfileContext {
        ProfileContext {
            dir: dir.to_path_buf(),
            base_url: "http://127.0.0.1:47822/v1".into(),
            key: "lk-abc.secret".into(),
            model_id: "qwen3.5-9b:q6_k".into(),
            model_name: "Qwen3.5 9B Q6_K".into(),
            context: 32768,
            user_home: None,
        }
    }

    fn env<'a>(p: &'a Prepared, k: &str) -> &'a str {
        p.env
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.as_str())
            .unwrap_or("")
    }

    #[test]
    fn base_urls_split_into_host_and_path() {
        assert_eq!(
            split_base("http://127.0.0.1:47822/v1"),
            ("http://127.0.0.1:47822".into(), "v1".into())
        );
        assert_eq!(
            split_base("http://host:1/v1/"),
            ("http://host:1".into(), "v1".into())
        );
        assert_eq!(
            split_base("http://host:1"),
            ("http://host:1".into(), String::new())
        );
    }

    #[test]
    fn goose_uses_only_the_environment() {
        let dir = tempfile::tempdir().unwrap();
        let p = Profile::Goose.prepare(&ctx(dir.path())).unwrap();
        assert_eq!(env(&p, "OPENAI_HOST"), "http://127.0.0.1:47822");
        assert_eq!(env(&p, "OPENAI_BASE_PATH"), "v1/chat/completions");
        assert_eq!(env(&p, "GOOSE_MODEL"), "qwen3.5-9b:q6_k");
        assert_eq!(env(&p, "GOOSE_DISABLE_KEYRING"), "true");
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            0,
            "no files"
        );
    }

    #[test]
    fn opencode_and_pi_keep_the_key_out_of_files_and_keep_user_settings() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("opencode.json"),
            r#"{"theme":"dark","provider":{"mine":{}}}"#,
        )
        .unwrap();
        let p = Profile::OpenCode.prepare(&ctx(dir.path())).unwrap();
        let cfg: Value = serde_json::from_str(
            &std::fs::read_to_string(dir.path().join("opencode.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(cfg["theme"], "dark", "the agent's own settings stay");
        assert!(cfg["provider"]["mine"].is_object());
        assert_eq!(cfg["model"], "lokalomat/qwen3.5-9b:q6_k");
        assert_eq!(
            cfg["provider"]["lokalomat"]["options"]["apiKey"],
            "{env:LOKALOMAT_API_KEY}"
        );
        assert_eq!(
            cfg["provider"]["lokalomat"]["models"]["qwen3.5-9b:q6_k"]["limit"]["output"],
            8192
        );
        assert_eq!(env(&p, KEY_ENV), "lk-abc.secret");

        let pi_dir = tempfile::tempdir().unwrap();
        let p = Profile::Pi.prepare(&ctx(pi_dir.path())).unwrap();
        let models = std::fs::read_to_string(pi_dir.path().join("models.json")).unwrap();
        assert!(!models.contains("lk-abc"), "no key in the file");
        assert!(models.contains("${LOKALOMAT_API_KEY}"));
        let settings: Value = serde_json::from_str(
            &std::fs::read_to_string(pi_dir.path().join("settings.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(settings["defaultProvider"], "lokalomat");
        assert_eq!(
            env(&p, "PI_CODING_AGENT_DIR"),
            pi_dir.path().display().to_string()
        );
    }

    #[test]
    fn hermes_is_set_up_with_config_set() {
        let dir = tempfile::tempdir().unwrap();
        let p = Profile::Hermes.prepare(&ctx(dir.path())).unwrap();
        assert_eq!(env(&p, "HERMES_HOME"), dir.path().display().to_string());
        assert!(p.setup.iter().all(|a| a[0] == "config" && a[1] == "set"));
        let key = p.setup.iter().find(|a| a[2] == "model.api_key").unwrap();
        assert_eq!(key[3], "${LOKALOMAT_API_KEY}", "no key in the file");
        let base = p.setup.iter().find(|a| a[2] == "model.base_url").unwrap();
        assert_eq!(base[3], "http://127.0.0.1:47822/v1");
        // Its secrets file gets the key; its other lines stay.
        std::fs::write(dir.path().join(".env"), "MINE=1\nLOKALOMAT_API_KEY=old\n").unwrap();
        Profile::Hermes.prepare(&ctx(dir.path())).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.path().join(".env")).unwrap(),
            "MINE=1\nLOKALOMAT_API_KEY=lk-abc.secret\n"
        );
    }

    #[test]
    fn openclaw_keeps_its_gateway_on_its_own_port_with_a_stable_token() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("openclaw.json"), r#"{"channels":{"x":1}}"#).unwrap();
        let p = Profile::OpenClaw.prepare(&ctx(dir.path())).unwrap();
        let cfg: Value = serde_json::from_str(
            &std::fs::read_to_string(dir.path().join("openclaw.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(cfg["channels"]["x"], 1, "the agent's own settings stay");
        assert_eq!(cfg["gateway"]["port"], OPENCLAW_PORT);
        assert_eq!(cfg["gateway"]["mode"], "local");
        assert_eq!(
            cfg["agents"]["defaults"]["model"]["primary"],
            "lokalomat/qwen3.5-9b:q6_k"
        );
        assert_eq!(
            cfg["models"]["providers"]["lokalomat"]["apiKey"],
            "${LOKALOMAT_API_KEY}"
        );
        assert_eq!(p.model_ref, "lokalomat/qwen3.5-9b:q6_k");
        let token = env(&p, "OPENCLAW_GATEWAY_TOKEN").to_owned();
        assert_eq!(token.len(), 48);
        let again = Profile::OpenClaw.prepare(&ctx(dir.path())).unwrap();
        assert_eq!(env(&again, "OPENCLAW_GATEWAY_TOKEN"), token);
    }

    #[test]
    fn droid_replaces_the_model_added_under_the_old_name() {
        let home = tempfile::tempdir().unwrap();
        let factory = home.path().join(".factory");
        std::fs::create_dir_all(&factory).unwrap();
        let old = r#"{"customModels":[{"model":"m","displayName":"Mine"},{"model":"x","displayName":"Lokalomat"}]}"#;
        std::fs::write(factory.join("settings.json"), old).unwrap();
        let profile = tempfile::tempdir().unwrap();
        let mut c = ctx(profile.path());
        c.user_home = Some(home.path().to_path_buf());
        let p = Profile::Droid.prepare(&c).unwrap();
        assert_eq!(p.model_ref, "custom:Lubito-1");
        let cfg: Value =
            serde_json::from_str(&std::fs::read_to_string(factory.join("settings.json")).unwrap())
                .unwrap();
        let names: Vec<&str> = cfg["customModels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["displayName"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["Mine", "Lubito"]);
    }

    #[test]
    fn droid_gets_one_lubito_model_after_a_backup_and_loses_it_on_cleanup() {
        let home = tempfile::tempdir().unwrap();
        let factory = home.path().join(".factory");
        std::fs::create_dir_all(&factory).unwrap();
        let mine = r#"{"customModels":[{"model":"m","displayName":"Mine"}],"theme":"x"}"#;
        std::fs::write(factory.join("settings.json"), mine).unwrap();
        let profile = tempfile::tempdir().unwrap();
        let mut c = ctx(profile.path());
        c.user_home = Some(home.path().to_path_buf());
        let p = Profile::Droid.prepare(&c).unwrap();
        let p2 = Profile::Droid.prepare(&c).unwrap();
        assert_eq!(p.model_ref, "custom:Lubito-1");
        assert_eq!(p2.model_ref, "custom:Lubito-1", "replaced, not added twice");
        assert_eq!(
            std::fs::read_to_string(factory.join(DROID_BACKUP)).unwrap(),
            mine
        );
        let read = || -> Value {
            serde_json::from_str(&std::fs::read_to_string(factory.join("settings.json")).unwrap())
                .unwrap()
        };
        let cfg = read();
        assert_eq!(cfg["theme"], "x");
        assert_eq!(cfg["customModels"].as_array().unwrap().len(), 2);
        assert!(!cfg.to_string().contains("lk-abc"), "no key in the file");
        Profile::Droid.cleanup(Some(home.path())).unwrap();
        assert_eq!(read()["customModels"].as_array().unwrap().len(), 1);
        assert!(
            Profile::Droid.prepare(&ctx(profile.path())).is_err(),
            "no home"
        );
    }

    #[test]
    fn cline_is_set_up_with_its_auth_command() {
        let dir = tempfile::tempdir().unwrap();
        let p = Profile::Cline.prepare(&ctx(dir.path())).unwrap();
        assert_eq!(env(&p, "CLINE_DIR"), dir.path().display().to_string());
        assert_eq!(p.setup.len(), 1);
        assert_eq!(p.setup[0][0], "auth");
        assert!(p.setup[0].contains(&"http://127.0.0.1:47822/v1".to_owned()));
    }
}
