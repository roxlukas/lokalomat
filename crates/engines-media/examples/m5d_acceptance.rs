//! M5d acceptance run without the UI (PRD §13, ADR 0022):
//! 1. installs the ACE-Step environment from scratch (uv → Python → PyTorch),
//! 2. makes a Polish song twice (cold: model load included; warm) and an
//!    instrumental, through `MediaService` like the Workshop does.
//!
//! cargo run --release -p lokalsi-engines-media --example m5d_acceptance -- <work dir>
//!
//! `SEED_MODELS=<dir>` takes already downloaded files from
//! `<dir>/<model>/<variant>/<local path>` (hard link when possible, checked
//! against the catalogue size); without it the files are downloaded.
//! `VARIANT=turbo` picks another variant (default: the recommended one),
//! `SECONDS=60` the song length.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use futures_util::StreamExt;
use lokalsi_core::catalog::{Catalog, ModelFile};
use lokalsi_core::db::Db;
use lokalsi_core::jobs::{JobStatus, Jobs};
use lokalsi_engines::manifest::EngineManifest;
use lokalsi_engines::scheduler::Scheduler;
use lokalsi_engines::service::{EngineEvents, EngineService, EngineStatus};
use lokalsi_engines_media::media::{MediaEvents, MediaService, MusicRequest};
use lokalsi_engines_media::python::{PyEnv, PythonEngine};
use tokio::io::AsyncWriteExt;

const CAPTION: &str = "radosny polski pop, gitara akustyczna, perkusja, wokal kobiecy";
const LYRICS: &str = "[zwrotka]\nSłońce nad morzem, wiatr we włosach\nIdziemy plażą, śpiewa nam lato\n\n\
[refren]\nTo nasze lato, to nasza chwila\nŚpiewamy razem, aż zgaśnie dzień";

struct Print;
impl EngineEvents for Print {
    fn engine_changed(&self, s: &EngineStatus) {
        if let (Some(stage), Some((done, total))) = (&s.stage, s.install_progress) {
            static LAST: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
            let line = format!("  [{}] {stage} {}%", s.id, done * 100 / total.max(1));
            let mut last = LAST.lock().unwrap();
            if *last != line {
                println!("{line}");
                *last = line;
            }
        }
    }
}
impl MediaEvents for Print {}

