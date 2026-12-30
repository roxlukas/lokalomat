//! M5 acceptance for the phone path (PRD §13 M5: "telefon po sparowaniu QR
//! wysyła nagranie i odbiera transkrypcję") without the Android UI: the real
//! gateway with the app's modes listens on the LAN address, a client playing
//! the phone pairs through the QR link, compares the code, sends a recording
//! and gets the transcript; then asks the chat model one question.
//!
//! cargo run -p lokalsi-api-gateway --example m5_phone -- <work dir> <recording>
//!
//! Uses the same `SEED_MODELS`, `ENGINES` and `BUDGET_MB` as `m5_acceptance`
//! (engines example); secrets stay in memory (no OS credential store).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use lokalsi_api_gateway::api::Turn;
use lokalsi_api_gateway::backend::ModesBackend;
use lokalsi_api_gateway::client::{self, Connection};
use lokalsi_api_gateway::keys::{MemoryKeyStore, load_or_create_identity};
use lokalsi_api_gateway::pairing::{DeviceIdentity, QrPayload};
use lokalsi_api_gateway::server::{
    self, Gateway, GatewayConfig, GatewayEvents, PairingState, PairingView,
};
use lokalsi_api_gateway_media::MediaPhone;
use lokalsi_core::catalog::{Catalog, Modality};
use lokalsi_core::db::{Db, FileSource, InstalledFile};
use lokalsi_engines::manifest::EngineManifest;
use lokalsi_engines::modes::{LibraryResolver, ModelResolver};
use lokalsi_engines::queue::MediaEvents;
use lokalsi_engines::scheduler::Scheduler;
use lokalsi_engines::service::{EngineEvents, EngineService};
use lokalsi_engines_media::media::MediaService;
use lokalsi_engines_media::media_modes::MediaModes;
use lokalsi_engines_media::python::PythonEngine;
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

