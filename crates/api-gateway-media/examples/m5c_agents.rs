//! M5c acceptance for agents (ADR 0026), without the UI: the real local
//! server with a key, then for each agent a clean install, its separate
//! profile and one task that needs a tool ("create hello.txt"), run
//! non-interactively with the agent's catalogue `check` command.
//!
//! cargo run --release -p lokalsi-api-gateway --example m5c_agents -- <work dir>
//!
//! `AGENTS=goose,opencode,pi,cline,hermes,openclaw,droid` (default: all in the catalogue),
//! `CHAT=<model>/<variant>` (default `qwen3.5-9b/q6_k`), `SEED_MODELS`,
//! `ENGINES`, `BUDGET_MB`, `TIMEOUT_S` (per agent task, default 900).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use lokalsi_agents::service::{AgentEvents, AgentService, StartRequest};
use lokalsi_api_gateway::backend::ModesServer;
use lokalsi_api_gateway::openai::{OpenAiServer, ServerConfig};
use lokalsi_api_gateway_media::MediaServer;
use lokalsi_core::api_keys::ApiKeys;
use lokalsi_core::catalog::Catalog;
use lokalsi_core::db::{Db, FileSource, InstalledFile};
use lokalsi_engines::manifest::EngineManifest;
use lokalsi_engines::modes::LibraryResolver;
use lokalsi_engines::queue::MediaEvents;
use lokalsi_engines::scheduler::Scheduler;
use lokalsi_engines::service::{EngineEvents, EngineService};
use lokalsi_engines_media::automation::AutomationEvents;
use lokalsi_engines_media::media::MediaService;
use lokalsi_engines_media::media_modes::MediaModes;
use lokalsi_engines_media::python::PythonEngine;
use tokio::io::AsyncWriteExt;

struct Quiet;
impl EngineEvents for Quiet {}
impl MediaEvents for Quiet {}
impl AgentEvents for Quiet {}
impl AutomationEvents for Quiet {}

fn split(spec: &str) -> (String, String) {
    let (m, v) = spec.split_once('/').expect("<model>/<variant>");
    (m.to_owned(), v.to_owned())
}

