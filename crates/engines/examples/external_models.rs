//! Models of Ollama and LM Studio on this computer (ADR 0069): lists what Lubito
//! finds, and asks one question to the models named after the work folder.
//!
//! cargo run -p lokalsi-engines --example external_models -- <work dir> [name …]
//!
//! `<work dir>/engines` keeps the engine; `CUDA_VISIBLE_DEVICES=-1` runs on the CPU.
//! `DRAFTER=<file>` replaces the models' own drafters (ADR 0074), e.g. a damaged one.
//! `IMAGE=<file.png>` is shown to models that can see.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use lokalsi_core::catalog::ModelFile;
use lokalsi_core::db::Db;
use lokalsi_core::external::{self, ExternalModel, Places};
use lokalsi_core::settings::AppSettings;
use lokalsi_engines::llama::{ChatMessage, ChatParams};
use lokalsi_engines::manifest::EngineManifest;
use lokalsi_engines::service::{EngineEvents, EngineService, LoadRequest};
use tokio_util::sync::CancellationToken;

struct Quiet;
impl EngineEvents for Quiet {}

fn request(m: &ExternalModel) -> LoadRequest {
    let variant = &m.model.variants[0];
    let local = |wanted: fn(&ModelFile) -> bool| {
        let file = variant.files.iter().find(|f| wanted(f))?;
        let found = m.files.iter().find(|f| f.path == file.path)?;
        Some(found.local.clone())
    };
    LoadRequest {
        model_id: m.model.id.clone(),
        variant_id: variant.id.clone(),
        name: format!("{} {}", m.model.name, variant.label),
        path: local(|f| !f.is_optional()).expect("a model file"),
        memory_estimate_mb: variant.memory_estimate_mb,
        supports_tools: false,
        ctx_size: Some(4096),
        ctx_limit: 4096,
        kv_compact: false,
        projector: local(ModelFile::is_projector),
        drafter: std::env::var_os("DRAFTER")
            .map(PathBuf::from)
            .or_else(|| local(ModelFile::is_drafter)),
        ngram_table: variant.ngram_table().is_some(),
        min_engine_version: None,
        moe: false,
        weights_fit_gpu: true,
    }
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let work = PathBuf::from(args.first().expect("work folder"));
    std::fs::create_dir_all(&work).unwrap();
    let db = Arc::new(Db::open(&work.join("app.db")).unwrap());
    let places = Places::from_settings(&AppSettings::default());
    for pass in ["first", "second"] {
        let started = Instant::now();
        let report = external::sync(&db, places.as_ref()).unwrap();
        println!(
            "{pass} scan: {} ms, changed: {}",
            started.elapsed().as_millis(),
            report.changed
        );
        for s in report.sources.iter().filter(|_| pass == "first") {
            println!("{s:?}");
        }
    }
    let models = external::models(&db).unwrap();
    for m in &models {
        let v = &m.model.variants[0];
        let problem = m.problem.map(|p| format!("{p:?}")).unwrap_or_default();
        println!(
            "{:<48} {:<24} {:>7} MB  {:<28} {problem}",
            m.model.name,
            v.label,
            v.total_size() / 1_000_000,
            m.model.features.join(","),
        );
    }

    let image = std::env::var("IMAGE").ok().map(|p| {
        use base64::Engine as _;
        let bytes = std::fs::read(p).unwrap();
        let data = base64::engine::general_purpose::STANDARD.encode(bytes);
        format!("data:image/png;base64,{data}")
    });
    let llm = EngineService::new(
        EngineManifest::llama_cpp(),
        db,
        reqwest::Client::new(),
        lokalsi_core::library::platform_key(),
        work.join("engines"),
        &work.join("logs"),
        Arc::new(Quiet),
    );
    llm.set_profile(Some(lokalsi_hwprobe::probe()));
    for name in &args[1..] {
        let Some(m) = models.iter().find(|m| m.model.name == *name) else {
            println!("\n{name}: not found");
            continue;
        };
        let req = request(m);
        let sees = req.projector.is_some();
        let images: Vec<String> = image.iter().filter(|_| sees).cloned().collect();
        let question = match images.is_empty() {
            true => "What is the capital of Poland? Answer with one word.",
            false => "What is in this picture? Answer with one short sentence.",
        };
        let messages = [ChatMessage {
            role: "user".into(),
            content: Some(question.into()),
            tool_calls: None,
            tool_call_id: None,
            images,
        }];
        let params = ChatParams {
            temperature: Some(0.0),
            max_tokens: Some(200),
            ..Default::default()
        };
        let started = Instant::now();
        let out = llm
            .complete(
                &req,
                &messages,
                &params,
                &CancellationToken::new(),
                &mut |_| {},
            )
            .await;
        let secs = started.elapsed().as_secs();
        match out {
            Ok(o) => println!("\n{} ({secs} s): {}", req.name, o.content.trim()),
            Err((code, detail)) => println!("\n{} ({secs} s): ERROR {code}: {detail}", req.name),
        }
    }
    llm.stop_server().await;
}
