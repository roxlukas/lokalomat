//! Python engines (ADR 0018): speech synthesis and songs (ADR 0022) in
//! `workers/python-tts`.
//!
//! Plug and play: the first TTS job downloads `uv` (official release, sha256
//! from the manifest), lets it fetch a private Python, creates one environment
//! per engine (`piper` without PyTorch, `chatterbox` with it) under
//! `<engines>/python/` and installs the worker sources embedded in this binary.
//! The user never installs Python. The worker is a FastAPI server on
//! 127.0.0.1 with a random token; it keeps the model loaded and the VRAM
//! scheduler may ask it to unload (ADR 0015).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use lokalsi_core::db::{Db, now_secs};
use lokalsi_hwprobe::{GpuVendor, HardwareProfile};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::{oneshot, watch};
use tokio_util::sync::CancellationToken;

use lokalsi_engines::cli::{self, CliError, CliJob};
use lokalsi_engines::install;
use lokalsi_engines::llama::{free_port, local_client, log_tail, random_token};
use lokalsi_engines::scheduler::Scheduler;
use lokalsi_engines::service::{
    BuildOption, EngineError, EngineEvents, EngineService, EngineState, EngineStatus,
    InstalledBuild, LoadedModel, error_codes,
};
use lokalsi_engines::{Capability, EngineKind};

/// Version of `workers/python-tts` (also in its `pyproject.toml`).
pub const WORKER_VERSION: &str = "0.1.0";
/// Python fetched by `uv` for the environments.
pub const PYTHON_VERSION: &str = "3.11";
/// Longest time a worker may take to answer `/health` after starting.
const START_TIMEOUT: Duration = Duration::from_secs(180);
/// How long a job waits for a worker that is still finishing a cancelled job
/// (a cancelled song is computed to its end).
const BUSY_WAIT: Duration = Duration::from_secs(600);
/// The worker reports `alive` every few seconds while it works. Silent for this
/// long = it hangs. Generous, because loading a model can block Python.
const SILENCE_LIMIT: Duration = Duration::from_secs(600);
/// `stream` error of a worker that went silent; [`PythonEngine::synthesize`]
/// stops the worker.
const SILENT: &str = "silent";

/// Worker sources, written next to the environments before installing.
const WORKER_FILES: &[(&str, &str)] = &[
    (
        "pyproject.toml",
        include_str!("../../../workers/python-tts/pyproject.toml"),
    ),
    (
        "overrides.txt",
        include_str!("../../../workers/python-tts/overrides.txt"),
    ),
    (
        "overrides-ace-step.txt",
        include_str!("../../../workers/python-tts/overrides-ace-step.txt"),
    ),
    (
        "overrides-voxcpm.txt",
        include_str!("../../../workers/python-tts/overrides-voxcpm.txt"),
    ),
    (
        "lokalsi_tts/__init__.py",
        include_str!("../../../workers/python-tts/lokalsi_tts/__init__.py"),
    ),
    (
        "lokalsi_tts/__main__.py",
        include_str!("../../../workers/python-tts/lokalsi_tts/__main__.py"),
    ),
    (
        "lokalsi_tts/server.py",
        include_str!("../../../workers/python-tts/lokalsi_tts/server.py"),
    ),
    (
        "lokalsi_tts/text.py",
        include_str!("../../../workers/python-tts/lokalsi_tts/text.py"),
    ),
    (
        "lokalsi_tts/audio.py",
        include_str!("../../../workers/python-tts/lokalsi_tts/audio.py"),
    ),
    (
        "lokalsi_tts/adapters/__init__.py",
        include_str!("../../../workers/python-tts/lokalsi_tts/adapters/__init__.py"),
    ),
    (
        "lokalsi_tts/adapters/base.py",
        include_str!("../../../workers/python-tts/lokalsi_tts/adapters/base.py"),
    ),
    (
        "lokalsi_tts/adapters/piper.py",
        include_str!("../../../workers/python-tts/lokalsi_tts/adapters/piper.py"),
    ),
    (
        "lokalsi_tts/adapters/chatterbox.py",
        include_str!("../../../workers/python-tts/lokalsi_tts/adapters/chatterbox.py"),
    ),
    (
        "lokalsi_tts/adapters/voxcpm.py",
        include_str!("../../../workers/python-tts/lokalsi_tts/adapters/voxcpm.py"),
    ),
    (
        "lokalsi_tts/adapters/ace_step.py",
        include_str!("../../../workers/python-tts/lokalsi_tts/adapters/ace_step.py"),
    ),
];

/// Short hash of the embedded worker sources: an environment installed from
/// other sources is updated before the next job.
pub fn worker_fingerprint() -> String {
    static FP: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    FP.get_or_init(|| {
        let mut h = Sha256::new();
        for (name, content) in WORKER_FILES {
            h.update(name.as_bytes());
            h.update([0]);
            h.update(content.as_bytes());
        }
        hex::encode(&h.finalize()[..6])
    })
    .clone()
}

/// Version recorded for an installed environment.
pub fn installed_version() -> String {
    format!("{WORKER_VERSION}+{}", worker_fingerprint())
}

/// One environment of the worker = one engine in the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PyEnv {
    Piper,
    Chatterbox,
    /// VoxCPM2 (ADR 0077).
    VoxCpm,
    /// Songs with ACE-Step 1.5 (ADR 0022).
    AceStep,
}

impl PyEnv {
    pub const ALL: [PyEnv; 4] = [
        PyEnv::Piper,
        PyEnv::Chatterbox,
        PyEnv::VoxCpm,
        PyEnv::AceStep,
    ];