fn sha256_hex(path: &Path) -> String {
    let data = std::fs::read(path).unwrap();
    ring::digest::digest(&ring::digest::SHA256, &data)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

async fn provide(
    db: &Db,
    catalog: &Catalog,
    http: &reqwest::Client,
    seeds: &[PathBuf],
    work: &Path,
    spec: &str,
) {
    let (model_id, variant_id) = split(spec);
    let model = catalog
        .models
        .iter()
        .find(|m| m.id == model_id)
        .expect("model in catalog");
    let variant = model.variant(&variant_id).expect("variant");
    for f in &variant.files {
        let name = Path::new(&f.path).file_name().unwrap();
        let seeded = seeds
            .iter()
            .map(|s| s.join(&model_id).join(&variant_id).join(name))
            .find(|p| p.metadata().is_ok_and(|m| m.len() == f.size));
        let local = match seeded {
            Some(p) => p,
            None => {
                let dir = work.join("models").join(&model_id).join(&variant_id);
                std::fs::create_dir_all(&dir).unwrap();
                let path = dir.join(name);
                if !path.metadata().is_ok_and(|m| m.len() == f.size) {
                    println!("downloading {} ({} MB)", f.url(), f.size >> 20);
                    let t = Instant::now();
                    let resp = http
                        .get(f.url())
                        .send()
                        .await
                        .and_then(|r| r.error_for_status())
                        .unwrap();
                    let tmp = path.with_extension("part");
                    let mut file = tokio::fs::File::create(&tmp).await.unwrap();
                    let mut stream = resp.bytes_stream();
                    while let Some(chunk) = stream.next().await {
                        file.write_all(&chunk.unwrap()).await.unwrap();
                    }
                    file.flush().await.unwrap();
                    drop(file);
                    std::fs::rename(&tmp, &path).unwrap();
                    println!("  done in {} s", t.elapsed().as_secs());
                }
                path
            }
        };
        assert_eq!(
            sha256_hex(&local),
            f.sha256,
            "{}: sha256 mismatch",
            local.display()
        );
        db.insert_installed_file(&InstalledFile {
            model_id: model_id.clone(),
            variant_id: variant_id.clone(),
            file_path: f.path.clone(),
            repo: f.repo.clone(),
            local_path: local.display().to_string(),
            size: f.size,
            sha256: Some(f.sha256.clone()),
            source: FileSource::UserFile,
        })
        .unwrap();
    }
    db.set_default_model(model.modality.as_str(), &model_id, &variant_id)
        .unwrap();
    println!(
        "model {:?}: {} {}",
        model.modality, model.name, variant.label
    );
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let work = PathBuf::from(&args[1]);
    std::fs::create_dir_all(&work).unwrap();
    let engines = std::env::var("ENGINES")
        .map(PathBuf::from)
        .unwrap_or_else(|_| work.join("engines"));
    let profile = lokalsi_hwprobe::probe();
    let mut budget = lokalsi_hwprobe::budget(&profile, 70);
    if let Some(mb) = std::env::var("BUDGET_MB").ok().and_then(|v| v.parse().ok()) {
        budget.main_mb = mb;
    }
    println!("budget: {} MB ({:?})", budget.main_mb, budget.kind);
    let db = Arc::new(Db::open(&work.join("app.db")).unwrap());
    let catalog = Catalog::embedded().unwrap();
    let seeds: Vec<PathBuf> = std::env::var("SEED_MODELS")
        .unwrap_or_default()
        .split(';')
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .collect();
    let http = reqwest::Client::new();
    let chat = std::env::var("CHAT").unwrap_or("qwen3.5-9b/q6_k".into());
    provide(&db, &catalog, &http, &seeds, &work, &chat).await;

    let platform = lokalsi_core::library::platform_key();
    let scheduler = Scheduler::new();
    scheduler.set_budget(Some(budget.main_mb));
    let mk = |m: EngineManifest| {
        let e = EngineService::new(
            m,
            db.clone(),
            http.clone(),
            platform.clone(),
            engines.clone(),
            &work.join("logs"),
            Arc::new(Quiet),
        );
        e.set_profile(Some(profile.clone()));
        e
    };
    let llm = mk(EngineManifest::llama_cpp());
    llm.set_scheduler(Arc::clone(&scheduler));
    let tts = PythonEngine::new(
        db.clone(),
        http.clone(),
        platform.clone(),
        engines.clone(),
        &work.join("logs"),
        Arc::new(Quiet),
    );
    let media = MediaService::new(
        db.clone(),
        mk(EngineManifest::whisper_cpp()),
        mk(EngineManifest::sd_cpp()),
        tts,
        Arc::clone(&scheduler),
        Arc::new(Quiet),
        work.clone(),
        work.join("logs"),
    );
    let resolver = Arc::new(LibraryResolver {
        catalog,
        db: db.clone(),
        budget_mb: Some(budget.main_mb),
    });
    let modes = MediaModes::with_media(db.clone(), media, Arc::clone(&llm), resolver.clone());
    let load = modes.server_load_request(None).unwrap();
    let (model_id, variant_id) = split(&chat);
    let server = OpenAiServer::start(
        &ServerConfig {
            bind: "127.0.0.1".parse().unwrap(),
            port: 0,
        },
        ModesServer::new(Arc::clone(modes.modes()), resolver.clone()),
        Some(MediaServer::new(Arc::clone(&modes), resolver).extension()),
    )
    .await
    .unwrap();
    let base_url = format!("http://{}/v1", server.addr());
    println!(
        "server: {base_url}, model {} (context {})",
        load.name,
        load.ctx_size.unwrap_or(load.ctx_limit)
    );

    let agents = AgentService::new(
        db.clone(),
        http.clone(),
        platform.clone(),
        engines.clone(),
        work.join("data"),
        work.join("logs"),
        Arc::new(Quiet),
    );
    agents.set_hardware(Some(profile.clone()));
    let wanted: Vec<String> = std::env::var("AGENTS")
        .map(|s| s.split(',').map(str::to_owned).collect())
        .unwrap_or_else(|_| {
            agents
                .catalog()
                .agents
                .iter()
                .map(|a| a.id.clone())
                .collect()
        });
    let timeout = Duration::from_secs(
        std::env::var("TIMEOUT_S")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(900),
    );
    let mut ok = true;
    let mut rows = Vec::new();
    for id in &wanted {
        let (_, key) = ApiKeys::new(&db).create(id, Some(id)).unwrap();
        let t = Instant::now();
        let installed = agents.install(id).await;
        let install_s = t.elapsed().as_secs();
        if let Err(e) = installed {
            println!("FAIL {id}: install: {e}");
            rows.push(format!("{id}: install FAILED ({install_s} s)"));
            ok = false;
            continue;
        }
        let cwd = work.join("tasks").join(id);
        std::fs::create_dir_all(&cwd).unwrap();
        let req = StartRequest {
            base_url: base_url.clone(),
            key,
            model_id: format!("{model_id}:{variant_id}"),
            model_name: load.name.clone(),
            context: load.ctx_size.unwrap_or(load.ctx_limit),
            cwd: cwd.clone(),
        };
        let t = Instant::now();
        let prompt = "Create a file named hello.txt in the current folder containing exactly the word Lokalomat. Use your file tools, then reply DONE.";
        let out = agents.check(id, &req, prompt, timeout).await;
        let task_s = t.elapsed().as_secs();
        let file = std::fs::read_to_string(cwd.join("hello.txt")).unwrap_or_default();
        let pass = out.is_ok() && file.contains("Lokalomat");
        ok &= pass;
        let tail: String = match &out {
            Ok(o) => o
                .trim()
                .chars()
                .rev()
                .take(160)
                .collect::<String>()
                .chars()
                .rev()
                .collect(),
            Err(e) => e.to_string().chars().take(300).collect(),
        };
        println!(
            "{} {id}: install {install_s} s, task {task_s} s, hello.txt {:?}\n     {}",
            if pass { "ok  " } else { "FAIL" },
            file.trim(),
            tail.replace('\n', " | ")
        );
        rows.push(format!(
            "{id}: install {install_s} s, task {task_s} s, {}",
            if pass { "ok" } else { "FAIL" }
        ));
    }
    println!("\nserver log:");
    for l in server.log() {
        println!(
            "  {} {} {} {} ms stream={}",
            l.key, l.path, l.status, l.duration_ms, l.stream
        );
    }
    println!("\nsummary:\n  {}", rows.join("\n  "));
    server.stop();
    llm.stop_server().await;
    // Cline leaves its hub daemon running; the app stops it on exit too.
    println!("background helpers stopped: {}", agents.stop_background());
    println!("\nM5c AGENTS {}", if ok { "PASSED" } else { "FAILED" });
    if !ok {
        std::process::exit(1);
    }
}
