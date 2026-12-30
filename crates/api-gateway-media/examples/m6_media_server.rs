//! Media endpoints of the local server on real engines (ADR 0032): speech,
//! transcription and images through `/v1/audio/speech`,
//! `/v1/audio/transcriptions` and `/v1/images/generations`, with an access key.
//!
//! cargo run --release -p lokalsi-api-gateway --example m6_media_server -- <work dir>
//!
//! Checks: the key is required; `/v1/models` lists the media models; a WAV
//! from the speech endpoint is sent back to the transcription endpoint and the
//! text must contain what was said (round trip, no recording needed), as
//! plain JSON and as SRT; an unknown model is a 404; with `IMAGE` an image
//! comes back as a PNG.
//!
//! `TTS=<model>/<variant>` (default `piper-pl-darkman/medium`), `STT=` (default
//! `whisper-tiny/q8_0`), `IMAGE=` (default none; e.g. `flux2-klein-4b/q4_0`).
//! `SEED_MODELS=<dir>;…` (`<model>/<variant>/<file>`); missing files are
//! downloaded and checked with sha256. `ENGINES=<dir>`, `BUDGET_MB=<n>`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use futures_util::StreamExt;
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
use lokalsi_engines_media::media::MediaService;
use lokalsi_engines_media::media_modes::MediaModes;
use lokalsi_engines_media::python::PythonEngine;
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;

struct Quiet;
impl EngineEvents for Quiet {}
impl MediaEvents for Quiet {}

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

fn multipart(fields: &[(&str, Option<&str>, &[u8])]) -> (String, Vec<u8>) {
    let boundary = "xLokalomatBoundaryx";
    let mut body = Vec::new();
    for (name, file, data) in fields {
        body.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"").as_bytes(),
        );
        if let Some(f) = file {
            body.extend_from_slice(
                format!("; filename=\"{f}\"\r\nContent-Type: application/octet-stream").as_bytes(),
            );
        }
        body.extend_from_slice(b"\r\n\r\n");
        body.extend_from_slice(data);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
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
    let tts_model = std::env::var("TTS").unwrap_or("piper-pl-darkman/medium".into());
    let stt_model = std::env::var("STT").unwrap_or("whisper-tiny/q8_0".into());
    let image_model = std::env::var("IMAGE").ok();
    for spec in [Some(&tts_model), Some(&stt_model), image_model.as_ref()]
        .into_iter()
        .flatten()
    {
        provide(&db, &catalog, &http, &seeds, &work, spec).await;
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
    let base = format!("http://{}/v1", server.addr());
    println!("server: {base}");
    let (_, key) = ApiKeys::new(&db).create("m6 test", None).unwrap();
    let mut ok = true;
    let mut check = |name: &str, pass: bool, detail: String| {
        println!("{} {name}: {detail}", if pass { "ok  " } else { "FAIL" });
        ok &= pass;
    };

    // 1. The key is required.
    for path in ["images/generations", "audio/speech", "audio/transcriptions"] {
        let r = http
            .post(format!("{base}/{path}"))
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        check(
            &format!("no key: {path}"),
            r.status() == 401,
            format!("HTTP {}", r.status()),
        );
    }

    // 2. The media models are listed.
    let m: Value = http
        .get(format!("{base}/models"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let kinds: Vec<String> = m["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|x| x["kind"].as_str().map(str::to_owned))
        .collect();
    check(
        "models",
        kinds.contains(&"tts".to_owned()) && kinds.contains(&"stt".to_owned()),
        format!("{kinds:?}"),
    );

    // 3. Speech: the engine installs itself on the first request.
    let said = "Dzień dobry, to jest krótki test.";
    let t = Instant::now();
    let r = http
        .post(format!("{base}/audio/speech"))
        .bearer_auth(&key)
        .json(&json!({"model": tts_model.replace('/', ":"), "input": said, "voice": "alloy"}))
        .send()
        .await
        .unwrap();
    let status = r.status();
    let wav = r.bytes().await.unwrap();
    check(
        "speech",
        status == 200 && wav.len() > 10_000 && wav.starts_with(b"RIFF"),
        format!(
            "HTTP {status}, {} KB in {} ms",
            wav.len() >> 10,
            t.elapsed().as_millis()
        ),
    );

    // 4. Transcription of that WAV (round trip), as JSON and as SRT.
    let t = Instant::now();
    let send = |format: &'static str| {
        let (ct, body) = multipart(&[
            ("file", Some("mowa.wav"), &wav),
            ("language", None, b"pl"),
            ("response_format", None, format.as_bytes()),
        ]);
        http.post(format!("{base}/audio/transcriptions"))
            .bearer_auth(&key)
            .header("content-type", ct)
            .body(body)
            .send()
    };
    let r = send("json").await.unwrap();
    let status = r.status();
    let v: Value = r.json().await.unwrap_or_default();
    let text = v["text"].as_str().unwrap_or_default().to_lowercase();
    check(
        "transcription",
        status == 200 && (text.contains("dobry") || text.contains("test")),
        format!(
            "HTTP {status}, {:?} in {} ms",
            text.trim(),
            t.elapsed().as_millis()
        ),
    );
    let srt = send("srt").await.unwrap().text().await.unwrap();
    check(
        "transcription as SRT",
        srt.contains("-->"),
        format!("{:?}", srt.lines().take(2).collect::<Vec<_>>()),
    );

    // 5. An unknown model is a 404 that points at /v1/models.
    let r = http
        .post(format!("{base}/audio/speech"))
        .bearer_auth(&key)
        .json(&json!({"model": "nie-ma:q4", "input": "x"}))
        .send()
        .await
        .unwrap();
    check(
        "unknown model",
        r.status() == 404,
        format!("HTTP {}", r.status()),
    );

    // 6. An image (only with IMAGE=...).
    if let Some(spec) = &image_model {
        let t = Instant::now();
        let r = http
            .post(format!("{base}/images/generations"))
            .bearer_auth(&key)
            .json(&json!({"model": spec.replace('/', ":"), "prompt": "latarnia morska o świcie, akwarela", "size": "1024x1024"}))
            .send()
            .await
            .unwrap();
        let status = r.status();
        let v: Value = r.json().await.unwrap_or_default();
        let png = v["data"][0]["b64_json"]
            .as_str()
            .and_then(|b| {
                base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b).ok()
            })
            .unwrap_or_default();
        check(
            "image",
            status == 200 && png.starts_with(&[0x89, b'P', b'N', b'G']),
            format!(
                "HTTP {status}, {} KB in {} s",
                png.len() >> 10,
                t.elapsed().as_secs()
            ),
        );
    } else {
        println!("skip image (set IMAGE=<model>/<variant>)");
    }

    println!("\nlog:");
    for l in server.log() {
        println!(
            "  {} {} {} {:?} {} ms",
            l.key, l.path, l.status, l.model, l.duration_ms
        );
    }
    server.stop();
    println!("\nM6 MEDIA SERVER {}", if ok { "PASSED" } else { "FAILED" });
    if !ok {
        std::process::exit(1);
    }
}