    /// Engine id: the `engine` of catalog models and of the engine status.
    pub fn id(self) -> &'static str {
        match self {
            PyEnv::Piper => "piper",
            PyEnv::Chatterbox => "chatterbox",
            PyEnv::VoxCpm => "voxcpm",
            PyEnv::AceStep => "ace-step",
        }
    }

    pub fn from_engine(engine: &str) -> Option<Self> {
        PyEnv::ALL.into_iter().find(|e| e.id() == engine)
    }

    fn name(self) -> &'static str {
        match self {
            PyEnv::Piper => "Piper",
            PyEnv::Chatterbox => "Chatterbox",
            PyEnv::VoxCpm => "VoxCPM",
            PyEnv::AceStep => "ACE-Step",
        }
    }

    fn license(self) -> &'static str {
        match self {
            PyEnv::Piper => "GPL-3.0",
            PyEnv::VoxCpm => "Apache-2.0",
            PyEnv::Chatterbox | PyEnv::AceStep => "MIT",
        }
    }

    fn capabilities(self) -> Vec<Capability> {
        match self {
            PyEnv::Piper => vec![Capability::Tts],
            PyEnv::Chatterbox | PyEnv::VoxCpm => vec![Capability::Tts, Capability::VoiceCloning],
            PyEnv::AceStep => vec![Capability::Music],
        }
    }

    pub fn uses_torch(self) -> bool {
        self != PyEnv::Piper
    }

    /// Makes songs instead of speech.
    pub fn is_music(self) -> bool {
        self == PyEnv::AceStep
    }

    /// Extra `--overrides` file of this environment, next to `overrides.txt`.
    fn extra_overrides(self) -> Option<&'static str> {
        match self {
            PyEnv::VoxCpm => Some("overrides-voxcpm.txt"),
            PyEnv::AceStep => Some("overrides-ace-step.txt"),
            PyEnv::Piper | PyEnv::Chatterbox => None,
        }
    }

    /// Rough download size of a fresh environment, for the build list.
    fn approx_size(self) -> u64 {
        match self {
            PyEnv::Piper => 120 << 20,
            PyEnv::Chatterbox | PyEnv::VoxCpm => 4 << 30,
            PyEnv::AceStep => 6 << 30,
        }
    }

    /// Python check run after installing; prints `device=<cuda|mps|cpu>`.
    fn check(self) -> &'static str {
        match self {
            PyEnv::Piper => "import lokalsi_tts.server, piper; print('device=cpu')",
            PyEnv::Chatterbox => {
                "import lokalsi_tts.server, perth, chatterbox.mtl_tts, torch; \
                 assert perth.PerthImplicitWatermarker is not None, 'watermark missing'; \
                 print('device=' + ('cuda' if torch.cuda.is_available() else 'mps' if torch.backends.mps.is_available() else 'cpu'))"
            }
            PyEnv::VoxCpm => {
                "import lokalsi_tts.server, voxcpm.model.voxcpm2, torch; \
                 print('device=' + ('cuda' if torch.cuda.is_available() else 'mps' if torch.backends.mps.is_available() else 'cpu'))"
            }
            PyEnv::AceStep => {
                "import lokalsi_tts.server, acestep.handler, acestep.llm_inference, acestep.inference, torch; \
                 print('device=' + ('cuda' if torch.cuda.is_available() else 'mps' if torch.backends.mps.is_available() else 'cpu'))"
            }
        }
    }
}

/// PyTorch build for `uv pip install --torch-backend`; `None` = the default
/// index (macOS: MPS wheels from PyPI) or no PyTorch at all.
pub fn torch_backend(
    env: PyEnv,
    platform: &str,
    profile: Option<&HardwareProfile>,
) -> Option<&'static str> {
    if !env.uses_torch() || platform.starts_with("macos") {
        return None;
    }
    // torch 2.6 (pinned by Chatterbox) ships CUDA 11.8, 12.4 and 12.6 builds;
    // CUDA 12.x runs on every driver from 525 on. ACE-Step's torch 2.7/2.10
    // and VoxCPM's 2.7 prefer CUDA 12.8 (drivers from 570, also RTX 50), else 12.6.
    let cu128 = matches!(env, PyEnv::AceStep | PyEnv::VoxCpm);
    let driver = profile.and_then(|p| {
        p.gpus
            .iter()
            .filter(|g| g.vendor == GpuVendor::Nvidia)
            .filter_map(|g| g.driver.as_deref()?.split('.').next()?.parse::<u32>().ok())
            .max()
    });
    Some(match driver {
        Some(d) if d >= 570 && cu128 => "cu128",
        Some(d) if d >= 525 => "cu126",
        Some(_) if cu128 => "cpu",
        Some(d) if d >= 452 => "cu118",
        _ => "cpu",
    })
}

/// `device=cuda` from the check → backend name shown in the UI.
fn backend_from_check(lines: &[String]) -> &'static str {
    match lines
        .iter()
        .rev()
        .find_map(|l| l.trim().strip_prefix("device="))
    {
        Some("cuda") => "cuda",
        Some("mps") => "metal",
        _ => "cpu",
    }
}

/// Progress of `uv pip install` from its plain-text output.
#[derive(Debug, Default)]
struct DownloadTracker {
    announced: HashMap<String, u64>,
    done: u64,
}

impl DownloadTracker {
    /// `Downloading torch (2.4GiB)` / ` Downloaded torch`. Returns the share done.
    fn update(&mut self, line: &str) -> Option<f64> {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("Downloading ") {
            let (name, size) = rest.split_once(" (")?;
            let size = parse_size(size.trim_end_matches(')'))?;
            self.announced.insert(name.to_owned(), size);
        } else {
            let name = line.strip_prefix("Downloaded ")?;
            self.done += self.announced.get(name).copied().unwrap_or(0);
        }
        let total: u64 = self.announced.values().sum();
        (total > 0).then_some(self.done as f64 / total as f64)
    }
}

fn parse_size(s: &str) -> Option<u64> {
    let (num, mult) = if let Some(n) = s.strip_suffix("GiB") {
        (n, 1u64 << 30)
    } else if let Some(n) = s.strip_suffix("MiB") {
        (n, 1 << 20)
    } else if let Some(n) = s.strip_suffix("KiB") {
        (n, 1 << 10)
    } else {
        (s.strip_suffix('B')?, 1)
    };
    Some((num.trim().parse::<f64>().ok()? * mult as f64) as u64)
}

/// Install progress is reported on a 0–1000 scale: uv 0–40, Python 40–100,
/// packages 100–950 (by downloaded bytes), check 950–1000.
const SCALE: u64 = 1000;

#[derive(Debug, Default)]
struct EnvRuntime {
    progress: Option<(u64, u64)>,
    stage: Option<&'static str>,
    cancel: Option<CancellationToken>,
    error: Option<String>,
    size: Option<u64>,
    loaded: Option<LoadedModel>,
    running: bool,
}

/// A running worker process. Dropping it kills the process.
struct Worker {
    port: u16,
    token: String,
    kill: Option<oneshot::Sender<()>>,
    exit: watch::Receiver<Option<Option<i32>>>,
    /// `<model>/<variant>` loaded in the worker (it loads on the first job).
    loaded_key: Option<String>,
}

