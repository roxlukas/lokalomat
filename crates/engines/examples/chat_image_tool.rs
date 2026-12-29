//! The `image_create` round of a chat with a real llama-server (ADR 0071): a fake image
//! mode needs almost the whole card, so the scheduler must unload the chat model, and the
//! chat must load it back to finish the answer. Prints what the pills would show.
//!
//! cargo run -p lokalsi-engines --example chat_image_tool -- <work dir> <model.gguf> <estimate MB>
//!
//! `ENGINES=<dir>` – engines folder to reuse (default `<work dir>/engines`);
//! `SEED_DB=<app.db>` – database that already knows the installed engine (first run only).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lokalsi_core::chats::{Chats, Message, MessageStatus, Role};
use lokalsi_core::db::Db;
use lokalsi_core::jobs::{Job, JobKind, JobStatus, Jobs, NewJob};
use lokalsi_engines::builtin::BuiltinTools;
use lokalsi_engines::images::ImageMaker;
use lokalsi_engines::llama::ChatParams;
use lokalsi_engines::manifest::EngineManifest;
use lokalsi_engines::modes::{ModeError, Progress};
use lokalsi_engines::scheduler::Scheduler;
use lokalsi_engines::service::{EngineEvents, EngineService, LoadRequest};
use lokalsi_engines::tools::BoxFuture;
use tokio_util::sync::CancellationToken;

const BUDGET_MB: u64 = 8_000;
const IMAGE_MB: u64 = 7_000;

struct Print(Instant, Mutex<String>);

impl EngineEvents for Print {
    fn chat_updated(&self, m: &Message) {
        let tools: Vec<String> = m
            .tool_calls
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| {
                format!(
                    "{}={} {} {}",
                    c["function_name"], c["status"], c["stage"], c["progress"]
                )
            })
            .collect();
        let line = format!("{} {tools:?}", m.status.as_str());
        let mut last = self.1.lock().unwrap();
        if *last != line {
            println!("{:6.1} s  {line}", self.0.elapsed().as_secs_f32());
            *last = line;
        }
    }
}

struct FakeImages {
    db: Arc<Db>,
    scheduler: Arc<Scheduler>,
    file: PathBuf,
}

impl ImageMaker for FakeImages {
    fn ready(&self) -> bool {
        true
    }

    fn make<'a>(
        &'a self,
        prompt: &'a str,
        aspect: &'a str,
        progress: &'a mut dyn Progress,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Job, ModeError>> {
        Box::pin(async move {
            let jobs = Jobs::new(&self.db);
            let new = NewJob {
                model_id: None,
                variant_id: None,
                model_name: "Fake",
                engine: "fake",
                params: serde_json::json!({}),
                inputs: serde_json::json!({}),
                text: prompt,
            };
            let id = jobs.create(JobKind::Image, &new).unwrap().id;
            progress.job(id);
            let _lease = self
                .scheduler
                .acquire(id, "fake", "Fake", IMAGE_MB, cancel)
                .await
                .ok_or_else(|| ModeError::new("cancelled", ""))?;
            println!(
                "          picture {aspect}, chat model unloaded: {}",
                !self
                    .scheduler
                    .status()
                    .items
                    .iter()
                    .any(|i| i.key == "resident:llama-cpp")
            );
            for (status, share) in [
                (JobStatus::Preparing, None),
                (JobStatus::LoadingModel, None),
                (JobStatus::Running, Some(0.3)),
                (JobStatus::Running, Some(0.8)),
            ] {
                jobs.set_status(id, status, None).unwrap();
                if let Some(p) = share {
                    jobs.set_progress(id, Some(p)).unwrap();
                }
                tokio::time::sleep(Duration::from_millis(900)).await;
            }
            jobs.save_outputs(id, &serde_json::json!({ "files": [self.file] }), None, None)
                .unwrap();
            jobs.set_status(id, JobStatus::Done, None).unwrap();
            Ok(jobs.get(id).unwrap().unwrap())
        })
    }
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let work = PathBuf::from(&args[1]);
    let estimate: u64 = args[3].parse().expect("estimate in MB");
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
    let file = work.join("fake.png");
    std::fs::write(&file, b"\x89PNG\r\n\x1a\nfake").unwrap();

    let db = Arc::new(Db::open(&db_path).unwrap());
    let scheduler = Scheduler::new();
    scheduler.set_budget(Some(BUDGET_MB));
    let llm = EngineService::new(
        EngineManifest::llama_cpp(),
        Arc::clone(&db),
        reqwest::Client::new(),
        lokalsi_core::library::platform_key(),
        engines,
        &work.join("logs"),
        Arc::new(Print(Instant::now(), Mutex::default())),
    );
    llm.set_profile(Some(lokalsi_hwprobe::probe()));
    llm.set_scheduler(Arc::clone(&scheduler));
    llm.set_image_maker(Arc::new(FakeImages {
        db: Arc::clone(&db),
        scheduler,
        file,
    }));

    let chats = Chats::new(&db);
    let session = chats.create_session("image tool").unwrap();
    let question = "Make a picture of a red fox in the snow, then tell me one fact about foxes.";
    chats
        .add_message(session.id, Role::User, question, None, MessageStatus::Done)
        .unwrap();
    let reply = chats
        .add_message(
            session.id,
            Role::Assistant,
            "",
            Some(("check", "check")),
            MessageStatus::Queued,
        )
        .unwrap();
    let req = LoadRequest {
        model_id: "check".into(),
        variant_id: "check".into(),
        name: "check".into(),
        path: PathBuf::from(&args[2]),
        memory_estimate_mb: estimate,
        supports_tools: true,
        ctx_size: Some(8_192),
        ctx_limit: 8_192,
        kv_compact: false,
        projector: None,
        drafter: None,
        ngram_table: false,
        min_engine_version: None,
        moe: false,
        weights_fit_gpu: true,
    };
    let params = ChatParams {
        temperature: Some(0.2),
        max_tokens: Some(1_000),
        builtin: BuiltinTools {
            image: true,
            ..Default::default()
        },
        made_images_dir: Some(work.join("chat-images")),
        ..Default::default()
    };
    Arc::clone(&llm).run_chat(reply.id, req, params).await;

    let m = chats.message(reply.id).unwrap().unwrap();
    println!(
        "\n{}: {} picture(s) with the answer, error {:?}\n{}",
        m.status.as_str(),
        m.images.len(),
        m.error,
        m.content
    );
    llm.stop_server().await;
}
