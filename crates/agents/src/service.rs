//! Install, uninstall, status and start of agents (ADR 0026).
//!
//! * Binary agents (Goose, OpenCode) are installed like engines: an
//!   [`EngineService`] per manifest downloads the official release, checks its
//!   sha256 and records it, so updates follow the catalogue.
//! * npm agents (Pi, Cline) use a private Node.js (`catalog/engines/node.json`,
//!   checked against nodejs.org's `SHASUMS256.txt`) and install into
//!   `<data>/agents/<id>` with `--prefix`, never globally.
//! * Python agents (Hermes) run from their release source in
//!   `<data>/agents/<id>/src`, with dependencies from the project's own
//!   `uv.lock` installed by the private uv into `<data>/agents/<id>/venv`.
//! * Each agent gets its own profile folder `<data>/agents/profiles/<id>`
//!   ([`crate::profile`]) and starts in a terminal window ([`crate::launch`]).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use lokalsi_core::db::Db;
use lokalsi_engines::install::find_binary;
use lokalsi_engines::manifest::EngineManifest;
use lokalsi_engines::service::{EngineEvents, EngineService, EngineStatus};
use serde::Serialize;

use crate::catalog::{AgentManifest, Catalog, Install};
use crate::launch::{self, StartScript};
use crate::profile::{Profile, ProfileContext};

/// What the UI shows for one agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentStatus {
    pub id: String,
    pub installed: bool,
    /// Installed version (catalogue version once installed).
    pub version: Option<String>,
    pub installing: bool,
    /// `(done, total)` bytes of the current download, when known.
    pub progress: Option<(u64, u64)>,
    /// Last install or start error (short text; details are in the log).
    pub error: Option<String>,
}

pub trait AgentEvents: Send + Sync + 'static {
    fn agent_changed(&self, _status: &AgentStatus) {}
}

/// What starting an agent needs from the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartRequest {
    pub base_url: String,
    pub key: String,
    pub model_id: String,
    pub model_name: String,
    pub context: u32,
    /// Folder the agent works in.
    pub cwd: PathBuf,
}

