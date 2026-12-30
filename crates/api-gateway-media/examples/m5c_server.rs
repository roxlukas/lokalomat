//! M5c acceptance for the local OpenAI-compatible server (ADR 0025), without
//! the UI: the real server with the app's modes on 127.0.0.1, an access key,
//! and an OpenAI-style client.
//!
//! cargo run --release -p lokalsi-api-gateway --example m5c_server -- <work dir>
//!
//! Checks: no key → 401; `/v1/models`; a streamed answer (the engine and the
//! model load on the first request); a tool call (`tools` + `tool_choice`);
//! a decision through `/v1/systemone`; a Workshop-style chat at the same time
//! as a server request; the server is not reachable on the LAN address.
//!
//! `CHAT=<model>/<variant>` (default `qwen3.5-4b/q4_k_m`), `DECISION=` (default
//! `basal-2.0-mini/q8_0`). `SEED_MODELS=<dir>;…` (`<model>/<variant>/<file>`);
//! missing files are downloaded and checked with sha256. `ENGINES=<dir>`,
//! `BUDGET_MB=<n>`.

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
use lokalsi_engines::llama::ChatMessage;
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
use tokio_util::sync::CancellationToken;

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

/// Reads an SSE chat stream: (content, number of chunks, saw [DONE]).
async fn read_stream(resp: reqwest::Response) -> (String, usize, bool) {
    let text = resp.text().await.unwrap();
    let mut content = String::new();
    let mut chunks = 0;
    let mut done = false;
    for line in text.lines() {
        let Some(data) = line.strip_prefix("data: ") else {
            continue;
        };
        if data == "[DONE]" {
            done = true;
            continue;
        }
        chunks += 1;
        if let Ok(v) = serde_json::from_str::<Value>(data)
            && let Some(c) = v["choices"][0]["delta"]["content"].as_str()
        {
            content.push_str(c);
        }
    }
    (content, chunks, done)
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
    provide(
        &db,
        &catalog,
        &http,
        &seeds,
        &work,
        &std::env::var("CHAT").unwrap_or("qwen3.5-4b/q4_k_m".into()),
    )
    .await;
    provide(
        &db,
        &catalog,
        &http,
        &seeds,
        &work,
        &std::env::var("DECISION").unwrap_or("basal-2.0-mini/q8_0".into()),
    )
    .await;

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
    let (_, key) = ApiKeys::new(&db).create("m5c test", None).unwrap();
    let mut ok = true;
    let mut check = |name: &str, pass: bool, detail: String| {
        println!("{} {name}: {detail}", if pass { "ok  " } else { "FAIL" });
        ok &= pass;
    };

    // 1. No key.
    let r = http
        .post(format!("{base}/chat/completions"))
        .json(&json!({"messages": []}))
        .send()
        .await
        .unwrap();
    check("no key", r.status() == 401, format!("HTTP {}", r.status()));

    // 2. Models.
    let m: Value = http
        .get(format!("{base}/models"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let ids: Vec<String> = m["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["id"].as_str().unwrap().to_owned())
        .collect();
    check("models", ids.len() >= 3, format!("{ids:?}"));

    // 3. Streamed answer; the first request installs llama.cpp and loads the model.
    let t = Instant::now();
    let r = http
        .post(format!("{base}/chat/completions"))
        .bearer_auth(&key)
        .json(&json!({"model": "default", "stream": true, "messages": [{"role": "user", "content": "Odpowiedz jednym słowem: jaka jest stolica Polski?"}]}))
        .send()
        .await
        .unwrap();
    let status = r.status();
    let (content, chunks, done) = read_stream(r).await;
    check(
        "stream (first request)",
        status == 200 && chunks > 1 && done && content.to_lowercase().contains("warszaw"),
        format!(
            "{chunks} chunks in {} ms: {:?}",
            t.elapsed().as_millis(),
            content.trim()
        ),
    );
    let t = Instant::now();
    let r = http
        .post(format!("{base}/chat/completions"))
        .bearer_auth(&key)
        .json(&json!({"stream": true, "messages": [{"role": "user", "content": "Policz od 1 do 5."}]}))
        .send()
        .await
        .unwrap();
    let (content, chunks, _) = read_stream(r).await;
    check(
        "stream (warm)",
        chunks > 1,
        format!(
            "{chunks} chunks in {} ms: {:?}",
            t.elapsed().as_millis(),
            content.trim()
        ),
    );

    // 4. Tool call.
    let t = Instant::now();
    let tools = json!([{"type": "function", "function": {"name": "get_weather", "description": "Current weather in a city", "parameters": {"type": "object", "properties": {"city": {"type": "string"}}, "required": ["city"]}}}]);
    let v: Value = http
        .post(format!("{base}/chat/completions"))
        .bearer_auth(&key)
        .json(&json!({"messages": [{"role": "user", "content": "Jaka jest teraz pogoda w Krakowie?"}], "tools": tools, "tool_choice": "required"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let call = &v["choices"][0]["message"]["tool_calls"][0]["function"];
    check(
        "tool call",
        call["name"] == "get_weather" && call["arguments"].as_str().unwrap_or("").contains("Krak"),
        format!(
            "{} {} in {} ms (usage {})",
            call["name"],
            call["arguments"],
            t.elapsed().as_millis(),
            v["usage"]
        ),
    );

    // 5. Decision.
    let t = Instant::now();
    let r = http
        .post(format!("{base}/systemone"))
        .bearer_auth(&key)
        .json(&json!({"state": "WYGRAŁEŚ iPhone'a! Kliknij link i podaj numer karty!", "questions": {"spam": {"type": "noul", "instructions": "Czy to spam?"}}}))
        .send()
        .await
        .unwrap();
    let status = r.status();
    let v: Value = r.json().await.unwrap();
    let p = v["answers"]["spam"]["noul"].as_f64().unwrap_or(-1.0);
    check(
        "decision",
        status == 200 && p > 0.5,
        format!("P(spam) = {p:.2} in {} ms", t.elapsed().as_millis()),
    );

    // 6. Workshop chat and a server request at the same time.
    let t = Instant::now();
    let msgs = [ChatMessage::text("user", "Napisz jedno zdanie o morzu.")];
    // Capped like the server request: a thinking model with no limit can run
    // until the context window is full (ADR 0025).
    let params = lokalsi_engines::llama::ChatParams {
        max_tokens: Some(1024),
        ..Default::default()
    };
    let mut progress = ();
    let cancel = CancellationToken::new();
    let workshop = modes.chat(&msgs, None, &params, &mut progress, &cancel);
    let api = http
        .post(format!("{base}/chat/completions"))
        .bearer_auth(&key)
        .json(&json!({"messages": [{"role": "user", "content": "Napisz jedno zdanie o górach."}], "max_tokens": 1024}))
        .send();
    let (w, a) = tokio::join!(workshop, api);
    let a_status = a.as_ref().map(|r| r.status().as_u16()).unwrap_or(0);
    // Both must be served; a thinking model may use the whole 1024-token limit
    // before it answers, which the Workshop reports as `no_result`.
    let served = w
        .as_ref()
        .map(|_| true)
        .unwrap_or_else(|e| e.code == "no_result");
    check(
        "workshop + server together",
        served && a_status == 200,
        format!(
            "workshop {:?}, server HTTP {a_status}, {} ms",
            w.as_ref().map(|x| x.0.chars().take(60).collect::<String>()),
            t.elapsed().as_millis()
        ),
    );

    // 7. Not on the LAN address.
    if let Some(ip) = lokalsi_api_gateway::server::lan_ip() {
        let lan = format!("http://{ip}:{}/health", server.addr().port());
        let r = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(3))
            .build()
            .unwrap()
            .get(&lan)
            .send()
            .await;
        check(
            "not on the LAN",
            r.is_err(),
            format!("{lan}: {}", if r.is_err() { "refused" } else { "ANSWERED" }),
        );
    }

    println!("\nlog:");
    for l in server.log() {
        println!(
            "  {} {} {} {:?} {} ms stream={}",
            l.key, l.path, l.status, l.model, l.duration_ms, l.stream
        );
    }
    println!(
        "memory: {:?}",
        scheduler
            .status()
            .items
            .iter()
            .map(|i| format!("{} {}", i.key, i.name))
            .collect::<Vec<_>>()
    );
    server.stop();
    modes.decider().stop_server().await;
    llm.stop_server().await;
    println!("\nM5c SERVER {}", if ok { "PASSED" } else { "FAILED" });
    if !ok {
        std::process::exit(1);
    }
}
