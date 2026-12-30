//! M5 acceptance run without the UI (PRD §13 M5, §8.2): runs the three
//! built-in pipeline templates end to end on real engines and models.
//!
//! cargo run -p lokalsi-engines-media --example m5_acceptance -- <work dir> <polish recording>
//!
//! `SEED_MODELS=<dir>;<dir>` – folders laid out as `<model>/<variant>/<file>`
//! with already downloaded models; they are registered in place (no copy).
//! `ENGINES=<dir>` – engines folder to reuse (default `<work dir>/engines`);
//! `SEED_DB=<app.db>` – database to start from (keeps installed engines).
//! `BUDGET_MB=<n>` – GPU memory budget when other programs use the card.
//! Missing engines are installed automatically (plug and play).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use lokalsi_core::catalog::{Catalog, Modality};
use lokalsi_core::db::{Db, FileSource, InstalledFile};
use lokalsi_core::pipelines::{PipelineRun, RunInput, RunStatus, Runs, templates};
use lokalsi_engines::manifest::EngineManifest;
use lokalsi_engines::modes::LibraryResolver;
use lokalsi_engines::scheduler::Scheduler;
use lokalsi_engines::service::{EngineEvents, EngineService};
use lokalsi_engines_media::media::{MediaEvents, MediaService};
use lokalsi_engines_media::media_modes::MediaModes;
use lokalsi_engines_media::pipeline::{PipelineEvents, PipelineRunner};
use lokalsi_engines_media::python::PythonEngine;

struct Print;
impl EngineEvents for Print {}
impl MediaEvents for Print {}
impl PipelineEvents for Print {
    fn run_updated(&self, run: &PipelineRun) {
        let steps: Vec<&str> = run.steps.iter().map(|s| s.status.as_str()).collect();
        println!(
            "  run {} [{}] steps {:?}",
            run.id,
            run.status.as_str(),
            steps
        );
    }
}

const MODELS: [(&str, &str, Modality); 4] = [
    ("bielik-11b-v3.1", "q6_k", Modality::Llm),
    ("whisper-large-v3-turbo", "q5_0", Modality::Stt),
    ("chatterbox-multilingual", "v3", Modality::Tts),
    ("z-image-turbo", "q4_k", Modality::Image),
];

fn register(db: &Db, catalog: &Catalog, seeds: &[PathBuf]) {
    for (model_id, variant_id, modality) in MODELS {
        let model = catalog.models.iter().find(|m| m.id == model_id).unwrap();
        let variant = model.variant(variant_id).unwrap();
        for f in &variant.files {
            let name = Path::new(&f.path).file_name().unwrap();
            let local = seeds
                .iter()
                .map(|s| s.join(model_id).join(variant_id).join(name))
                .find(|p| p.metadata().is_ok_and(|m| m.len() == f.size))
                .unwrap_or_else(|| panic!("{model_id}/{variant_id}: {} not seeded", f.path));
            db.insert_installed_file(&InstalledFile {
                model_id: model_id.into(),
                variant_id: variant_id.into(),
                file_path: f.path.clone(),
                repo: f.repo.clone(),
                local_path: local.display().to_string(),
                size: f.size,
                sha256: Some(f.sha256.clone()),
                source: FileSource::UserFile,
            })
            .unwrap();
        }
        db.set_default_model(modality.as_str(), model_id, variant_id)
            .unwrap();
        println!("model {modality:?}: {} {}", model.name, variant.label);
    }
}