#[derive(Debug, thiserror::Error)]
pub enum AgentError {
    #[error("unknown agent {0}")]
    Unknown(String),
    #[error("installation failed: {0}")]
    Install(String),
    #[error("the agent is not installed")]
    NotInstalled,
    #[error("setting up the agent failed: {0}")]
    Setup(String),
    #[error(transparent)]
    Profile(#[from] crate::profile::ProfileError),
    #[error(transparent)]
    Launch(#[from] crate::launch::LaunchError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

impl AgentError {
    /// Stable code for the UI (`agents.errors.*`).
    pub fn code(&self) -> &'static str {
        match self {
            AgentError::Unknown(_) => "not_found",
            AgentError::Install(_) => "agent_install_failed",
            AgentError::NotInstalled => "agent_not_installed",
            AgentError::Setup(_) => "agent_setup_failed",
            AgentError::Launch(crate::launch::LaunchError::NoTerminal) => "no_terminal",
            AgentError::Profile(_) | AgentError::Launch(_) | AgentError::Io(_) => {
                "agent_start_failed"
            }
        }
    }
}

#[derive(Debug, Default, Clone)]
struct Runtime {
    installing: bool,
    progress: Option<(u64, u64)>,
    error: Option<String>,
}

/// Marker written after an npm install: which package version is there.
const NPM_MARKER: &str = ".lokalomat-agent.json";

/// Forwards download progress of an agent's engine to the agent's status.
struct ProgressEvents {
    agent: String,
    owner: std::sync::Weak<AgentService>,
}

impl EngineEvents for ProgressEvents {
    fn engine_changed(&self, status: &EngineStatus) {
        if let Some(owner) = self.owner.upgrade() {
            if let Some(p) = status.install_progress
                && let Some(r) = owner.runtime(&self.agent).get_mut(&self.agent)
            {
                r.progress = Some(p);
            }
            owner.notify(&self.agent);
        }
    }
}

pub struct AgentService {
    catalog: Catalog,
    db: Arc<Db>,
    http: reqwest::Client,
    platform: String,
    engines_dir: Mutex<PathBuf>,
    data_dir: Mutex<PathBuf>,
    logs_dir: PathBuf,
    hardware: Mutex<Option<lokalsi_hwprobe::HardwareProfile>>,
    events: Arc<dyn AgentEvents>,
    /// `node`, `goose`, `opencode`, … by engine id.
    engines: Mutex<HashMap<String, Arc<EngineService>>>,
    runtime: Mutex<HashMap<String, Runtime>>,
    /// One install at a time per agent.
    install_lock: tokio::sync::Mutex<()>,
}

impl AgentService {
    pub fn new(
        db: Arc<Db>,
        http: reqwest::Client,
        platform: String,
        engines_dir: PathBuf,
        data_dir: PathBuf,
        logs_dir: PathBuf,
        events: Arc<dyn AgentEvents>,
    ) -> Arc<Self> {
        Arc::new(AgentService {
            catalog: Catalog::embedded(),
            db,
            http,
            platform,
            engines_dir: Mutex::new(engines_dir),
            data_dir: Mutex::new(data_dir),
            logs_dir,
            hardware: Mutex::new(None),
            events,
            engines: Mutex::new(HashMap::new()),
            runtime: Mutex::new(HashMap::new()),
            install_lock: tokio::sync::Mutex::new(()),
        })
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    pub fn set_dirs(&self, engines_dir: PathBuf, data_dir: PathBuf) {
        *lock(&self.engines_dir) = engines_dir.clone();
        *lock(&self.data_dir) = data_dir;
        for e in lock(&self.engines).values() {
            e.set_engines_dir(engines_dir.clone());
        }
    }

    pub fn set_hardware(&self, profile: Option<lokalsi_hwprobe::HardwareProfile>) {
        for e in lock(&self.engines).values() {
            e.set_profile(profile.clone());
        }
        *lock(&self.hardware) = profile;
    }

    fn runtime(&self, id: &str) -> MutexGuard<'_, HashMap<String, Runtime>> {
        let mut map = lock(&self.runtime);
        map.entry(id.to_owned()).or_default();
        map
    }

    fn notify(&self, id: &str) {
        if let Some(s) = self.status(id) {
            self.events.agent_changed(&s);
        }
    }

    fn manifest(&self, id: &str) -> Result<&AgentManifest, AgentError> {
        self.catalog
            .get(id)
            .ok_or_else(|| AgentError::Unknown(id.to_owned()))
    }

    /// The engine service of `engine` (`node`, `goose`, …), made on first use.
    fn engine(
        self: &Arc<Self>,
        engine: &str,
        agent: &str,
    ) -> Result<Arc<EngineService>, AgentError> {
        let mut map = lock(&self.engines);
        if let Some(e) = map.get(engine) {
            return Ok(Arc::clone(e));
        }
        let manifest = EngineManifest::builtin(engine)
            .ok_or_else(|| AgentError::Install(format!("no manifest for {engine}")))?;
        let service = EngineService::new(
            manifest,
            Arc::clone(&self.db),
            self.http.clone(),
            self.platform.clone(),
            lock(&self.engines_dir).clone(),
            &self.logs_dir,
            Arc::new(ProgressEvents {
                agent: agent.to_owned(),
                owner: Arc::downgrade(self),
            }),
        );
        service.set_profile(lock(&self.hardware).clone());
        map.insert(engine.to_owned(), Arc::clone(&service));
        Ok(service)
    }

    /// `<data>/agents/<id>`: where an npm or uv agent is installed.
    fn npm_prefix(&self, id: &str) -> PathBuf {
        lock(&self.data_dir).join("agents").join(id)
    }

    /// `<data>/agents/profiles/<id>`: the agent's own settings folder.
    pub fn profile_dir(&self, id: &str) -> PathBuf {
        lock(&self.data_dir)
            .join("agents")
            .join("profiles")
            .join(id)
    }

    fn npm_installed_version(&self, id: &str) -> Option<String> {
        let text = std::fs::read_to_string(self.npm_prefix(id).join(NPM_MARKER)).ok()?;
        let v: serde_json::Value = serde_json::from_str(&text).ok()?;
        v["version"].as_str().map(str::to_owned)
    }

    pub fn status(&self, id: &str) -> Option<AgentStatus> {
        let manifest = self.catalog.get(id)?;
        let version = match &manifest.install {
            Install::Binary { engine } => lock(&self.engines)
                .get(engine)
                .and_then(|e| e.installed().ok().flatten())
                .map(|i| i.version)
                .or_else(|| installed_engine_version(&self.db, engine)),
            Install::Npm { .. } | Install::Uv { .. } => self.npm_installed_version(id),
        };
        let rt = lock(&self.runtime).get(id).cloned().unwrap_or_default();
        Some(AgentStatus {
            id: id.to_owned(),
            installed: version.is_some(),
            version,
            installing: rt.installing,
            progress: rt.progress,
            error: rt.error,
        })
    }

    pub fn statuses(&self) -> Vec<AgentStatus> {
        self.catalog
            .agents
            .iter()
            .filter_map(|a| self.status(&a.id))
            .collect()
    }

    /// Plug and play: installs the agent (and the private Node.js it needs).
    pub async fn install(self: &Arc<Self>, id: &str) -> Result<(), AgentError> {
        let manifest = self.manifest(id)?.clone();
        let _turn = self.install_lock.lock().await;
        {
            let mut rt = self.runtime(id);
            let r = rt.get_mut(id).expect("entry made");
            r.installing = true;
            r.progress = None;
            r.error = None;
        }
        self.notify(id);
        tracing::info!(agent = %id, "installing agent");
        let result = self.install_inner(&manifest).await;
        {
            let mut rt = self.runtime(id);
            let r = rt.get_mut(id).expect("entry made");
            r.installing = false;
            r.progress = None;
            r.error = result.as_ref().err().map(|e| e.to_string());
        }
        match &result {
            Ok(()) => tracing::info!(agent = %id, "agent installed"),
            Err(e) => tracing::error!(agent = %id, error = %e, "agent installation failed"),
        }
        self.notify(id);
        result
    }

    async fn install_inner(self: &Arc<Self>, m: &AgentManifest) -> Result<(), AgentError> {
        match &m.install {
            Install::Binary { engine } => self
                .engine(engine, &m.id)?
                .ensure_installed()
                .await
                .map_err(|e| AgentError::Install(e.to_string())),
            Install::Uv {
                source,
                sha256,
                version,
                python,
                ..
            } => {
                if self.npm_installed_version(&m.id).as_deref() == Some(version.as_str()) {
                    return Ok(());
                }
                let uv_service = self.engine("uv", &m.id)?;
                uv_service
                    .ensure_installed()
                    .await
                    .map_err(|e| AgentError::Install(e.to_string()))?;
                let uv_dir = uv_service
                    .installed()
                    .ok()
                    .flatten()
                    .ok_or_else(|| AgentError::Install("uv is missing".into()))?
                    .dir;
                let uv = find_binary(&uv_dir, "uv")
                    .ok_or_else(|| AgentError::Install("uv is missing".into()))?;
                let prefix = self.npm_prefix(&m.id);
                if prefix.exists() {
                    // A new version: start from a clean folder.
                    let _ = stop_processes(|exe, _| exe.starts_with(norm_path(&prefix)));
                    std::fs::remove_dir_all(&prefix)?;
                }
                std::fs::create_dir_all(&prefix)?;
                // 1. The release source, checked against the catalogue.
                let archive = prefix.join("source.tar.gz");
                lokalsi_engines::install::download_checked(&self.http, source, &archive, sha256)
                    .await
                    .map_err(|e| AgentError::Install(e.to_string()))?;
                let unpacked = prefix.join("unpacked");
                let (a, u) = (archive.clone(), unpacked.clone());
                tokio::task::spawn_blocking(move || {
                    std::fs::create_dir_all(&u)?;
                    lokalsi_engines::install::unpack_archive(&a, &u)
                        .map_err(|e| std::io::Error::other(e.to_string()))
                })
                .await
                .map_err(|e| AgentError::Install(e.to_string()))??;
                std::fs::remove_file(&archive)?;
                // GitHub archives wrap the source in one folder.
                let top = std::fs::read_dir(&unpacked)?
                    .flatten()
                    .map(|e| e.path())
                    .find(|p| p.is_dir())
                    .ok_or_else(|| AgentError::Install("empty source archive".into()))?;
                std::fs::rename(&top, prefix.join("src"))?;
                std::fs::remove_dir_all(&unpacked)?;
                // 2. Dependencies exactly as locked by the project.
                let log = self.logs_dir.join(format!("agent-{}.log", m.id));
                let out = tokio::process::Command::new(&uv)
                    .args(["sync", "--frozen", "--no-dev", "--python"])
                    .arg(python)
                    .current_dir(prefix.join("src"))
                    .envs(uv_env(&prefix))
                    .stdin(std::process::Stdio::null())
                    .output()
                    .await?;
                write_log(&log, &out);
                if !out.status.success() {
                    return Err(AgentError::Install(last_line(&out.stderr, "uv failed")));
                }
                // The download cache is not needed once the tool is installed.
                let _ = tokio::process::Command::new(&uv)
                    .args(["cache", "clean"])
                    .envs(uv_env(&prefix))
                    .stdin(std::process::Stdio::null())
                    .output()
                    .await;
                std::fs::write(
                    prefix.join(NPM_MARKER),
                    serde_json::json!({ "source": source, "version": version }).to_string(),
                )?;
                Ok(())
            }
            Install::Npm {
                package,
                version,
                allow_scripts,
                ..
            } => {
                if self.npm_installed_version(&m.id).as_deref() == Some(version.as_str()) {
                    return Ok(());
                }
                let node = self.engine("node", &m.id)?;
                node.ensure_installed()
                    .await
                    .map_err(|e| AgentError::Install(e.to_string()))?;
                let node_dir = node
                    .installed()
                    .ok()
                    .flatten()
                    .ok_or_else(|| AgentError::Install("Node.js is missing".into()))?
                    .dir;
                let (node_bin, npm_cli) = node_tools(&node_dir)
                    .ok_or_else(|| AgentError::Install("npm is missing in Node.js".into()))?;
                let prefix = self.npm_prefix(&m.id);
                std::fs::create_dir_all(&prefix)?;
                let spec = format!("{package}@{version}");
                let log = self.logs_dir.join(format!("agent-{}.log", m.id));
                let path = prepend_path(node_bin.parent().unwrap_or(&node_dir));
                if *allow_scripts {
                    // npm 11.16+ runs a package's install scripts only when
                    // allowed, and only through package.json for --prefix.
                    let pj = prefix.join("package.json");
                    let mut v: serde_json::Value = std::fs::read_to_string(&pj)
                        .ok()
                        .and_then(|t| serde_json::from_str(&t).ok())
                        .filter(serde_json::Value::is_object)
                        .unwrap_or_else(|| serde_json::json!({ "private": true }));
                    v["allowScripts"][package.as_str()] = serde_json::json!(true);
                    std::fs::write(&pj, v.to_string())?;
                }
                let mut npm = tokio::process::Command::new(&node_bin);
                npm.arg(&npm_cli)
                    .args(["install", "--prefix"])
                    .arg(&prefix)
                    .args([
                        "--no-fund",
                        "--no-audit",
                        "--loglevel=error",
                        "--save-exact",
                    ]);
                let out = npm
                    .arg(&spec)
                    .env("PATH", path)
                    .stdin(std::process::Stdio::null())
                    .output()
                    .await?;
                write_log(&log, &out);
                if !out.status.success() {
                    return Err(AgentError::Install(last_line(&out.stderr, "npm failed")));
                }
                std::fs::write(
                    prefix.join(NPM_MARKER),
                    serde_json::json!({ "package": package, "version": version }).to_string(),
                )?;
                Ok(())
            }
        }
    }

    /// Removes the agent's program. Its profile (sessions, settings) stays.
    pub async fn uninstall(self: &Arc<Self>, id: &str) -> Result<(), AgentError> {
        let manifest = self.manifest(id)?.clone();
        match &manifest.install {
            Install::Binary { engine } => self
                .engine(engine, id)?
                .uninstall()
                .await
                .map_err(|e| AgentError::Install(e.to_string()))?,
            Install::Npm { .. } | Install::Uv { .. } => {
                let prefix = self.npm_prefix(id);
                // Background helpers (Cline's hub) keep files open.
                let norm = norm_path(&prefix);
                let stopped = stop_processes(|exe, _| exe.starts_with(&norm));
                if stopped > 0 {
                    tracing::info!(agent = %id, stopped, "agent processes stopped before removal");
                    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                }
                if prefix.exists() {
                    std::fs::remove_dir_all(&prefix)?;
                }
            }
        }
        if let Some(profile) = Profile::for_agent(id) {
            profile.cleanup(user_home().as_deref())?;
        }
        tracing::info!(agent = %id, "agent uninstalled");
        self.notify(id);
        Ok(())
    }

    /// The agent's program and the folder put in front of `PATH`.
    fn program(
        self: &Arc<Self>,
        m: &AgentManifest,
    ) -> Result<(PathBuf, Option<PathBuf>), AgentError> {
        match &m.install {
            Install::Binary { engine } => {
                let svc = self.engine(engine, &m.id)?;
                let dir = svc
                    .installed()
                    .ok()
                    .flatten()
                    .ok_or(AgentError::NotInstalled)?
                    .dir;
                let cmd = &svc.manifest().launch.cmd;
                Ok((
                    find_binary(&dir, cmd).ok_or(AgentError::NotInstalled)?,
                    None,
                ))
            }
            Install::Uv { bin, .. } => {
                let venv = self.npm_prefix(&m.id).join("venv");
                let exe = if cfg!(windows) {
                    venv.join("Scripts")
                } else {
                    venv.join("bin")
                }
                .join(lokalsi_engines::install::exe_name(bin));
                if !exe.is_file() {
                    return Err(AgentError::NotInstalled);
                }
                Ok((exe, None))
            }
            Install::Npm { bin, .. } => {
                let shim = self
                    .npm_prefix(&m.id)
                    .join("node_modules")
                    .join(".bin")
                    .join(if cfg!(windows) {
                        format!("{bin}.cmd")
                    } else {
                        bin.clone()
                    });
                if !shim.is_file() {
                    return Err(AgentError::NotInstalled);
                }
                let node_dir = self
                    .engine("node", &m.id)?
                    .installed()
                    .ok()
                    .flatten()
                    .ok_or(AgentError::NotInstalled)?
                    .dir;
                let node_bin = node_tools(&node_dir).ok_or(AgentError::NotInstalled)?.0;
                Ok((shim, node_bin.parent().map(Path::to_path_buf)))
            }
        }
    }

    /// Installs if needed, writes the profile, runs its one-time setup and
    /// opens the agent in a new terminal window. An agent with a web panel
    /// (OpenClaw) is then reached with [`Self::panel_url`].
    pub async fn start(self: &Arc<Self>, id: &str, req: &StartRequest) -> Result<(), AgentError> {
        let manifest = self.manifest(id)?.clone();
        if !self.status(id).is_some_and(|s| s.installed) {
            self.install(id).await?;
        }
        let (program, path_prepend) = self.program(&manifest)?;
        let profile = Profile::for_agent(id).ok_or_else(|| AgentError::Unknown(id.to_owned()))?;
        let dir = self.profile_dir(id);
        let prepared = profile.prepare(&ProfileContext {
            dir: dir.clone(),
            base_url: req.base_url.clone(),
            key: req.key.clone(),
            model_id: req.model_id.clone(),
            model_name: req.model_name.clone(),
            context: req.context,
            user_home: user_home(),
        })?;
        for args in &prepared.setup {
            let mut cmd = setup_command(&program);
            cmd.args(args).envs(prepared.env.iter().cloned());
            if let Some(p) = &path_prepend {
                cmd.env("PATH", prepend_path(p));
            }
            let out = cmd
                .stdin(std::process::Stdio::null())
                .output()
                .await
                .map_err(|e| AgentError::Setup(e.to_string()))?;
            if !out.status.success() {
                let msg: String = String::from_utf8_lossy(&out.stderr)
                    .chars()
                    .take(200)
                    .collect();
                return Err(AgentError::Setup(msg));
            }
        }
        let script = launch::write_script(
            &dir,
            &StartScript {
                title: format!("Lubito – {}", manifest.name),
                program: program.clone(),
                args: fill_all(&manifest.launch.args, "", &prepared.model_ref, req, &dir),
                env: prepared.env.clone(),
                path_prepend: path_prepend.clone(),
                cwd: req.cwd.clone(),
            },
        )?;
        launch::open_terminal(&script, &manifest.name)?;
        tracing::info!(agent = %id, model = %req.model_id, "agent started in a terminal");
        Ok(())
    }

    /// The address of a started agent's web panel with its single-use
    /// sign-in, once the panel answers (OpenClaw's gateway takes minutes to
    /// start the first time). `None` for agents without a panel.
    pub async fn panel_url(
        self: &Arc<Self>,
        id: &str,
        req: &StartRequest,
        timeout: std::time::Duration,
    ) -> Result<Option<String>, AgentError> {
        let manifest = self.manifest(id)?.clone();
        let Some(web) = &manifest.launch.web else {
            return Ok(None);
        };
        let (program, path_prepend) = self.program(&manifest)?;
        let profile = Profile::for_agent(id).ok_or_else(|| AgentError::Unknown(id.to_owned()))?;
        // The same profile as the running agent (its files are rewritten as they are).
        let prepared = profile.prepare(&ProfileContext {
            dir: self.profile_dir(id),
            base_url: req.base_url.clone(),
            key: req.key.clone(),
            model_id: req.model_id.clone(),
            model_name: req.model_name.clone(),
            context: req.context,
            user_home: user_home(),
        })?;
        let deadline = std::time::Instant::now() + timeout;
        let home = format!("http://127.0.0.1:{}/", web.port);
        let ready = |r: &reqwest::Response| r.status().is_success();
        loop {
            let probe = self
                .http
                .get(&home)
                .timeout(std::time::Duration::from_secs(10))
                .send()
                .await;
            if probe.as_ref().is_ok_and(ready) {
                break;
            }
            if std::time::Instant::now() > deadline {
                return Err(AgentError::Setup("the agent's panel did not start".into()));
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        // The address command checks the panel itself; it can still be
        // finishing its start, so try a few times.
        let mut last = String::new();
        for _ in 0..5 {
            let mut cmd = setup_command(&program);
            cmd.args(&web.url_args)
                .envs(prepared.env.iter().cloned())
                .current_dir(&req.cwd)
                .stdin(std::process::Stdio::null())
                .kill_on_drop(true);
            if let Some(p) = &path_prepend {
                cmd.env("PATH", prepend_path(p));
            }
            let out = cmd
                .output()
                .await
                .map_err(|e| AgentError::Setup(e.to_string()))?;
            let text = String::from_utf8_lossy(&out.stdout);
            if let Some(url) = json_field(&text, &web.url_field)
                .filter(|u| u.starts_with("http://127.0.0.1") || u.starts_with("http://localhost"))
            {
                tracing::info!(agent = %id, "agent panel ready");
                return Ok(Some(url));
            }
            last = last_line(&out.stderr, "no panel address");
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        }
        Err(AgentError::Setup(last))
    }
}

impl AgentService {
    /// Runs the agent once without a window on `prompt` (its catalogue
    /// `check` command) and returns its output. Installs it and writes its
    /// profile first, like [`Self::start`].
    pub async fn check(
        self: &Arc<Self>,
        id: &str,
        req: &StartRequest,
        prompt: &str,
        timeout: std::time::Duration,
    ) -> Result<String, AgentError> {
        let manifest = self.manifest(id)?.clone();
        if manifest.launch.check.is_empty() {
            return Err(AgentError::Setup("no check command".into()));
        }
        if !self.status(id).is_some_and(|s| s.installed) {
            self.install(id).await?;
        }
        let (program, path_prepend) = self.program(&manifest)?;
        let profile = Profile::for_agent(id).ok_or_else(|| AgentError::Unknown(id.to_owned()))?;
        let dir = self.profile_dir(id);
        let prepared = profile.prepare(&ProfileContext {
            dir: dir.clone(),
            base_url: req.base_url.clone(),
            key: req.key.clone(),
            model_id: req.model_id.clone(),
            model_name: req.model_name.clone(),
            context: req.context,
            user_home: user_home(),
        })?;
        let mut runs: Vec<Vec<String>> = prepared.setup.clone();
        runs.push(fill_all(
            &manifest.launch.check,
            prompt,
            &prepared.model_ref,
            req,
            &dir,
        ));
        let mut last = String::new();
        for args in runs {
            let mut cmd = setup_command(&program);
            cmd.args(&args)
                .envs(prepared.env.iter().cloned())
                .current_dir(&req.cwd)
                // OpenCode (Bun) takes its folder from PWD, which a parent
                // shell may have set to its own folder.
                .env("PWD", &req.cwd)
                .stdin(std::process::Stdio::null())
                .kill_on_drop(true);
            if let Some(p) = &path_prepend {
                cmd.env("PATH", prepend_path(p));
            }
            let out = tokio::time::timeout(timeout, cmd.output())
                .await
                .map_err(|_| AgentError::Setup("timed out".into()))?
                .map_err(|e| AgentError::Setup(e.to_string()))?;
            last = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            if !out.status.success() {
                return Err(AgentError::Setup(
                    last.chars()
                        .rev()
                        .take(400)
                        .collect::<String>()
                        .chars()
                        .rev()
                        .collect(),
                ));
            }
        }
        Ok(last)
    }
}

impl AgentService {
    /// Stops the agents' background helpers (catalogue `background`), when
    /// Lokalomat exits. Agents the user started in a window keep running.
    pub fn stop_background(&self) -> usize {
        let agents_dir = norm_path(&lock(&self.data_dir).join("agents"));
        let markers: Vec<String> = self
            .catalog
            .agents
            .iter()
            .flat_map(|a| a.launch.background.iter().cloned())
            .collect();
        if markers.is_empty() {
            return 0;
        }
        let n = stop_processes(|exe, args| {
            exe.starts_with(&agents_dir) && args.iter().any(|a| markers.iter().any(|m| a == m))
        });
        if n > 0 {
            tracing::info!(stopped = n, "agent background helpers stopped");
        }
        n
    }
}

/// Replaces `{prompt}`, `{model}`, `{cwd}` and `{profile}` in launch arguments.
fn fill_all(
    args: &[String],
    prompt: &str,
    model: &str,
    req: &StartRequest,
    profile: &Path,
) -> Vec<String> {
    let cwd = req.cwd.display().to_string();
    let profile = profile.display().to_string();
    args.iter()
        .map(|a| {
            a.replace("{model}", model)
                .replace("{cwd}", &cwd)
                .replace("{profile}", &profile)
                // Last: the prompt is free text and may contain braces.
                .replace("{prompt}", prompt)
        })
        .collect()
}

/// `field` of the JSON object in `text` (commands may print lines around it).
fn json_field(text: &str, field: &str) -> Option<String> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    let v: serde_json::Value = serde_json::from_str(text.get(start..=end)?).ok()?;
    v[field].as_str().map(str::to_owned)
}

/// The user's home folder (Droid keeps its settings there).
fn user_home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

/// uv's folders for one agent: the environment, Python and the cache stay
/// inside `prefix`, never in the user's own uv folders.
fn uv_env(prefix: &Path) -> Vec<(String, std::ffi::OsString)> {
    [
        ("UV_PROJECT_ENVIRONMENT", "venv"),
        ("UV_PYTHON_INSTALL_DIR", "python"),
        ("UV_CACHE_DIR", "cache"),
    ]
    .into_iter()
    .map(|(k, d)| (k.to_owned(), prefix.join(d).into_os_string()))
    .chain([
        ("UV_PYTHON_PREFERENCE".to_owned(), "only-managed".into()),
        ("UV_NO_PROGRESS".to_owned(), "1".into()),
    ])
    .collect()
}

fn write_log(path: &Path, out: &std::process::Output) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(
        path,
        [
            out.stdout.as_slice(),
            b"\n--- stderr ---\n",
            out.stderr.as_slice(),
        ]
        .concat(),
    );
}

fn last_line(stderr: &[u8], fallback: &str) -> String {
    String::from_utf8_lossy(stderr)
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or(fallback)
        .chars()
        .take(200)
        .collect()
}

/// A path for prefix comparisons: lower-case on Windows.
fn norm_path(p: &Path) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(p.to_string_lossy().to_lowercase())
    } else {
        p.to_path_buf()
    }
}

