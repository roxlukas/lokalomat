//! The MCP server of the local server on real engines (ADR 0033), driven the
//! way Claude Code drives it: through the stdio bridge `lokalomat-mcp`.
//!
//! cargo build --release -p lokalsi-mcp-bridge
//! cargo run --release -p lokalsi-api-gateway --example m7_mcp_server -- <work dir>
//!
//! Checks: a wrong key is answered with an error; `initialize` and
//! `tools/list`; `list_models`; `chat`; `speak` → resource → `resources/read`
//! (a WAV); `transcribe` of that resource (round trip); `decide`;
//! `list_pipelines` and `run_pipeline` (a one-step chat pipeline); with
//! `IMAGE` also `generate_image` (an inline PNG plus a resource).
//!
//! `CHAT=<model>/<variant>` (default `qwen3.5-4b/q4_k_m`), `DECISION=` (default
//! `basal-2.0-mini/q8_0`), `TTS=` (default `piper-pl-darkman/medium`), `STT=`
//! (default `whisper-tiny/q8_0`), `IMAGE=` (default none). `SEED_MODELS=<dir>;…`,
//! `ENGINES=<dir>`, `BUDGET_MB=<n>`, `BRIDGE=<path of lokalomat-mcp>`.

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
use lokalsi_engines_media::automation::{AutomationEvents, AutomationRunner};
use lokalsi_engines_media::media::MediaService;
use lokalsi_engines_media::media_modes::MediaModes;
use lokalsi_engines_media::python::PythonEngine;
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

