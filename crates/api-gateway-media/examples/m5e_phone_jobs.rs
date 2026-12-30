//! Phone parity (ADR 0027) on real engines without the Android UI: the real
//! gateway with the app's modes, a client playing the phone pairs and starts
//! an image, a song and a decision as jobs, polls them and downloads the
//! results – the same calls the Android app makes.
//!
//! cargo run --release -p lokalsi-api-gateway --example m5e_phone_jobs -- <work dir>
//!
//! * `SEED_MODELS=<dir>;<dir>` – folders laid out as `<model>/<variant>/<file>`
//!   (the app's models folder); missing files are downloaded into `<work dir>`.
//! * `ENGINES=<dir>` – engines folder (default `<work dir>/engines`); missing
//!   engines are installed like in the app.
//! * `IMAGE`, `MUSIC`, `DECISION` – `<model>:<variant>`, or `-` to skip a mode
//!   (defaults: `flux2-klein-4b:q4_0`, `ace-step-1.5:turbo-lm1.7b`,
//!   `basal-2.0-mini:q5_k_m`); `SECONDS` – song length (default 30).
//! * `BUDGET_MB` – GPU memory budget (default: 70% of the detected card).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::StreamExt as _;
use lokalsi_api_gateway::api::{
    DecisionJobRequest, DecisionKind, DecisionQuestion, ImageRequest, JobView, MusicJobRequest,
};
use lokalsi_api_gateway::backend::ModesBackend;
use lokalsi_api_gateway::client::{self, Connection};
use lokalsi_api_gateway::keys::{MemoryKeyStore, load_or_create_identity};
use lokalsi_api_gateway::pairing::{DeviceIdentity, QrPayload};
use lokalsi_api_gateway::server::{
    self, Gateway, GatewayConfig, GatewayEvents, PairingState, PairingView,
};
use lokalsi_api_gateway_media::MediaPhone;
use lokalsi_core::catalog::Catalog;
use lokalsi_core::db::{Db, FileSource, InstalledFile};
use lokalsi_engines::manifest::EngineManifest;
use lokalsi_engines::modes::{LibraryResolver, ModelResolver};
use lokalsi_engines::queue::MediaEvents;
use lokalsi_engines::scheduler::Scheduler;
use lokalsi_engines::service::{EngineEvents, EngineService};
use lokalsi_engines_media::media::MediaService;
use lokalsi_engines_media::media_modes::MediaModes;
use lokalsi_engines_media::python::PythonEngine;
use tokio::io::AsyncWriteExt as _;
use tokio::sync::mpsc;

struct Quiet;
impl EngineEvents for Quiet {}
impl MediaEvents for Quiet {}

struct Events(Mutex<mpsc::UnboundedSender<PairingView>>);
impl GatewayEvents for Events {
    fn pairing_changed(&self, v: &PairingView) {
        let _ = self.0.lock().unwrap().send(v.clone());
    }
}

fn choice(var: &str, default: &str) -> Option<(String, String)> {
    let v = std::env::var(var).unwrap_or_else(|_| default.to_owned());
    if v == "-" {
        return None;
    }
    let (m, variant) = v.rsplit_once(':').expect("<model>:<variant>");
    Some((m.to_owned(), variant.to_owned()))
}