async fn wait(runner: &PipelineRunner, db: &Db, id: i64) -> PipelineRun {
    while runner.is_running(id) {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    Runs::new(db).get(id).unwrap().unwrap()
}

fn report(run: &PipelineRun, secs: u64) {
    println!("\n=== {} → {} in {secs} s", run.name, run.status.as_str());
    for (i, s) in run.steps.iter().enumerate() {
        let out = s.output.as_ref();
        println!(
            "  step {} {:?} {} {} ms job {:?}{}",
            i + 1,
            run.definition.steps[i].mode,
            s.status.as_str(),
            s.duration_ms.unwrap_or(0),
            s.job_id,
            s.error
                .as_deref()
                .map(|e| format!(" ERROR {e}"))
                .unwrap_or_default()
        );
        if let Some(o) = out {
            let text: String = o.text.chars().take(400).collect();
            println!("    text: {text}");
            for f in &o.files {
                println!(
                    "    file: {} ({} kB)",
                    f.display(),
                    f.metadata().map(|m| m.len() / 1024).unwrap_or(0)
                );
            }
        }
    }
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let work = PathBuf::from(&args[1]);
    let recording = PathBuf::from(&args[2]);
    std::fs::create_dir_all(&work).unwrap();
    let db_path = work.join("app.db");
    if let Ok(seed) = std::env::var("SEED_DB")
        && !db_path.exists()
    {
        std::fs::copy(seed, &db_path).unwrap();
    }
    let engines = std::env::var("ENGINES")
        .map(PathBuf::from)
        .unwrap_or_else(|_| work.join("engines"));

    let profile = lokalsi_hwprobe::probe();
    let mut budget = lokalsi_hwprobe::budget(&profile, 70);
    // Other programs (e.g. LM Studio) may hold GPU memory the scheduler does not see.
    if let Some(mb) = std::env::var("BUDGET_MB").ok().and_then(|v| v.parse().ok()) {
        budget.main_mb = mb;
    }
    println!("budget: {} MB ({:?})", budget.main_mb, budget.kind);
    let db = Arc::new(Db::open(&db_path).unwrap());
    let catalog = Catalog::embedded().unwrap();
    let seeds: Vec<PathBuf> = std::env::var("SEED_MODELS")
        .unwrap_or_default()
        .split(';')
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .collect();
    register(&db, &catalog, &seeds);

    let http = reqwest::Client::new();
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
            Arc::new(Print),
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
        Arc::new(Print),
    );
    tts.set_profile(Some(profile.clone()));
    tts.set_scheduler(Arc::clone(&scheduler));
    let media = MediaService::new(
        db.clone(),
        mk(EngineManifest::whisper_cpp()),
        mk(EngineManifest::sd_cpp()),
        Arc::clone(&tts),
        Arc::clone(&scheduler),
        Arc::new(Print),
        work.clone(),
        work.join("logs"),
    );
    let resolver = Arc::new(LibraryResolver {
        catalog,
        db: db.clone(),
        budget_mb: Some(budget.main_mb),
    });
    let modes = MediaModes::with_media(db.clone(), media, Arc::clone(&llm), resolver);
    let runner = PipelineRunner::new(db.clone(), modes, Arc::new(Print));

    let only: Option<String> = std::env::var("ONLY").ok();
    let mut ok = true;
    for p in templates("pl") {
        let id = p.template.clone().unwrap();
        if only.as_deref().is_some_and(|o| o != id) {
            continue;
        }
        let input = if id == "illustration" {
            RunInput {
                text: Some(
                    "Stara latarnia morska na Helu w czasie jesiennego sztormu. Latarnik od czterdziestu lat \
                     zapala światło każdego wieczoru, a tej nocy na horyzoncie pojawia się zagubiony kuter."
                        .into(),
                ),
                file: None,
            }
        } else {
            RunInput {
                text: None,
                file: Some(recording.clone()),
            }
        };
        let t = Instant::now();
        let run = runner.start(&p, input).unwrap();
        let done = wait(&runner, &db, run.id).await;
        report(&done, t.elapsed().as_secs());
        ok &= done.status == RunStatus::Done
            && done
                .steps
                .iter()
                .all(|s| s.output.as_ref().is_some_and(|o| !o.text.trim().is_empty()));
    }
    println!("memory after: {:?}", scheduler.status());
    llm.stop_server().await;
    tts.stop_all().await;
    println!("\nM5 PIPELINES {}", if ok { "PASSED" } else { "FAILED" });
    if !ok {
        std::process::exit(1);
    }
}