struct Quiet;
impl EngineEvents for Quiet {}
impl MediaEvents for Quiet {}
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
    let tts_model = std::env::var("TTS").unwrap_or("piper-pl-darkman/medium".into());
    let stt_model = std::env::var("STT").unwrap_or("whisper-tiny/q8_0".into());
    let image_model = std::env::var("IMAGE").ok();
    let chat_model = std::env::var("CHAT").unwrap_or("qwen3.5-4b/q4_k_m".into());
    let decision_model = std::env::var("DECISION").unwrap_or("basal-2.0-mini/q8_0".into());
    for spec in [
        Some(&tts_model),
        Some(&stt_model),
        Some(&chat_model),
        Some(&decision_model),
        image_model.as_ref(),
    ]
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
    lokalsi_automations::migrate(&db).unwrap();
    let pipelines = AutomationRunner::new(db.clone(), Arc::clone(&modes), Arc::new(Quiet));
    let server = OpenAiServer::start(
        &ServerConfig {
            bind: "127.0.0.1".parse().unwrap(),
            port: 0,
        },
        ModesServer::new(Arc::clone(modes.modes()), resolver.clone()),
        Some(MediaServer::with_pipelines(Arc::clone(&modes), resolver, pipelines).extension()),
    )
    .await
    .unwrap();
    let base = format!("http://{}/v1", server.addr());
    println!("server: {base}");
    let (_, key) = ApiKeys::new(&db).create("m7 test", None).unwrap();
    let pipeline = {
        let chain = lokalsi_core::pipelines::Pipeline {
            id: None,
            name: "Streszczenie".into(),
            template: None,
            steps: vec![{
                let mut s =
                    lokalsi_core::pipelines::Step::new(lokalsi_core::pipelines::StepMode::Chat);
                s.prompt = Some("Streść jednym zdaniem: {{input}}".into());
                s
            }],
        };
        lokalsi_automations::Automations::new(&db)
            .save(&lokalsi_automations::Automation {
                id: None,
                name: chain.name.clone(),
                template: None,
                graph: lokalsi_automations::from_pipeline(&chain),
            })
            .unwrap()
    };
    println!("pipeline {} saved", pipeline.name);

    let bridge = std::env::var("BRIDGE")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            let exe = std::env::current_exe().unwrap();
            exe.parent()
                .unwrap()
                .parent()
                .unwrap()
                .join(if cfg!(windows) {
                    "lokalomat-mcp.exe"
                } else {
                    "lokalomat-mcp"
                })
        });
    assert!(
        bridge.is_file(),
        "build the bridge first: {}",
        bridge.display()
    );
    let url = format!("http://{}", server.addr());
    let mut ok = true;
    let mut check = |name: &str, pass: bool, detail: String| {
        println!("{} {name}: {detail}", if pass { "ok  " } else { "FAIL" });
        ok &= pass;
    };

    // 1. A wrong key is an error for the request, not a hang.
    let mut bad = Bridge::start(&bridge, &url, "lk-nope.nope");
    let r = bad.call("ping", json!({})).await;
    check(
        "wrong key",
        r["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("refused")),
        r.to_string(),
    );
    bad.stop().await;

    let mut mcp = Bridge::start(&bridge, &url, &key);

    // 2. Handshake and tools.
    let init = mcp
        .call(
            "initialize",
            json!({
                "protocolVersion": "2025-06-18", "capabilities": {},
                "clientInfo": { "name": "m7 acceptance", "version": "1" }
            }),
        )
        .await;
    check(
        "initialize",
        init["result"]["serverInfo"]["name"] == "lokalomat",
        init["result"]["protocolVersion"].to_string(),
    );
    mcp.notify("notifications/initialized").await;
    let tools = mcp.call("tools/list", json!({})).await;
    let names: Vec<String> = tools["result"]["tools"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|t| t["name"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    check("tools/list", names.len() == 9, format!("{names:?}"));

    // 3. Models.
    let r = mcp.tool("list_models", json!({})).await;
    let models = r["result"]["structuredContent"]["models"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let kinds: Vec<&str> = models.iter().filter_map(|m| m["slot"].as_str()).collect();
    check(
        "list_models",
        ["chat", "decision", "tts", "stt"]
            .iter()
            .all(|k| kinds.contains(k)),
        format!("{kinds:?}"),
    );

    // 4. Chat (the engine and the model install and load on the first call).
    let t = Instant::now();
    let r = mcp
        .tool("chat", json!({ "prompt": "Jaka jest stolica Polski? Odpowiedz jednym słowem.", "max_tokens": 200 }))
        .await;
    let answer = r["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    check(
        "chat",
        r["result"]["isError"].is_null() && answer.to_lowercase().contains("warszaw"),
        format!("{:?} in {} s", answer.trim(), t.elapsed().as_secs()),
    );

    // 5. Speech as a resource, read back, and transcribed again.
    let said = "Dzień dobry, to jest krótki test.";
    let t = Instant::now();
    let r = mcp.tool("speak", json!({ "text": said })).await;
    let uri = r["result"]["content"][1]["uri"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    check(
        "speak",
        uri.starts_with("lokalomat://file/"),
        format!("{uri} in {} s", t.elapsed().as_secs()),
    );
    let listed = mcp.call("resources/list", json!({})).await;
    check(
        "resources/list",
        listed["result"]["resources"][0]["mimeType"] == "audio/wav"
            && listed["result"]["resources"][0]["_meta"]["kind"] == "speech",
        listed["result"]["resources"][0].to_string(),
    );
    let read = mcp.call("resources/read", json!({ "uri": uri })).await;
    let wav = read["result"]["contents"][0]["blob"]
        .as_str()
        .and_then(|b| base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b).ok())
        .unwrap_or_default();
    check(
        "resources/read",
        wav.starts_with(b"RIFF") && wav.len() > 10_000,
        format!("{} KB", wav.len() >> 10),
    );
    let r = mcp
        .tool("transcribe", json!({ "resource": uri, "language": "pl" }))
        .await;
    let heard = r["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_lowercase();
    check(
        "transcribe",
        heard.contains("dobry") || heard.contains("test"),
        format!("{:?}", heard.trim()),
    );

    // 6. A typed decision.
    let t = Instant::now();
    let r = mcp
        .tool("decide", json!({
            "state": "KUP TERAZ!!! Tylko dziś 90% zniżki, kliknij w link i wygraj iPhone'a.",
            "questions": [{ "id": "spam", "instructions": "Czy ta wiadomość jest spamem?", "type": "yes_no" }]
        }))
        .await;
    let label = r["result"]["structuredContent"]["answers"][0]["label"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    check(
        "decide",
        label == "yes",
        format!("{label} in {} s", t.elapsed().as_secs()),
    );

    // 7. A saved pipeline.
    let r = mcp.tool("list_pipelines", json!({})).await;
    check(
        "list_pipelines",
        r["result"]["structuredContent"]["pipelines"][0]["name"] == "Streszczenie",
        r["result"]["content"][0]["text"].to_string(),
    );
    let r = mcp
        .tool("run_pipeline", json!({
            "pipeline": "Streszczenie",
            "text": "Lokalomat uruchamia modele sztucznej inteligencji na komputerze użytkownika, bez wysyłania danych do chmury."
        }))
        .await;
    let summary = r["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    check(
        "run_pipeline",
        r["result"]["isError"].is_null() && !summary.trim().is_empty(),
        format!("{:?}", summary.trim()),
    );

    // 8. An image (only with IMAGE=...).
    if let Some(spec) = &image_model {
        let t = Instant::now();
        let r = mcp
            .tool("generate_image", json!({ "prompt": "latarnia morska o świcie, akwarela", "model": spec.replace('/', ":") }))
            .await;
        let content = &r["result"]["content"];
        let png = content[0]["data"]
            .as_str()
            .and_then(|b| {
                base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b).ok()
            })
            .unwrap_or_default();
        check(
            "generate_image",
            png.starts_with(&[0x89, b'P', b'N', b'G']) && content[1]["type"] == "resource_link",
            format!("{} KB in {} s", png.len() >> 10, t.elapsed().as_secs()),
        );
    } else {
        println!("skip image (set IMAGE=<model>/<variant>)");
    }

    mcp.stop().await;
    println!("\nlog:");
    for l in server.log() {
        println!(
            "  {} {} {} {:?} {} ms",
            l.key, l.path, l.status, l.model, l.duration_ms
        );
    }
    server.stop();
    println!("\nM7 MCP SERVER {}", if ok { "PASSED" } else { "FAILED" });
    if !ok {
        std::process::exit(1);
    }
}

/// `lokalomat-mcp` as a child process, spoken to line by line.
struct Bridge {
    child: Child,
    stdin: ChildStdin,
    lines: tokio::io::Lines<BufReader<ChildStdout>>,
    next_id: u64,
}

impl Bridge {
    fn start(bridge: &Path, url: &str, key: &str) -> Bridge {
        let mut child = Command::new(bridge)
            .env("LOKALOMAT_URL", url)
            .env("LOKALOMAT_API_KEY", key)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .expect("start lokalomat-mcp");
        let stdin = child.stdin.take().unwrap();
        let lines = BufReader::new(child.stdout.take().unwrap()).lines();
        Bridge {
            child,
            stdin,
            lines,
            next_id: 1,
        }
    }

    async fn send(&mut self, message: Value) {
        self.stdin
            .write_all(format!("{message}\n").as_bytes())
            .await
            .unwrap();
        self.stdin.flush().await.unwrap();
    }

    async fn notify(&mut self, method: &str) {
        self.send(json!({ "jsonrpc": "2.0", "method": method }))
            .await;
    }

    async fn call(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
            .await;
        let line =
            tokio::time::timeout(std::time::Duration::from_secs(1800), self.lines.next_line())
                .await
                .expect("answer in time")
                .unwrap()
                .expect("the bridge closed stdout");
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["id"], id, "{line}");
        v
    }

    async fn tool(&mut self, name: &str, arguments: Value) -> Value {
        self.call(
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
        )
        .await
    }

    async fn stop(mut self) {
        drop(self.stdin);
        let _ = tokio::time::timeout(std::time::Duration::from_secs(5), self.child.wait()).await;
    }
}
