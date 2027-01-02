//! M4 acceptance run without the UI (PRD §13):
//! 1. installs the Python engines from scratch (uv → Python → environment),
//! 2. saves a voice profile from the first 20 s of a recording (with consent),
//! 3. speaks Polish text with Piper and with the cloned voice,
//! 4. optionally (`VERIFY=1`) transcribes the cloned speech with whisper.cpp
//!    and prints the word error rate against the text.
//!
//! cargo run -p lokalsi-engines-media --example m4_acceptance -- <work dir> <reference.wav>
//!
//! `SEED_MODELS=<dir>` copies already downloaded model files from
//! `<dir>/<model>/<variant>/` (checked against the catalog sha256).
//! `CLONER=voxcpm2:bf16` tests another cloning model than Chatterbox V3.
//! `TEXT=...` replaces the spoken text (a short one for slow CPUs).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use futures_util::StreamExt;
use lokalsi_core::catalog::{Catalog, Model, Variant};
use lokalsi_core::db::Db;
use lokalsi_core::jobs::{JobStatus, Jobs};
use lokalsi_core::voices::{self, NewVoice, Voices};
use lokalsi_engines::manifest::EngineManifest;
use lokalsi_engines::scheduler::Scheduler;
use lokalsi_engines::service::{EngineEvents, EngineService, EngineStatus};
use lokalsi_engines_media::audio;
use lokalsi_engines_media::media::{
    MediaEvents, MediaService, TranscribeRequest, TtsRequest, VoiceRef,
};
use lokalsi_engines_media::python::{PyEnv, PythonEngine};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

const TEXT: &str = "Dzień dobry. Nazywam się Studio Lokalsi i mówię po polsku. \
Ten tekst przeczytał lektor sklonowany z dwudziestosekundowej próbki głosu, \
a wszystko działa na tym komputerze, bez wysyłania danych do internetu.";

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

fn sha256_of(path: &Path) -> String {
    use std::io::Read;
    let mut h = Sha256::new();
    let mut f = std::fs::File::open(path).unwrap();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf).unwrap();
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    hex::encode(h.finalize())
}

async fn fetch(http: &reqwest::Client, url: &str, dest: &Path, sha: &str, seed: Option<&Path>) {
    if dest.is_file() {
        return;
    }
    std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
    if let Some(seed) = seed.filter(|s| s.is_file()) {
        std::fs::copy(seed, dest).unwrap();
        assert_eq!(
            sha256_of(dest),
            sha,
            "checksum of the seeded {}",
            dest.display()
        );
        return;
    }
    println!(
        "downloading {}",
        dest.file_name().unwrap().to_string_lossy()
    );
    let part = dest.with_extension("part");
    let resp = http
        .get(url)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let mut file = tokio::fs::File::create(&part).await.unwrap();
    let mut hasher = Sha256::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.unwrap();
        hasher.update(&chunk);
        file.write_all(&chunk).await.unwrap();
    }
    file.flush().await.unwrap();
    drop(file);
    assert_eq!(hex::encode(hasher.finalize()), sha, "checksum of {url}");
    std::fs::rename(part, dest).unwrap();
}

/// Downloads (or seeds) every file of a variant into the app's layout.
async fn model_files(
    http: &reqwest::Client,
    work: &Path,
    m: &Model,
    v: &Variant,
) -> Vec<(String, PathBuf)> {
    let seed = std::env::var_os("SEED_MODELS").map(PathBuf::from);
    let mut files = Vec::new();
    for f in &v.files {
        let dest = work
            .join("models")
            .join(&m.id)
            .join(&v.id)
            .join(f.file_name());
        let seeded = seed
            .as_ref()
            .map(|s| s.join(&m.id).join(&v.id).join(f.file_name()));
        fetch(http, &f.url(), &dest, &f.sha256, seeded.as_deref()).await;
        files.push((f.role.clone().unwrap_or_else(|| "model".into()), dest));
    }
    files
}