/// Registers a model from a seed folder, or downloads it into `work`.
async fn provide(
    db: &Db,
    catalog: &Catalog,
    http: &reqwest::Client,
    seeds: &[PathBuf],
    work: &Path,
    (model_id, variant_id): &(String, String),
) {
    let model = catalog.model(model_id).expect("model in the catalog");
    let variant = model.variant(variant_id).expect("variant");
    for f in &variant.files {
        let rel = |root: &Path| {
            f.local_path()
                .split('/')
                .fold(root.join(model_id).join(variant_id), |p, s| p.join(s))
        };
        let fits = |p: &Path| p.metadata().is_ok_and(|m| m.len() == f.size);
        let local = match seeds.iter().map(|s| rel(s)).find(|p| fits(p)) {
            Some(p) => p,
            None => {
                let path = rel(&work.join("models"));
                if !fits(&path) {
                    download(http, &f.url(), &path, f.size).await;
                }
                path
            }
        };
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
    db.set_default_model(model.modality.as_str(), model_id, variant_id)
        .unwrap();
    println!(
        "model {:?}: {} {}",
        model.modality, model.name, variant.label
    );
}

async fn download(http: &reqwest::Client, url: &str, path: &Path, size: u64) {
    println!("downloading {url} ({} MB)", size >> 20);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let resp = http
        .get(url)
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
    std::fs::rename(&tmp, path).unwrap();
}

/// Polls a job like the phone does until it ends; prints each new stage.
async fn wait(conn: &Connection, mut job: JobView) -> JobView {
    let t = Instant::now();
    let mut last = String::new();
    loop {
        let stage = format!(
            "{}{}",
            job.status,
            job.progress
                .filter(|_| job.status == "running")
                .map(|p| format!(" {:.0}%", p * 100.0))
                .unwrap_or_default()
        );
        if stage != last {
            println!("  [{:>4} s] {} {stage}", t.elapsed().as_secs(), job.kind);
            last = stage;
        }
        if job.finished() {
            return job;
        }
        tokio::time::sleep(Duration::from_millis(1500)).await;
        job = conn.job(job.job_id).await.unwrap();
    }
}

/// Downloads every file of a finished job into `out`; returns the sizes.
async fn fetch_files(conn: &Connection, job: &JobView, out: &Path) -> Vec<(String, usize)> {
    let mut got = Vec::new();
    for f in &job.files {
        let reply = conn.gallery_file(job.job_id, f.index).await.unwrap();
        assert_eq!(reply.cache_control, "no-store");
        let ext = f.content_type.rsplit('/').next().unwrap_or("bin");
        let path = out.join(format!("phone-{}-{}.{ext}", job.job_id, f.index));
        std::fs::write(&path, &reply.body).unwrap();
        got.push((f.content_type.clone(), reply.body.len()));
    }
    got
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let work = PathBuf::from(&args[1]);
    std::fs::create_dir_all(&work).unwrap();
    let engines = std::env::var("ENGINES")
        .map(PathBuf::from)
        .unwrap_or_else(|_| work.join("engines"));
    let seconds: f32 = std::env::var("SECONDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(30.0);
    let profile = lokalsi_hwprobe::probe();
    let mut budget = lokalsi_hwprobe::budget(&profile, 70);
    if let Some(mb) = std::env::var("BUDGET_MB").ok().and_then(|v| v.parse().ok()) {
        budget.main_mb = mb;
    }
    println!("budget: {} MB", budget.main_mb);
    let db = Arc::new(Db::open(&work.join("phone-jobs.db")).unwrap());
    let catalog = Catalog::embedded().unwrap();
    let seeds: Vec<PathBuf> = std::env::var("SEED_MODELS")
        .unwrap_or_default()
        .split(';')
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .collect();
    let http = lokalsi_core::hf::client();
    let image = choice("IMAGE", "flux2-klein-4b:q4_0");
    let music = choice("MUSIC", "ace-step-1.5:turbo-lm1.7b");
    let decision = choice("DECISION", "basal-2.0-mini:q5_k_m");
    for m in [&image, &music, &decision].into_iter().flatten() {
        provide(&db, &catalog, &http, &seeds, &work, m).await;
    }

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
        e.set_scheduler(Arc::clone(&scheduler));
        e
    };
    let llm = mk(EngineManifest::llama_cpp());
    let python = PythonEngine::new(
        db.clone(),
        http.clone(),
        platform.clone(),
        engines.clone(),
        &work.join("logs"),
        Arc::new(Quiet),
    );
    python.set_profile(Some(profile.clone()));
    python.set_scheduler(Arc::clone(&scheduler));
    let media = MediaService::new(
        db.clone(),
        mk(EngineManifest::whisper_cpp()),
        mk(EngineManifest::sd_cpp()),
        python,
        Arc::clone(&scheduler),
        Arc::new(Quiet),
        work.clone(),
        work.join("logs"),
    );
    let resolver: Arc<dyn ModelResolver> = Arc::new(LibraryResolver {
        catalog,
        db: db.clone(),
        budget_mb: Some(budget.main_mb),
    });
    let modes = MediaModes::with_media(db.clone(), media, Arc::clone(&llm), Arc::clone(&resolver));
    let decider = Arc::clone(modes.decider());

    let keys = Arc::new(MemoryKeyStore::default());
    let (cert, key) =
        load_or_create_identity(&work.join("gateway").join("cert.der"), keys.as_ref()).unwrap();
    let host = server::lan_ip()
        .map(|ip| ip.to_string())
        .unwrap_or_else(|| "127.0.0.1".into());
    let (tx, mut events) = mpsc::unbounded_channel();
    let phone_backend = ModesBackend::new(Arc::clone(modes.modes()), resolver.clone());
    let phone_media = MediaPhone::new(modes, resolver);
    let gateway = Gateway::start(
        GatewayConfig {
            bind: "0.0.0.0".parse().unwrap(),
            port: 0,
            advertise_host: host,
            computer_name: "Test PC".into(),
            version: env!("CARGO_PKG_VERSION").into(),
        },
        cert,
        key,
        db.clone(),
        keys,
        phone_backend.clone(),
        Some(phone_media.extension()),
        Arc::new(Events(Mutex::new(tx))),
    )
    .await
    .unwrap();

    // Pair a phone (codes compared automatically).
    let payload = QrPayload::parse(&gateway.begin_pairing().uri).unwrap();
    let phone = DeviceIdentity::generate();
    let phone_code = client::code_for(&payload, &phone);
    let seed = *phone.seed();
    let pairing = tokio::spawn(async move {
        client::pair(
            &payload,
            &DeviceIdentity::from_seed(seed),
            "Telefon testowy",
        )
        .await
    });
    loop {
        let v = events.recv().await.unwrap();
        if v.state == PairingState::Confirm {
            gateway.confirm_pairing(v.code.as_deref() == Some(phone_code.as_str()));
            break;
        }
    }
    let conn = Connection::from_credentials(&pairing.await.unwrap().unwrap()).unwrap();
    let info = conn.info().await.unwrap();
    println!("modes on the computer: {:?}", info.modes);
    let out = work.join("phone");
    std::fs::create_dir_all(&out).unwrap();
    let mut ok = true;

    if image.is_some() {
        let started = conn
            .start_image(&ImageRequest {
                prompt: "Rudy kot w kapeluszu na tle gór, akwarela".into(),
                aspect: Some("3:4".into()),
                ..Default::default()
            })
            .await
            .unwrap();
        let job = wait(&conn, started).await;
        let files = fetch_files(&conn, &job, &out).await;
        println!("image: {} {:?} {files:?}", job.status, job.error);
        ok &= job.status == "done" && files.iter().any(|(t, n)| t == "image/png" && *n > 10_000);
    }
    if music.is_some() {
        let started = conn
            .start_music(&MusicJobRequest {
                caption: "spokojny jazz, fortepian i kontrabas".into(),
                lyrics: String::new(),
                language: Some("pl".into()),
                duration: Some(seconds),
                ..Default::default()
            })
            .await
            .unwrap();
        let job = wait(&conn, started).await;
        let files = fetch_files(&conn, &job, &out).await;
        println!("song: {} {:?} {files:?}", job.status, job.error);
        ok &= job.status == "done"
            && files
                .iter()
                .any(|(t, n)| t.starts_with("audio/") && *n > 10_000);
    }
    if decision.is_some() {
        let started = conn
            .start_decision(&DecisionJobRequest {
                state: "Dzień dobry, zamówiona pralka przyszła uszkodzona. Proszę o zwrot pieniędzy do piątku.".into(),
                questions: vec![
                    DecisionQuestion {
                        id: "dzial".into(),
                        instructions: "Który dział powinien się tym zająć?".into(),
                        kind: DecisionKind::Choice {
                            options: vec!["Reklamacje".into(), "Sprzedaż".into(), "Księgowość".into()],
                        },
                    },
                    DecisionQuestion {
                        id: "spam".into(),
                        instructions: "Czy to spam?".into(),
                        kind: DecisionKind::YesNo,
                    },
                    DecisionQuestion {
                        id: "pilne".into(),
                        instructions: "Jak pilna jest sprawa?".into(),
                        kind: DecisionKind::Score {
                            levels: vec!["niska".into(), "średnia".into(), "wysoka".into()],
                        },
                    },
                ],
                model: None,
            })
            .await
            .unwrap();
        let job = wait(&conn, started).await;
        println!("decision: {} {:?}", job.status, job.error);
        for a in &job.answers {
            let probs: Vec<String> = a
                .probabilities
                .iter()
                .map(|p| format!("{} {:.0}%", p.label, p.p * 100.0))
                .collect();
            println!("  {}: {} ({})", a.id, a.label, probs.join(", "));
        }
        ok &= job.status == "done" && job.answers.len() == 3;
    }

    // Another phone sees none of these jobs.
    let other = conn
        .clone()
        .with_authorization(Some("Bearer nobody.nothing".into()));
    ok &= other.job(1).await.unwrap_err().code() == "unauthorized";

    llm.stop_server().await;
    decider.stop_server().await;
    gateway.stop().await;
    println!("\nPHONE JOBS {}", if ok { "PASSED" } else { "FAILED" });
    if !ok {
        std::process::exit(1);
    }
}