/// Kills processes for which `matches(executable, arguments)` is true; returns
/// how many. The executable is passed through [`norm_path`], so compare it
/// with normalised folders.
fn stop_processes(matches: impl Fn(&Path, &[String]) -> bool) -> usize {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let Ok(mut sys) = System::new() else {
        return 0;
    };
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing()
            .with_exe(UpdateKind::Always)
            .with_cmd(UpdateKind::Always),
    );
    let mut stopped = 0;
    for process in sys.processes().values() {
        let args: Vec<String> = process
            .cmd()
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        // The running image, or the program on the command line (the image
        // path changes when its file was deleted while it runs).
        let paths = process
            .exe()
            .map(Path::to_path_buf)
            .into_iter()
            .chain(args.first().map(PathBuf::from));
        let hit = paths.into_iter().any(|p| matches(&norm_path(&p), &args));
        if hit && process.kill() {
            stopped += 1;
        }
    }
    stopped
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Version of an engine recorded in the database (before its service exists).
fn installed_engine_version(db: &Db, engine: &str) -> Option<String> {
    use rusqlite::OptionalExtension;
    db.conn()
        .query_row(
            "SELECT version FROM installed_engines WHERE engine_id = ?1",
            [engine],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .ok()
        .flatten()
}

/// `node` and npm's `npm-cli.js` inside an unpacked Node.js archive.
fn node_tools(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let node = find_binary(dir, "node")?;
    let base = node.parent()?;
    // Windows: <root>/node.exe + <root>/node_modules/npm; Unix: <root>/bin/node + <root>/lib/node_modules/npm.
    let candidates = [
        base.join("node_modules/npm/bin/npm-cli.js"),
        base.join("../lib/node_modules/npm/bin/npm-cli.js"),
    ];
    let npm = candidates.into_iter().find(|p| p.is_file())?;
    Some((node, npm))
}

fn prepend_path(dir: &Path) -> std::ffi::OsString {
    let mut paths = vec![dir.to_path_buf()];
    if let Some(old) = std::env::var_os("PATH") {
        paths.extend(std::env::split_paths(&old));
    }
    std::env::join_paths(paths).unwrap_or_default()
}

/// A setup run of the agent's program; `.cmd` shims need `cmd /c` on Windows.
fn setup_command(program: &Path) -> tokio::process::Command {
    if cfg!(windows)
        && program
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("cmd"))
    {
        let mut c = tokio::process::Command::new("cmd");
        c.arg("/c").arg(program);
        c
    } else {
        tokio::process::Command::new(program)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Quiet;
    impl AgentEvents for Quiet {}

    #[test]
    fn statuses_list_every_catalog_agent_as_not_installed() {
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(Db::open(&dir.path().join("app.db")).unwrap());
        let svc = AgentService::new(
            db,
            reqwest::Client::new(),
            "windows-x64".into(),
            dir.path().join("engines"),
            dir.path().join("data"),
            dir.path().join("logs"),
            Arc::new(Quiet),
        );
        let all = svc.statuses();
        assert_eq!(all.len(), svc.catalog().agents.len());
        assert!(all.iter().all(|s| !s.installed && !s.installing));
        assert!(
            svc.profile_dir("pi").ends_with("agents/profiles/pi")
                || svc.profile_dir("pi").ends_with("agents\\profiles\\pi")
        );
        // An npm marker makes an agent installed.
        let prefix = dir.path().join("data").join("agents").join("pi");
        std::fs::create_dir_all(&prefix).unwrap();
        std::fs::write(prefix.join(NPM_MARKER), r#"{"version":"1.5.2"}"#).unwrap();
        assert_eq!(svc.status("pi").unwrap().version.as_deref(), Some("1.5.2"));
    }

    #[test]
    fn launch_arguments_get_the_model_folder_and_prompt() {
        let req = StartRequest {
            base_url: "http://127.0.0.1:1/v1".into(),
            key: "k".into(),
            model_id: "m:v".into(),
            model_name: "M".into(),
            context: 32768,
            cwd: PathBuf::from("work"),
        };
        let args: Vec<String> = ["exec", "--model", "{model}", "--cwd", "{cwd}", "{prompt}"]
            .map(String::from)
            .to_vec();
        let out = fill_all(
            &args,
            "say {model}",
            "custom:Lokalomat-0",
            &req,
            Path::new("p"),
        );
        assert_eq!(
            out,
            [
                "exec",
                "--model",
                "custom:Lokalomat-0",
                "--cwd",
                "work",
                "say {model}"
            ]
        );
        assert_eq!(
            json_field(
                "note\n{\"browserUrl\":\"http://127.0.0.1:1/#x\"}\n",
                "browserUrl"
            )
            .as_deref(),
            Some("http://127.0.0.1:1/#x")
        );
    }
}