fn words(s: &str) -> Vec<String> {
    s.split_whitespace()
        .map(|w| {
            w.chars()
                .filter(|c| c.is_alphanumeric())
                .collect::<String>()
                .to_lowercase()
        })
        .filter(|w| !w.is_empty())
        .collect()
}

fn wer(reference: &[String], hyp: &[String]) -> f64 {
    let mut prev: Vec<usize> = (0..=hyp.len()).collect();
    for (i, r) in reference.iter().enumerate() {
        let mut cur = vec![i + 1; hyp.len() + 1];
        for (j, h) in hyp.iter().enumerate() {
            cur[j + 1] = (prev[j] + usize::from(r != h))
                .min(prev[j + 1] + 1)
                .min(cur[j] + 1);
        }
        prev = cur;
    }
    prev[hyp.len()] as f64 / reference.len().max(1) as f64
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let work = PathBuf::from(&args[1]);
    let reference = PathBuf::from(&args[2]);
    std::fs::create_dir_all(&work).unwrap();

    let profile = lokalsi_hwprobe::probe();
    let budget = lokalsi_hwprobe::budget(&profile, 70);
    println!("budget: {} MB ({:?})", budget.main_mb, budget.kind);
    let db = Arc::new(Db::open(&work.join("app.db")).unwrap());
    let http = reqwest::Client::new();
    let platform = lokalsi_core::library::platform_key();
    let scheduler = Scheduler::new();
    scheduler.set_budget(Some(budget.main_mb));
    let tts = PythonEngine::new(
        db.clone(),
        http.clone(),
        platform.clone(),
        work.join("engines"),
        &work.join("logs"),
        Arc::new(Print),
    );
    tts.set_profile(Some(profile.clone()));
    tts.set_scheduler(Arc::clone(&scheduler));
    let whisper = EngineService::new(
        EngineManifest::whisper_cpp(),
        db.clone(),
        http.clone(),
        platform.clone(),
        work.join("engines"),
        &work.join("logs"),
        Arc::new(Print),
    );
    whisper.set_profile(Some(profile.clone()));
    let sd = EngineService::new(
        EngineManifest::sd_cpp(),
        db.clone(),
        http.clone(),
        platform,
        work.join("engines"),
        &work.join("logs"),
        Arc::new(Print),
    );
    let media = MediaService::new(
        db.clone(),
        whisper,
        sd,
        Arc::clone(&tts),
        Arc::clone(&scheduler),
        Arc::new(Print),
        work.clone(),
        work.join("logs"),
    );

    let catalog = Catalog::embedded().unwrap();
    let cloner =
        std::env::var("CLONER").unwrap_or_else(|_| "chatterbox-multilingual:v3".to_owned());
    let (cloner, cloner_variant) = cloner.split_once(':').expect("CLONER=<model>:<variant>");
    let cloner_env = PyEnv::from_engine(&catalog.model(cloner).unwrap().engine).unwrap();

    // 1. One-button installation of both environments on a clean folder.
    for env in [PyEnv::Piper, cloner_env] {
        let t = Instant::now();
        tts.install(env, false).await.unwrap();
        let s = tts.status(env);
        println!(
            "install {}: {} s, backend {}, {} MB on disk",
            env.id(),
            t.elapsed().as_secs(),
            s.installed.as_ref().unwrap().backend,
            s.disk_size.unwrap_or(0) >> 20
        );
    }

    // 2. A voice profile from the first 20 s of the recording.
    let mono = audio::decode_mono(&reference).unwrap().slice(0, 20_000);
    let quality = audio::quality(&mono);
    println!(
        "voice sample: {} ms, quality {:?} {:?} (speech {:.0} dBFS, noise {:.0} dBFS)",
        mono.duration_ms(),
        quality.level,
        quality.issues,
        quality.speech_db,
        quality.noise_db
    );
    let vdir = voices::voices_dir(&work);
    std::fs::create_dir_all(&vdir).unwrap();
    let file = voices::new_sample_file();
    audio::write_wav(&vdir.join(&file), &mono).unwrap();
    let voice = Voices::new(&db)
        .create(&NewVoice {
            name: "Próbka 20 s",
            language: "pl",
            model_id: Some(cloner),
            sample_file: &file,
            sample_ms: mono.duration_ms(),
            quality: serde_json::to_value(&quality).unwrap(),
            consent: true,
            consent_text: "To mój głos albo mam zgodę tej osoby.",
            source: "upload",
        })
        .unwrap();
    println!(
        "voice saved: id {} consent at {}",
        voice.id, voice.consent_at
    );

    // 3. Speech jobs.
    let pick = |id: &str, variant: &str| {
        let m = catalog.models.iter().find(|m| m.id == id).unwrap().clone();
        let v = m.variant(variant).unwrap().clone();
        (m, v)
    };
    let text = std::env::var("TEXT").unwrap_or_else(|_| TEXT.to_owned());
    let mut cloned_wav = None;
    for (id, variant, cloned) in [
        ("piper-pl-darkman", "medium", false),
        (cloner, cloner_variant, true),
        (cloner, cloner_variant, true),
    ] {
        let (m, v) = pick(id, variant);
        let files = model_files(&http, &work, &m, &v).await;
        let req = TtsRequest {
            model_id: m.id.clone(),
            variant_id: v.id.clone(),
            model_name: format!("{} {}", m.name, v.label),
            license: m.license.name.clone(),
            engine: m.engine.clone(),
            files,
            memory_estimate_mb: v.memory_estimate_mb,
            text: text.clone(),
            language: "pl".into(),
            voice: cloned.then(|| VoiceRef {
                id: voice.id,
                name: voice.name.clone(),
                sample: voices::sample_path(&work, &voice),
            }),
            params: BTreeMap::new(),
        };
        let job = media.create_tts(&req).unwrap();
        Arc::clone(&media).run_tts(job.id, req).await;
        let job = Jobs::new(&db).get(job.id).unwrap().unwrap();
        let audio_ms = job.outputs["duration_ms"].as_u64().unwrap_or(0);
        let took = job.duration_ms.unwrap_or(0).max(1) as f64;
        println!(
            "tts {id}{}: {:?} {:?} – {} ms of audio in {} ms (×{:.2} realtime, {})",
            if cloned { " (cloned voice)" } else { "" },
            job.status,
            job.error,
            audio_ms,
            took,
            audio_ms as f64 / took,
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
        if cloned {
            cloned_wav = Some(PathBuf::from(job.outputs["files"][0].as_str().unwrap()));
        }
        println!(
            "  memory: {:?}",
            scheduler
                .status()
                .items
                .iter()
                .map(|i| (&i.name, i.memory_mb))
                .collect::<Vec<_>>()
        );
    }

    // 4. Is the cloned speech intelligible Polish?
    if std::env::var("VERIFY").is_ok_and(|v| v == "1") {
        let (wm, wv) = pick("whisper-large-v3-turbo", "q5_0");
        let files = model_files(&http, &work, &wm, &wv).await;
        let req = TranscribeRequest {
            model_id: wm.id.clone(),
            variant_id: wv.id.clone(),
            model_name: format!("{} {}", wm.name, wv.label),
            model_path: files[0].1.clone(),
            memory_estimate_mb: wv.memory_estimate_mb,
            input: cloned_wav.unwrap(),
            language: "pl".into(),
            translate: false,
        };
        let job = media.create_transcription(&req).unwrap();
        Arc::clone(&media).run_transcription(job.id, req).await;
        let job = Jobs::new(&db).get(job.id).unwrap().unwrap();
        assert_eq!(job.status, JobStatus::Done, "{:?}", job.error);
        println!("whisper heard: {}", job.text);
        println!(
            "WER vs text: {:.1}%",
            100.0 * wer(&words(&text), &words(&job.text))
        );
    }

    // 5. "Napraw środowisko" rebuilds an environment from scratch.
    let t = Instant::now();
    tts.install(PyEnv::Piper, true).await.unwrap();
    println!(
        "repair piper: {} s, current: {}",
        t.elapsed().as_secs(),
        tts.is_current(PyEnv::Piper)
    );
    tts.stop_all().await;
}