impl Worker {
    fn alive(&self) -> bool {
        self.exit.borrow().is_none()
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    async fn stop(mut self) {
        if let Some(kill) = self.kill.take() {
            let _ = kill.send(());
        }
        let _ = tokio::time::timeout(Duration::from_secs(10), self.exit.wait_for(|e| e.is_some()))
            .await;
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if let Some(kill) = self.kill.take() {
            let _ = kill.send(());
        }
    }
}

/// One synthesis job for a worker.
#[derive(Debug, Clone, Serialize)]
pub struct SynthRequest {
    /// `<model_id>/<variant_id>`.
    pub model_key: String,
    /// `role → path`.
    pub files: BTreeMap<String, PathBuf>,
    /// Speech: the text. Songs: the lyrics (empty = instrumental).
    pub text: String,
    pub language: String,
    /// Songs: style description; empty for speech.
    pub caption: String,
    pub voice: Option<PathBuf>,
    pub output_wav: PathBuf,
    pub output_mp3: Option<PathBuf>,
    pub software: String,
    pub comment: String,
    pub params: BTreeMap<String, f32>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SynthResult {
    pub duration_ms: u64,
    pub sample_rate: u32,
    pub device: String,
    pub elapsed_ms: u64,
}

/// Events streamed by `/synthesize` (NDJSON).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
enum WorkerEvent {
    /// Still working, nothing new to report.
    Alive,
    Loading,
    Progress {
        value: f64,
    },
    Done(SynthResult),
    Error {
        code: String,
        detail: String,
    },
}

/// What a job sees while the worker runs.
pub enum SynthUpdate {
    /// The model is being loaded (first job, or after unloading).
    Loading,
    Progress(f64),
}

pub type JobError = (&'static str, String);

/// Stable codes from the worker → our codes (`jobs.errors.*`).
fn map_worker_code(code: &str) -> &'static str {
    match code {
        "out_of_memory" => lokalsi_engines::service::job_errors::OUT_OF_MEMORY,
        "model_files_missing" => error_codes::MODEL_FILES,
        "voice_missing" => lokalsi_engines::service::job_errors::VOICE_MISSING,
        "no_result" | "empty" => lokalsi_engines::service::job_errors::NO_RESULT,
        _ => error_codes::ENGINE_ERROR,
    }
}

pub struct PythonEngine {
    db: Arc<Db>,
    /// Requests to the workers; `uv` downloads through its own service.
    local: reqwest::Client,
    platform: String,
    engines_dir: Mutex<PathBuf>,
    log_path: PathBuf,
    events: Arc<dyn EngineEvents>,
    uv: Arc<EngineService>,
    profile: Mutex<Option<HardwareProfile>>,
    envs: Mutex<HashMap<PyEnv, EnvRuntime>>,
    workers: HashMap<PyEnv, tokio::sync::Mutex<Option<Worker>>>,
    install_lock: tokio::sync::Mutex<()>,
    scheduler: Mutex<Option<Arc<Scheduler>>>,
}

impl PythonEngine {
    pub fn new(
        db: Arc<Db>,
        http: reqwest::Client,
        platform: String,
        engines_dir: PathBuf,
        logs_dir: &Path,
        events: Arc<dyn EngineEvents>,
    ) -> Arc<Self> {
        let uv = EngineService::new(
            lokalsi_engines::manifest::EngineManifest::uv(),
            db.clone(),
            http,
            platform.clone(),
            engines_dir.clone(),
            logs_dir,
            events.clone(),
        );
        Arc::new(PythonEngine {
            db,
            local: local_client(),
            platform,
            engines_dir: Mutex::new(engines_dir),
            log_path: logs_dir.join("engine-python-tts.log"),
            events,
            uv,
            profile: Mutex::new(None),
            envs: Mutex::new(
                PyEnv::ALL
                    .into_iter()
                    .map(|e| (e, EnvRuntime::default()))
                    .collect(),
            ),
            workers: PyEnv::ALL
                .into_iter()
                .map(|e| (e, tokio::sync::Mutex::new(None)))
                .collect(),
            install_lock: tokio::sync::Mutex::new(()),
            scheduler: Mutex::new(None),
        })
    }

    fn envs(&self) -> MutexGuard<'_, HashMap<PyEnv, EnvRuntime>> {
        self.envs.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn with_env<R>(&self, env: PyEnv, f: impl FnOnce(&mut EnvRuntime) -> R) -> R {
        let mut envs = self.envs();
        f(envs.entry(env).or_default())
    }

    pub fn set_engines_dir(&self, dir: PathBuf) {
        self.uv.set_engines_dir(dir.clone());
        *self.engines_dir.lock().unwrap_or_else(|p| p.into_inner()) = dir;
    }