const MODELS: [(&str, &str, Modality); 2] = [
    ("whisper-large-v3-turbo", "q5_0", Modality::Stt),
    ("bielik-11b-v3.1", "q6_k", Modality::Llm),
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
                .unwrap_or_else(|| panic!("{model_id}: {} not seeded", f.path));
            let _ = db.insert_installed_file(&InstalledFile {
                model_id: model_id.into(),
                variant_id: variant_id.into(),
                file_path: f.path.clone(),
                repo: f.repo.clone(),
                local_path: local.display().to_string(),
                size: f.size,
                sha256: Some(f.sha256.clone()),
                source: FileSource::UserFile,
            });
        }
        db.set_default_model(modality.as_str(), model_id, variant_id)
            .unwrap();
    }
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let work = PathBuf::from(&args[1]);
    let recording = PathBuf::from(&args[2]);
    std::fs::create_dir_all(&work).unwrap();
    let engines = std::env::var("ENGINES")
        .map(PathBuf::from)
        .unwrap_or_else(|_| work.join("engines"));
    let profile = lokalsi_hwprobe::probe();
    let mut budget = lokalsi_hwprobe::budget(&profile, 70);
    if let Some(mb) = std::env::var("BUDGET_MB").ok().and_then(|v| v.parse().ok()) {
        budget.main_mb = mb;
    }
    let db = Arc::new(Db::open(&work.join("phone.db")).unwrap());
    let catalog = Catalog::embedded().unwrap();
    let seeds: Vec<PathBuf> = std::env::var("SEED_MODELS")
        .unwrap_or_default()
        .split(';')
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .collect();
    register(&db, &catalog, &seeds);

    let http = reqwest_client();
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
    let resolver: Arc<dyn ModelResolver> = Arc::new(LibraryResolver {
        catalog,
        db: db.clone(),
        budget_mb: Some(budget.main_mb),
    });
    let modes = MediaModes::with_media(db.clone(), media, Arc::clone(&llm), Arc::clone(&resolver));

    // The computer: LAN sharing on.
    let keys = Arc::new(MemoryKeyStore::default());
    let (cert, key) =
        load_or_create_identity(&work.join("gateway").join("cert.der"), keys.as_ref()).unwrap();
    let host = server::lan_ip().expect("no LAN address").to_string();
    let (tx, mut events) = mpsc::unbounded_channel();
    let phone_backend = ModesBackend::new(Arc::clone(modes.modes()), resolver.clone());
    let phone_media = MediaPhone::new(modes, resolver);
    let gateway = Gateway::start(
        GatewayConfig {
            bind: "0.0.0.0".parse().unwrap(),
            port: 0,
            advertise_host: host.clone(),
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
    let view = gateway.begin_pairing();
    println!(
        "gateway at {host}:{} – QR: {}",
        gateway.addr().port(),
        view.uri
    );

    // SERVE=1: a real phone (or emulator) pairs; the person running this
    // compares the codes and writes `yes`/`no` into `<work>/confirm`;
    // `<work>/stop` ends the run.
    if std::env::var("SERVE").is_ok() {
        let confirm = work.join("confirm");
        let stop = work.join("stop");
        let _ = std::fs::remove_file(&confirm);
        let _ = std::fs::remove_file(&stop);
        std::fs::write(work.join("pair-link.txt"), &view.uri).unwrap();
        loop {
            tokio::select! {
                v = events.recv() => {
                    let Some(v) = v else { break };
                    println!("pairing: {:?} code {:?} device {:?}", v.state, v.code, v.device_name);
                    if v.state == PairingState::Confirm {
                        loop {
                            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                            if let Ok(answer) = std::fs::read_to_string(&confirm) {
                                let _ = std::fs::remove_file(&confirm);
                                gateway.confirm_pairing(answer.trim() == "yes");
                                break;
                            }
                        }
                    }
                }
                _ = tokio::time::sleep(std::time::Duration::from_secs(1)) => {
                    if stop.exists() {
                        break;
                    }
                }
            }
        }
        println!(
            "paired devices: {:?}",
            gateway
                .devices()
                .iter()
                .map(|d| &d.name)
                .collect::<Vec<_>>()
        );
        llm.stop_server().await;
        gateway.stop().await;
        return;
    }

    // The phone scans the QR code and shows its code.
    let payload = QrPayload::parse(&view.uri).unwrap();
    let phone = DeviceIdentity::generate();
    let phone_code = client::code_for(&payload, &phone);
    println!("phone shows {phone_code}");
    let seed = *phone.seed();
    let pairing = tokio::spawn(async move {
        client::pair(
            &payload,
            &DeviceIdentity::from_seed(seed),
            "Telefon testowy",
        )
        .await
    });
    let computer_code = loop {
        let v = events.recv().await.unwrap();
        if v.state == PairingState::Confirm {
            break v.code.unwrap();
        }
    };
    println!("computer shows {computer_code}");
    // The user compares both screens.
    gateway.confirm_pairing(computer_code == phone_code);
    let creds = pairing.await.unwrap().expect("pairing");
    println!("paired: device {}", creds.device_id);

    let conn = Connection::from_credentials(&creds).unwrap();
    let info = conn.info().await.unwrap();
    println!("modes on the computer: {:?}", info.modes);
    let audio = std::fs::read(&recording).unwrap();
    let ext = recording
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("wav");
    let t = Instant::now();
    let tr = conn.transcribe(audio, ext, Some("pl"), None).await.unwrap();
    println!(
        "transcription in {} s ({} segments, job {:?}):\n  {}",
        t.elapsed().as_secs(),
        tr.segments.len(),
        tr.job_id,
        tr.text
    );
    let t = Instant::now();
    let answer = conn
        .chat(
            vec![Turn {
                role: "user".into(),
                content: format!(
                    "Podaj jednym zdaniem, o czym jest ten tekst:\n\n{}",
                    tr.text
                ),
                ..Turn::default()
            }],
            None,
        )
        .await
        .unwrap();
    println!("chat in {} s: {answer}", t.elapsed().as_secs());
    let unpaired = Connection::unauthenticated(&host, creds.port, conn.fingerprint)
        .info()
        .await
        .unwrap_err();
    println!("request without a key: {}", unpaired.code());
    llm.stop_server().await;
    gateway.stop().await;
    let ok = !tr.text.trim().is_empty()
        && !answer.trim().is_empty()
        && unpaired.code() == "unauthorized";
    println!("\nM5 PHONE {}", if ok { "PASSED" } else { "FAILED" });
    if !ok {
        std::process::exit(1);
    }
}

fn reqwest_client() -> lokalsi_core::hf::Client {
    lokalsi_core::hf::client()
}