async fn fetch(http: &reqwest::Client, f: &ModelFile, dest: &Path, seed: Option<&Path>) {
    if dest.metadata().is_ok_and(|m| m.len() == f.size) {
        return;
    }
    std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
    if let Some(seed) = seed.filter(|s| s.metadata().is_ok_and(|m| m.len() == f.size)) {
        if std::fs::hard_link(seed, dest).is_err() {
            std::fs::copy(seed, dest).unwrap();
        }
        return;
    }
    println!("downloading {}", f.local_path());
    let resp = http
        .get(f.url())
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let part = dest.with_extension("part");
    let mut file = tokio::fs::File::create(&part).await.unwrap();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        file.write_all(&chunk.unwrap()).await.unwrap();
    }
    file.flush().await.unwrap();
    drop(file);
    std::fs::rename(part, dest).unwrap();
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let work = PathBuf::from(&args[1]);
    std::fs::create_dir_all(&work).unwrap();
    let seconds: f32 = std::env::var("SECONDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(60.0);

    let profile = lokalsi_hwprobe::probe();
    let budget = lokalsi_hwprobe::budget(&profile, 70);
    println!("budget: {} MB ({:?})", budget.main_mb, budget.kind);
    let db = Arc::new(Db::open(&work.join("app.db")).unwrap());
    let http = reqwest::Client::new();
    let platform = lokalsi_core::library::platform_key();
    let scheduler = Scheduler::new();
    scheduler.set_budget(Some(budget.main_mb));
    let python = PythonEngine::new(
        db.clone(),
        http.clone(),
        platform.clone(),
        work.join("engines"),
        &work.join("logs"),
        Arc::new(Print),
    );
    python.set_profile(Some(profile.clone()));
    python.set_scheduler(Arc::clone(&scheduler));
    let native = |m| {
        EngineService::new(
            m,
            db.clone(),
            http.clone(),
            platform.clone(),
            work.join("engines"),
            &work.join("logs"),
            Arc::new(Print),
        )
    };
    let media = MediaService::new(
        db.clone(),
        native(EngineManifest::whisper_cpp()),
        native(EngineManifest::sd_cpp()),
        Arc::clone(&python),
        Arc::clone(&scheduler),
        Arc::new(Print),
        work.clone(),
        work.join("logs"),
    );

    // 1. Model files in the app's layout (folder tree from `local`).
    let catalog = Catalog::embedded().unwrap();
    let model = catalog.model("ace-step-1.5").unwrap().clone();
    let variant = match std::env::var("VARIANT") {
        Ok(id) => model.variant(&id).unwrap().clone(),
        Err(_) => model
            .variants
            .iter()
            .find(|v| v.recommended)
            .unwrap()
            .clone(),
    };
    let dir = work.join("models").join(&model.id).join(&variant.id);
    let seed =
        std::env::var_os("SEED_MODELS").map(|s| PathBuf::from(s).join(&model.id).join(&variant.id));
    let mut files = Vec::new();
    for f in &variant.files {
        let rel = |root: &Path| {
            f.local_path()
                .split('/')
                .fold(root.to_path_buf(), |p, s| p.join(s))
        };
        let dest = rel(&dir);
        fetch(&http, f, &dest, seed.as_ref().map(|s| rel(s)).as_deref()).await;
        files.push((f.role.clone().unwrap_or_else(|| "model".into()), dest));
    }
    println!(
        "model {} {}: {} files, {} MB",
        model.id,
        variant.id,
        files.len(),
        variant.total_size() >> 20
    );

    // 2. Plug and play: the first job installs the environment. Timed apart here.
    let t = Instant::now();
    python.ensure_installed(PyEnv::AceStep).await.unwrap();
    let s = python.status(PyEnv::AceStep);
    println!(
        "install ace-step: {} s, backend {}, {} MB on disk",
        t.elapsed().as_secs(),
        s.installed.as_ref().unwrap().backend,
        s.disk_size.unwrap_or(0) >> 20
    );

    // 3. Songs: Polish (cold), the same again (warm), an instrumental.
    for (label, lyrics) in [
        ("polish, cold", LYRICS),
        ("polish, warm", LYRICS),
        ("instrumental", ""),
    ] {
        let mut params = BTreeMap::new();
        params.insert("duration".to_owned(), seconds);
        params.insert("seed".to_owned(), 42.0);
        let req = MusicRequest {
            model_id: model.id.clone(),
            variant_id: variant.id.clone(),
            model_name: format!("{} {}", model.name, variant.label),
            license: model.license.name.clone(),
            engine: model.engine.clone(),
            files: files.clone(),
            memory_estimate_mb: variant.memory_estimate_mb,
            caption: CAPTION.into(),
            lyrics: lyrics.into(),
            language: "pl".into(),
            params,
        };
        let job = media.create_music(&req).unwrap();
        Arc::clone(&media).run_music(job.id, req).await;
        let job = Jobs::new(&db).get(job.id).unwrap().unwrap();
        let audio_ms = job.outputs["duration_ms"].as_u64().unwrap_or(0);
        let took = job.duration_ms.unwrap_or(0).max(1);
        println!(
            "song ({label}): {:?} {:?} – {} ms of audio in {} ms (×{:.2} realtime, {})",
            job.status,
            job.error,
            audio_ms,
            took,
            audio_ms as f64 / took as f64,
            job.outputs["device"]
        );
        assert_eq!(job.status, JobStatus::Done);
        for f in job.outputs["files"].as_array().unwrap() {
            let p = PathBuf::from(f.as_str().unwrap());
            println!(
                "  {} ({} bytes)",
                p.display(),
                std::fs::metadata(&p).unwrap().len()
            );
        }
    }
    python.stop_all().await;
}