    fn engines_dir(&self) -> PathBuf {
        self.engines_dir
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub fn set_profile(&self, profile: Option<HardwareProfile>) {
        self.uv.set_profile(profile.clone());
        *self.profile.lock().unwrap_or_else(|p| p.into_inner()) = profile;
    }

    fn profile(&self) -> Option<HardwareProfile> {
        self.profile
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// `<engines>/python`: Python, the uv cache, worker sources and environments.
    pub fn root(&self) -> PathBuf {
        self.engines_dir().join("python")
    }

    fn env_dir(&self, env: PyEnv) -> PathBuf {
        self.root().join("envs").join(env.id())
    }

    fn src_dir(&self) -> PathBuf {
        self.root()
            .join(format!("worker-{WORKER_VERSION}-{}", worker_fingerprint()))
    }

    pub fn log_path(&self) -> &Path {
        &self.log_path
    }

    /// The scheduler may unload a loaded model (least recently used first).
    pub fn set_scheduler(self: &Arc<Self>, scheduler: Arc<Scheduler>) {
        for env in PyEnv::ALL {
            let weak = Arc::downgrade(self);
            scheduler.register_evictor(
                env.id(),
                Arc::new(move || {
                    let weak = weak.clone();
                    Box::pin(async move {
                        match weak.upgrade() {
                            Some(s) => s.unload(env).await,
                            None => false,
                        }
                    })
                }),
            );
        }
        *self.scheduler.lock().unwrap_or_else(|p| p.into_inner()) = Some(scheduler);
    }

    fn scheduler(&self) -> Option<Arc<Scheduler>> {
        self.scheduler
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    // --- status ----------------------------------------------------------------------

    pub fn installed(&self, env: PyEnv) -> Option<InstalledBuild> {
        self.db
            .conn()
            .query_row(
                "SELECT build_id, version, backend, dir, installed_at FROM installed_engines WHERE engine_id = ?1",
                params![env.id()],
                |r| {
                    Ok(InstalledBuild {
                        build_id: r.get(0)?,
                        version: r.get(1)?,
                        backend: r.get(2)?,
                        dir: PathBuf::from(r.get::<_, String>(3)?),
                        installed_at: r.get(4)?,
                    })
                },
            )
            .optional()
            .ok()
            .flatten()
            .filter(|i| python_exe(&i.dir).is_file())
    }

    /// Installed with the worker sources of this build.
    pub fn is_current(&self, env: PyEnv) -> bool {
        self.installed(env)
            .is_some_and(|i| i.version == installed_version())
    }

    pub fn status(&self, env: PyEnv) -> EngineStatus {
        let installed = self.installed(env);
        let profile = self.profile();
        let backend = torch_backend(env, &self.platform, profile.as_ref());
        let rt = self.with_env(env, |rt| {
            (
                rt.progress,
                rt.stage,
                rt.error.clone(),
                rt.size,
                rt.loaded.clone(),
                rt.running,
            )
        });
        let (progress, stage, error, size, loaded, running) = rt;
        let state = if progress.is_some() {
            EngineState::Installing
        } else if installed.is_none() {
            EngineState::NotInstalled
        } else if running {
            EngineState::Running
        } else {
            EngineState::Stopped
        };
        let available = !self
            .uv
            .manifest()
            .builds_for(&self.platform, None)
            .is_empty();
        EngineStatus {
            id: env.id().into(),
            name: env.name().into(),
            version: WORKER_VERSION.into(),
            capabilities: env.capabilities(),
            license: env.license().into(),
            state,
            update_available: installed
                .as_ref()
                .is_some_and(|i| i.version != installed_version()),
            installed,
            builds: if available {
                vec![BuildOption {
                    id: backend.unwrap_or("default").into(),
                    backend: match backend {
                        Some(b) if b.starts_with("cu") => "cuda".into(),
                        None if env.uses_torch() => "metal".into(),
                        _ => "cpu".into(),
                    },
                    size: env.approx_size(),
                    recommended: true,
                }]
            } else {
                vec![]
            },
            install_progress: progress,
            loaded,
            error,
            log_path: self.log_path.clone(),
            kind: EngineKind::Python,
            stage: stage.map(str::to_owned),
            disk_size: size,
        }
    }

    pub fn statuses(&self) -> Vec<EngineStatus> {
        PyEnv::ALL.into_iter().map(|e| self.status(e)).collect()
    }

    fn notify(&self, env: PyEnv) {
        self.events.engine_changed(&self.status(env));
    }

    /// Computes the size of installed environments (slow for PyTorch: run in
    /// the background).
    pub async fn refresh_sizes(self: &Arc<Self>) {
        for env in PyEnv::ALL {
            let Some(installed) = self.installed(env) else {
                continue;
            };
            let dir = installed.dir.clone();
            let size = tokio::task::spawn_blocking(move || dir_size(&dir))
                .await
                .unwrap_or(0);
            self.with_env(env, |rt| rt.size = Some(size));
            self.notify(env);
        }
    }

    // --- installation ----------------------------------------------------------------

    /// Plug and play: installs or updates the environment before a job.
    pub async fn ensure_installed(self: &Arc<Self>, env: PyEnv) -> Result<(), EngineError> {
        if self.is_current(env) {
            return Ok(());
        }
        let _lock = self.install_lock.lock().await;
        if self.is_current(env) {
            return Ok(());
        }
        tracing::info!(
            engine = env.id(),
            "python environment missing or outdated, installing"
        );
        self.install_locked(env, false).await
    }

    /// Installs (or with `repair`, rebuilds from scratch) an environment.
    pub async fn install(self: &Arc<Self>, env: PyEnv, repair: bool) -> Result<(), EngineError> {
        let _lock = self.install_lock.lock().await;
        self.install_locked(env, repair).await
    }

    pub fn cancel_install(&self, env: PyEnv) {
        if let Some(c) = self.with_env(env, |rt| rt.cancel.clone()) {
            c.cancel();
        }
    }

    fn set_progress(&self, env: PyEnv, stage: &'static str, done: u64) {
        self.with_env(env, |rt| {
            rt.stage = Some(stage);
            rt.progress = Some((done.min(SCALE), SCALE));
        });
        self.notify(env);
    }

    fn uv_env(&self) -> Vec<(String, String)> {
        let root = self.root();
        let path = |p: PathBuf| p.to_string_lossy().into_owned();
        vec![
            ("UV_CACHE_DIR".into(), path(root.join("cache"))),
            ("UV_PYTHON_INSTALL_DIR".into(), path(root.join("python"))),
            ("UV_PYTHON_PREFERENCE".into(), "only-managed".into()),
            ("UV_NO_CONFIG".into(), "1".into()),
            ("NO_COLOR".into(), "1".into()),
            // Never pick up a virtual environment the user has activated.
            ("VIRTUAL_ENV".into(), String::new()),
        ]
    }

    async fn run_uv(
        &self,
        uv: &Path,
        args: Vec<String>,
        cancel: &CancellationToken,
        on_line: &mut (dyn FnMut(&str) + Send),
    ) -> Result<(), EngineError> {
        let root = self.root();
        let mut job = CliJob::new(uv, args, &root, &self.log_path);
        job.env = self.uv_env();
        cli::run(&job, cancel, on_line).await.map_err(setup_err)
    }

    async fn install_locked(self: &Arc<Self>, env: PyEnv, repair: bool) -> Result<(), EngineError> {
        let cancel = CancellationToken::new();
        self.with_env(env, |rt| {
            rt.cancel = Some(cancel.clone());
            rt.error = None;
        });
        self.set_progress(env, "uv", 0);
        self.stop_worker(env).await;
        let started = Instant::now();
        let result = self.install_steps(env, repair, &cancel).await;
        self.with_env(env, |rt| {
            rt.progress = None;
            rt.stage = None;
            rt.cancel = None;
        });
        match &result {
            Ok(size) => {
                tracing::info!(
                    engine = env.id(),
                    size_mb = size >> 20,
                    elapsed_s = started.elapsed().as_secs(),
                    "python environment ready"
                );
                self.with_env(env, |rt| rt.size = Some(*size));
            }
            Err(e) => {
                tracing::error!(engine = env.id(), error = %e, "python environment installation failed");
                let cancelled = cancel.is_cancelled();
                self.with_env(env, |rt| {
                    rt.error = (!cancelled).then(|| e.to_string());
                });
            }
        }
        self.notify(env);
        result.map(|_| ())
    }

    async fn install_steps(
        self: &Arc<Self>,
        env: PyEnv,
        repair: bool,
        cancel: &CancellationToken,
    ) -> Result<u64, EngineError> {
        // 1. uv itself (official release, checksum from the manifest).
        self.uv.set_engines_dir(self.engines_dir());
        tokio::select! {
            r = self.uv.ensure_installed() => r?,
            _ = cancel.cancelled() => return Err(EngineError::Setup("cancelled".into())),
        }
        let uv_dir = self.uv.installed()?.ok_or(EngineError::NotInstalled)?.dir;
        let uv = install::find_binary(&uv_dir, "uv").ok_or(EngineError::NotInstalled)?;
        self.set_progress(env, "python", 40);

        // 2. Worker sources of this build.
        let src = self.src_dir();
        let root = self.root();
        tokio::task::spawn_blocking({
            let src = src.clone();
            move || write_sources(&src)
        })
        .await
        .map_err(|e| EngineError::Setup(e.to_string()))??;
        std::fs::create_dir_all(root.join("work"))?;

        // 3. A private Python and a fresh environment.
        let env_dir = self.env_dir(env);
        self.run_uv(
            &uv,
            vec!["python".into(), "install".into(), PYTHON_VERSION.into()],
            cancel,
            &mut |_| {},
        )
        .await?;
        if repair && env_dir.exists() {
            tracing::info!(engine = env.id(), "repair: removing the environment");
            remove_dir(&env_dir).await?;
        }
        if !python_exe(&env_dir).is_file() {
            self.run_uv(
                &uv,
                vec![
                    "venv".into(),
                    env_dir.to_string_lossy().into_owned(),
                    "--python".into(),
                    PYTHON_VERSION.into(),
                ],
                cancel,
                &mut |_| {},
            )
            .await?;
        }
        self.set_progress(env, "packages", 100);

        // 4. Packages (PyTorch build chosen for this hardware).
        let profile = self.profile();
        let backend = torch_backend(env, &self.platform, profile.as_ref());
        let mut args = vec![
            "pip".into(),
            "install".into(),
            "--python".into(),
            env_dir.to_string_lossy().into_owned(),
            format!("{}[{}]", src.to_string_lossy(), env.id()),
            "--overrides".into(),
            src.join("overrides.txt").to_string_lossy().into_owned(),
        ];
        if let Some(extra) = env.extra_overrides() {
            args.extend([
                "--overrides".into(),
                src.join(extra).to_string_lossy().into_owned(),
            ]);
        }
        if let Some(b) = backend {
            args.extend(["--torch-backend".into(), b.into()]);
        }
        if repair {
            args.extend(["--reinstall".into(), "--refresh".into()]);
        } else {
            args.extend(["--reinstall-package".into(), "lokalsi-tts".into()]);
        }
        tracing::info!(engine = env.id(), torch = ?backend, repair, "installing python packages");
        let mut tracker = DownloadTracker::default();
        let this = Arc::clone(self);
        let mut last = Instant::now();
        self.run_uv(&uv, args, cancel, &mut |line| {
            if let Some(share) = tracker.update(line)
                && last.elapsed() > Duration::from_millis(300)
            {
                last = Instant::now();
                this.set_progress(env, "packages", 100 + (share * 850.0) as u64);
            }
        })
        .await?;
        self.set_progress(env, "verify", 950);

        // 5. Check that it imports and see which device PyTorch finds.
        let python = python_exe(&env_dir);
        let mut lines = Vec::new();
        let mut job = CliJob::new(
            &python,
            vec![
                "-W".into(),
                "ignore".into(),
                "-c".into(),
                env.check().into(),
            ],
            &root,
            &self.log_path,
        );
        job.env = worker_env();
        cli::run(&job, cancel, &mut |l| lines.push(l.to_owned()))
            .await
            .map_err(setup_err)?;
        let detected = backend_from_check(&lines);
        tracing::info!(
            engine = env.id(),
            backend = detected,
            "python environment checked"
        );

        self.db.conn().execute(
            "INSERT INTO installed_engines (engine_id, build_id, version, backend, dir, installed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(engine_id) DO UPDATE SET build_id = excluded.build_id, version = excluded.version,
                backend = excluded.backend, dir = excluded.dir, installed_at = excluded.installed_at",
            params![
                env.id(),
                backend.unwrap_or("default"),
                installed_version(),
                detected,
                env_dir.to_string_lossy(),
                now_secs()
            ],
        )?;
        remove_old_sources(&root, &src);
        let size = tokio::task::spawn_blocking(move || dir_size(&env_dir))
            .await
            .unwrap_or(0);
        Ok(size)
    }

    /// Removes the environment ("Odinstaluj"). Python and the download cache
    /// go too when no environment is left.
    pub async fn uninstall(&self, env: PyEnv) -> Result<(), EngineError> {
        self.stop_worker(env).await;
        let dir = self.env_dir(env);
        if dir.exists() {
            remove_dir(&dir).await?;
        }
        self.db.conn().execute(
            "DELETE FROM installed_engines WHERE engine_id = ?1",
            params![env.id()],
        )?;
        self.with_env(env, |rt| {
            rt.size = None;
            rt.error = None;
        });
        if PyEnv::ALL.iter().all(|e| self.installed(*e).is_none()) {
            let root = self.root();
            for sub in ["cache", "python"] {
                let _ = remove_dir(&root.join(sub)).await;
            }
        }
        tracing::info!(engine = env.id(), "python environment removed");
        self.notify(env);
        Ok(())
    }

    // --- worker ---------------------------------------------------------------------

    async fn start_worker(&self, env: PyEnv) -> Result<Worker, JobError> {
        let installed = self
            .installed(env)
            .ok_or((error_codes::ENGINE_MISSING, String::new()))?;
        let python = python_exe(&installed.dir);
        let port = free_port().map_err(|e| (error_codes::ENGINE_START, e.to_string()))?;
        let token = random_token();
        let work = self.root().join("work");
        std::fs::create_dir_all(&work).map_err(|e| (error_codes::ENGINE_START, e.to_string()))?;
        if let Some(parent) = self.log_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let open_log = || {
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.log_path)
        };
        let log = open_log().map_err(|e| (error_codes::ENGINE_START, e.to_string()))?;
        let log_err = log
            .try_clone()
            .map_err(|e| (error_codes::ENGINE_START, e.to_string()))?;
        let mut args = vec![
            "-W".to_owned(),
            "ignore".into(),
            "-m".into(),
            "lokalsi_tts".into(),
            "--engine".into(),
            env.id().into(),
            "--port".into(),
            port.to_string(),
            // The worker exits when this pipe closes, so a crashed or killed
            // app never leaves a model behind in RAM and VRAM.
            "--exit-with-stdin".into(),
        ];
        if tracing::enabled!(tracing::Level::DEBUG) {
            args.push("--verbose".into());
        }
        let mut cmd = tokio::process::Command::new(&python);
        cmd.args(&args)
            .envs(worker_env())
            .env("LOKALSI_TTS_TOKEN", &token)
            .current_dir(&work)
            .stdin(Stdio::piped())
            .stdout(Stdio::from(log))
            .stderr(Stdio::from(log_err))
            .kill_on_drop(true);
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        tracing::info!(engine = env.id(), port, "starting python worker");
        let mut child = cmd
            .spawn()
            .map_err(|e| (error_codes::ENGINE_START, e.to_string()))?;
        let pid = child.id();
        let lifeline = child.stdin.take();
        let (kill_tx, kill_rx) = oneshot::channel::<()>();
        let (exit_tx, exit_rx) = watch::channel::<Option<Option<i32>>>(None);
        let engine_id = env.id();
        tokio::spawn(async move {
            let code = tokio::select! {
                status = child.wait() => {
                    let code = status.ok().and_then(|s| s.code());
                    tracing::warn!(engine = engine_id, ?pid, ?code, "python worker exited");
                    code
                }
                _ = kill_rx => {
                    drop(lifeline);
                    let _ = child.kill().await;
                    tracing::info!(engine = engine_id, ?pid, "python worker stopped");
                    None
                }
            };
            let _ = exit_tx.send(Some(code));
        });
        let worker = Worker {
            port,
            token,
            kill: Some(kill_tx),
            exit: exit_rx,
            loaded_key: None,
        };
        let deadline = Instant::now() + START_TIMEOUT;
        loop {
            if !worker.alive() {
                let tail = log_tail(&self.log_path, 12);
                tracing::error!(engine = env.id(), log = %tail, "python worker failed to start");
                return Err((error_codes::ENGINE_START, last_line(&tail)));
            }
            if Instant::now() > deadline {
                return Err((error_codes::ENGINE_START, "worker did not answer".into()));
            }
            if let Ok(resp) = self
                .local
                .get(worker.url("/health"))
                .bearer_auth(&worker.token)
                .timeout(Duration::from_secs(2))
                .send()
                .await
                && resp.status().is_success()
            {
                tracing::info!(engine = env.id(), port, "python worker ready");
                self.with_env(env, |rt| rt.running = true);
                self.notify(env);
                return Ok(worker);
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    }

    pub async fn stop_worker(&self, env: PyEnv) {
        let worker = self.workers[&env].lock().await.take();
        if let Some(w) = worker {
            w.stop().await;
        }
        self.after_worker_gone(env);
    }

    fn after_worker_gone(&self, env: PyEnv) {
        let had_model = self.with_env(env, |rt| {
            rt.running = false;
            rt.loaded.take().is_some()
        });
        if had_model && let Some(s) = self.scheduler() {
            s.resident_unloaded(env.id());
        }
        self.notify(env);
    }

    pub async fn stop_all(&self) {
        for env in PyEnv::ALL {
            self.stop_worker(env).await;
        }
    }

    /// Frees the model (scheduler, "Zwolnij"). False while it is speaking.
    pub async fn unload(&self, env: PyEnv) -> bool {
        let Ok(mut slot) = self.workers[&env].try_lock() else {
            tracing::debug!(engine = env.id(), "worker busy, not unloading");
            return false;
        };
        let Some(worker) = slot.as_mut() else {
            return true;
        };
        let ok = self
            .local
            .post(worker.url("/unload"))
            .bearer_auth(&worker.token)
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .ok()
            .filter(|r| r.status().is_success());
        let unloaded = match ok {
            Some(resp) => resp
                .json::<serde_json::Value>()
                .await
                .ok()
                .and_then(|v| v["unloaded"].as_bool())
                .unwrap_or(false),
            None => {
                // Not answering: stop the process, which frees everything.
                if let Some(w) = slot.take() {
                    w.stop().await;
                }
                true
            }
        };
        if unloaded {
            if let Some(w) = slot.as_mut() {
                w.loaded_key = None;
            }
            self.with_env(env, |rt| rt.loaded = None);
            if let Some(s) = self.scheduler() {
                s.resident_unloaded(env.id());
            }
            tracing::info!(engine = env.id(), "model unloaded from the worker");
            self.notify(env);
        }
        unloaded
    }

    /// Runs one synthesis. `memory_mb` is the GPU memory the model needs (0 on CPU).
    #[allow(clippy::too_many_arguments)]
    pub async fn synthesize(
        &self,
        env: PyEnv,
        req: &SynthRequest,
        model_name: &str,
        memory_mb: u64,
        cancel: &CancellationToken,
        on_update: &mut (dyn FnMut(SynthUpdate) + Send),
    ) -> Result<SynthResult, JobError> {
        let mut slot = tokio::select! {
            s = self.workers[&env].lock() => s,
            _ = cancel.cancelled() => return Err((error_codes::INTERRUPTED, "cancelled".into())),
        };
        if slot.as_ref().is_some_and(|w| !w.alive()) {
            *slot = None;
            self.after_worker_gone(env);
        }
        if slot.is_none() {
            *slot = Some(self.start_worker(env).await?);
        }
        let needs_load =
            slot.as_ref().and_then(|w| w.loaded_key.as_deref()) != Some(&req.model_key);
        if needs_load && memory_mb > 0 {
            // Another model of this worker is replaced; others may have to go.
            if let Some(s) = self.scheduler() {
                s.resident_unloaded(env.id());
                if s.make_room(memory_mb, env.id(), true, cancel)
                    .await
                    .is_none()
                {
                    return Err((error_codes::INTERRUPTED, "cancelled".into()));
                }
            }
        }
        let deadline = Instant::now() + BUSY_WAIT;
        loop {
            let worker = slot.as_mut().expect("worker started");
            let outcome = self
                .stream(worker, req, SILENCE_LIMIT, cancel, on_update)
                .await;
            match outcome {
                Err((code, _)) if code == "busy" && Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    continue;
                }
                Ok(result) => {
                    worker.loaded_key = Some(req.model_key.clone());
                    let loaded = LoadedModel {
                        model_id: req.model_key.split('/').next().unwrap_or_default().into(),
                        variant_id: req.model_key.split('/').nth(1).unwrap_or_default().into(),
                        name: model_name.into(),
                        memory_estimate_mb: memory_mb,
                        since: now_secs(),
                        ctx: 0,
                        kv_compact: false,
                    };
                    self.with_env(env, |rt| rt.loaded = Some(loaded));
                    if let Some(s) = self.scheduler()
                        && memory_mb > 0
                    {
                        if needs_load {
                            s.resident_loaded(env.id(), model_name, memory_mb);
                        } else {
                            s.touch(env.id());
                        }
                    }
                    self.notify(env);
                    return Ok(result);
                }
                Err((code, detail)) if code == SILENT => {
                    tracing::error!(engine = env.id(), detail = %detail, "python worker hangs, stopping it");
                    if let Some(w) = slot.take() {
                        w.stop().await;
                    }
                    self.after_worker_gone(env);
                    return Err((error_codes::ENGINE_CRASHED, detail));
                }
                Err(e) => {
                    if !worker.alive() {
                        *slot = None;
                        self.after_worker_gone(env);
                        let tail = log_tail(&self.log_path, 20);
                        let lower = tail.to_lowercase();
                        if lower.contains("out of memory") || lower.contains("memoryerror") {
                            return Err((
                                lokalsi_engines::service::job_errors::OUT_OF_MEMORY,
                                last_line(&tail),
                            ));
                        }
                        return Err((error_codes::ENGINE_CRASHED, last_line(&tail)));
                    }
                    let code = if e.0 == "busy" {
                        error_codes::ENGINE_ERROR
                    } else {
                        e.0
                    };
                    return Err((code, e.1));
                }
            }
        }
    }

    /// POST `/synthesize` and follow its event stream. `Err(("busy", _))`
    /// when the worker is still finishing an earlier (cancelled) job,
    /// `Err((SILENT, _))` when nothing came for `silence`.
    async fn stream(
        &self,
        worker: &Worker,
        req: &SynthRequest,
        silence: Duration,
        cancel: &CancellationToken,
        on_update: &mut (dyn FnMut(SynthUpdate) + Send),
    ) -> Result<SynthResult, JobError> {
        let silent = |_| {
            (
                SILENT,
                format!("no sign of life for {} s", silence.as_secs()),
            )
        };
        let send = self
            .local
            .post(worker.url("/synthesize"))
            .bearer_auth(&worker.token)
            .json(req)
            .send();
        let resp = tokio::select! {
            r = tokio::time::timeout(silence, send) => r
                .map_err(silent)?
                .map_err(|e| (error_codes::ENGINE_ERROR, e.to_string()))?,
            _ = cancel.cancelled() => return Err((error_codes::INTERRUPTED, "cancelled".into())),
        };
        if !resp.status().is_success() {
            return Err((
                error_codes::ENGINE_ERROR,
                format!("worker returned HTTP {}", resp.status().as_u16()),
            ));
        }
        let mut stream = resp.bytes_stream();
        let mut buf: Vec<u8> = Vec::new();
        loop {
            let chunk = tokio::select! {
                c = tokio::time::timeout(silence, stream.next()) => c.map_err(silent)?,
                _ = cancel.cancelled() => {
                    tracing::info!("synthesis cancelled; the worker stops after the current piece");
                    return Err((error_codes::INTERRUPTED, "cancelled".into()));
                }
            };
            let Some(chunk) = chunk else {
                return Err((
                    error_codes::ENGINE_CRASHED,
                    "the worker stopped answering".into(),
                ));
            };
            buf.extend_from_slice(
                &chunk.map_err(|e| (error_codes::ENGINE_CRASHED, e.to_string()))?,
            );
            while let Some(pos) = buf.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = buf.drain(..=pos).collect();
                let Ok(event) = serde_json::from_slice::<WorkerEvent>(&line) else {
                    continue;
                };
                match event {
                    WorkerEvent::Alive => {}
                    WorkerEvent::Loading => on_update(SynthUpdate::Loading),
                    WorkerEvent::Progress { value } => on_update(SynthUpdate::Progress(value)),
                    WorkerEvent::Done(result) => return Ok(result),
                    WorkerEvent::Error { code, detail } if code == "busy" => {
                        return Err(("busy", detail));
                    }
                    WorkerEvent::Error { code, detail } => {
                        tracing::warn!(code = %code, detail = %detail, "worker reported an error");
                        return Err((map_worker_code(&code), detail));
                    }
                }
            }
        }
    }
}

/// Environment for the worker and the install check: offline, unbuffered UTF-8,
/// no user site-packages.
fn worker_env() -> Vec<(String, String)> {
    [
        ("PYTHONUNBUFFERED", "1"),
        ("PYTHONIOENCODING", "utf-8"),
        ("PYTHONUTF8", "1"),
        ("PYTHONNOUSERSITE", "1"),
        ("HF_HUB_OFFLINE", "1"),
        ("TRANSFORMERS_OFFLINE", "1"),
        ("HF_HUB_DISABLE_TELEMETRY", "1"),
        ("GRADIO_ANALYTICS_ENABLED", "False"),
        ("TQDM_DISABLE", "1"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect()
}

pub fn python_exe(env_dir: &Path) -> PathBuf {
    if cfg!(windows) {
        env_dir.join("Scripts").join("python.exe")
    } else {
        env_dir.join("bin").join("python")
    }
}

fn write_sources(dir: &Path) -> Result<(), EngineError> {
    if dir.join("pyproject.toml").is_file() {
        return Ok(());
    }
    let staging = dir.with_extension("partial");
    if staging.exists() {
        std::fs::remove_dir_all(&staging)?;
    }
    for (name, content) in WORKER_FILES {
        let path = staging.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, content)?;
    }
    if dir.exists() {
        std::fs::remove_dir_all(dir)?;
    }
    std::fs::rename(&staging, dir)?;
    Ok(())
}

/// Sources of earlier worker versions are no longer needed.
fn remove_old_sources(root: &Path, keep: &Path) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for e in entries.flatten() {
        let path = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with("worker-") && path != keep && path.is_dir() {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

async fn remove_dir(dir: &Path) -> Result<(), EngineError> {
    let dir = dir.to_path_buf();
    tokio::task::spawn_blocking(move || match std::fs::remove_dir_all(&dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(EngineError::Io(e)),
    })
    .await
    .map_err(|e| EngineError::Setup(e.to_string()))?
}

pub fn dir_size(dir: &Path) -> u64 {
    let mut total = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in entries.flatten() {
            match e.file_type() {
                Ok(t) if t.is_dir() => stack.push(e.path()),
                Ok(t) if t.is_file() => total += e.metadata().map(|m| m.len()).unwrap_or(0),
                _ => {}
            }
        }
    }
    total
}

fn last_line(tail: &str) -> String {
    tail.lines()
        .rev()
        .find(|l| {
            let l = l.to_lowercase();
            l.contains("error") || l.contains("failed")
        })
        .or_else(|| tail.lines().last())
        .unwrap_or_default()
        .trim()
        .chars()
        .take(300)
        .collect()
}

fn setup_err(e: CliError) -> EngineError {
    match e {
        CliError::Cancelled => EngineError::Setup("cancelled".into()),
        CliError::Spawn(e) => EngineError::Io(e),
        CliError::MissingLibrary(m) => EngineError::Setup(m.to_string()),
        CliError::Exited { detail, .. } => EngineError::Setup(detail),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lokalsi_hwprobe::GpuInfo;

    fn with_nvidia(driver: &str) -> HardwareProfile {
        HardwareProfile {
            gpus: vec![GpuInfo {
                vendor: GpuVendor::Nvidia,
                name: "RTX 3090".into(),
                vram_mb: 24_576,
                driver: Some(driver.into()),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn embeds_every_worker_source() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../workers/python-tts");
        let mut on_disk = Vec::new();
        let mut stack = vec![root.join("lokalsi_tts")];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    if !p.ends_with("__pycache__") {
                        stack.push(p);
                    }
                } else if p.extension().is_some_and(|x| x == "py") {
                    let rel = p.strip_prefix(&root).unwrap();
                    on_disk.push(rel.to_string_lossy().replace('\\', "/"));
                }
            }
        }
        for name in &on_disk {
            assert!(
                WORKER_FILES.iter().any(|(n, _)| n == name),
                "{name} is not embedded in WORKER_FILES"
            );
        }
        let pyproject = WORKER_FILES[0].1;
        assert!(pyproject.contains(&format!("version = \"{WORKER_VERSION}\"")));
        let init = WORKER_FILES
            .iter()
            .find(|(n, _)| *n == "lokalsi_tts/__init__.py")
            .unwrap()
            .1;
        assert!(init.contains(&format!("__version__ = \"{WORKER_VERSION}\"")));
        assert_eq!(worker_fingerprint().len(), 12);
    }

    #[test]
    fn picks_the_pytorch_build() {
        let p = with_nvidia("581.57");
        assert_eq!(
            torch_backend(PyEnv::Chatterbox, "windows-x64", Some(&p)),
            Some("cu126")
        );
        assert_eq!(
            torch_backend(PyEnv::Chatterbox, "linux-x64", Some(&with_nvidia("470.82"))),
            Some("cu118")
        );
        assert_eq!(
            torch_backend(PyEnv::Chatterbox, "linux-x64", None),
            Some("cpu")
        );
        assert_eq!(
            torch_backend(PyEnv::Chatterbox, "macos-arm64", Some(&p)),
            None
        );
        assert_eq!(torch_backend(PyEnv::Piper, "windows-x64", Some(&p)), None);
        assert_eq!(
            torch_backend(PyEnv::AceStep, "windows-x64", Some(&with_nvidia("610.88"))),
            Some("cu128")
        );
        assert_eq!(
            torch_backend(PyEnv::AceStep, "linux-x64", Some(&with_nvidia("550.54"))),
            Some("cu126")
        );
        assert_eq!(
            torch_backend(PyEnv::AceStep, "linux-x64", Some(&with_nvidia("470.82"))),
            Some("cpu")
        );
        assert_eq!(
            torch_backend(PyEnv::VoxCpm, "windows-x64", Some(&with_nvidia("610.88"))),
            Some("cu128")
        );
        // Too old a driver for PyTorch 2.7: the processor, as for ACE-Step.
        assert_eq!(
            torch_backend(PyEnv::VoxCpm, "linux-x64", Some(&with_nvidia("470.82"))),
            Some("cpu")
        );
        assert_eq!(PyEnv::from_engine("voxcpm"), Some(PyEnv::VoxCpm));
        assert_eq!(PyEnv::from_engine("ace-step"), Some(PyEnv::AceStep));
        // `python -c` gets one line: a stray newline + indent is an IndentationError.
        for env in PyEnv::ALL {
            assert!(!env.check().contains('\n'), "{}", env.id());
        }
    }

    #[test]
    fn tracks_uv_downloads() {
        let mut t = DownloadTracker::default();
        assert_eq!(t.update("Resolved 23 packages in 570ms"), None);
        assert_eq!(t.update("Downloading torch (2.0GiB)"), Some(0.0));
        assert_eq!(t.update("Downloading numpy (15.1MiB)"), Some(0.0));
        let share = t.update(" Downloaded torch").unwrap();
        assert!((0.99..1.0).contains(&share), "{share}");
        assert_eq!(t.update(" Downloaded numpy"), Some(1.0));
        assert_eq!(parse_size("512KiB"), Some(512 * 1024));
    }

    /// A worker that sends `lines`, each after a pause.
    async fn fake_worker(lines: Vec<(u64, &'static str)>) -> Worker {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 8192];
            let _ = sock.read(&mut buf).await.unwrap();
            sock.write_all(b"HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n")
                .await
                .unwrap();
            for (pause_ms, line) in lines {
                tokio::time::sleep(Duration::from_millis(pause_ms)).await;
                if sock.write_all(line.as_bytes()).await.is_err() {
                    return;
                }
            }
        });
        Worker {
            port,
            token: "t".into(),
            kill: None,
            exit: watch::channel(None).1,
            loaded_key: None,
        }
    }

    async fn stream_from(worker: Worker, silence_ms: u64) -> Result<SynthResult, JobError> {
        struct NoEvents;
        impl EngineEvents for NoEvents {}
        let dir = tempfile::tempdir().unwrap();
        // The app passes its download client, which gives up on silence.
        let downloads = reqwest::Client::builder()
            .read_timeout(Duration::from_millis(100))
            .build()
            .unwrap();
        let engine = PythonEngine::new(
            Arc::new(Db::open(&dir.path().join("app.db")).unwrap()),
            downloads,
            "windows-x64".into(),
            dir.path().join("engines"),
            &dir.path().join("logs"),
            Arc::new(NoEvents),
        );
        let req = SynthRequest {
            model_key: "m/v".into(),
            files: BTreeMap::new(),
            text: String::new(),
            language: "pl".into(),
            caption: "x".into(),
            voice: None,
            output_wav: "a.wav".into(),
            output_mp3: None,
            software: String::new(),
            comment: String::new(),
            params: BTreeMap::new(),
        };
        engine
            .stream(
                &worker,
                &req,
                Duration::from_millis(silence_ms),
                &CancellationToken::new(),
                &mut |_| {},
            )
            .await
    }

    const DONE: &str = "{\"event\":\"done\",\"duration_ms\":1000,\"sample_rate\":48000,\"pieces\":1,\"device\":\"cpu\",\"elapsed_ms\":1}\n";

    #[tokio::test]
    async fn a_quiet_worker_is_not_cut_off_by_the_download_timeout() {
        let worker = fake_worker(vec![(0, "{\"event\":\"loading\"}\n"), (600, DONE)]).await;
        let result = stream_from(worker, 10_000).await.unwrap();
        assert_eq!(result.duration_ms, 1000);
    }

    #[tokio::test]
    async fn signs_of_life_keep_a_job_going_and_silence_ends_it() {
        let alive = "{\"event\":\"alive\"}\n";
        let mut lines = vec![(300, alive); 6];
        lines.push((300, DONE));
        assert!(stream_from(fake_worker(lines).await, 1_500).await.is_ok());

        let hung = fake_worker(vec![(0, alive), (5_000, DONE)]).await;
        let (code, _) = stream_from(hung, 300).await.unwrap_err();
        assert_eq!(code, SILENT);
    }

    #[test]
    fn parses_worker_events() {
        let e: WorkerEvent =
            serde_json::from_str(r#"{"event": "progress", "value": 0.5}"#).unwrap();
        assert_eq!(e, WorkerEvent::Progress { value: 0.5 });
        let e: WorkerEvent = serde_json::from_str(
            r#"{"event": "done", "duration_ms": 8301, "sample_rate": 22050, "pieces": 1, "device": "cpu", "elapsed_ms": 2781}"#,
        )
        .unwrap();
        assert!(matches!(
            e,
            WorkerEvent::Done(SynthResult {
                duration_ms: 8301,
                ..
            })
        ));
        let e: WorkerEvent =
            serde_json::from_str(r#"{"event": "error", "code": "out_of_memory", "detail": "x"}"#)
                .unwrap();
        let WorkerEvent::Error { code, .. } = e else {
            panic!()
        };
        assert_eq!(
            map_worker_code(&code),
            lokalsi_engines::service::job_errors::OUT_OF_MEMORY
        );
        assert_eq!(backend_from_check(&["device=cuda".into()]), "cuda");
        assert_eq!(backend_from_check(&[]), "cpu");
        assert_eq!(PyEnv::from_engine("chatterbox"), Some(PyEnv::Chatterbox));
        assert_eq!(PyEnv::from_engine("whisper-cpp"), None);
    }
}
