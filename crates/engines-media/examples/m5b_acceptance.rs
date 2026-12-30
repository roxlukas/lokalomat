//! M5b acceptance run without the UI (ADR 0024): decision models (Basal) in
//! the second llama.cpp slot, on real engines and models.
//!
//! cargo run --release -p lokalsi-engines-media --example m5b_acceptance -- <work dir> [polish recording]
//!
//! 1. Polish texts, the three question types (choice, yes/no, score) in one
//!    request; the probabilities of every answer must sum to 1.
//! 2. `CHAT=<model>/<variant>`: a chat answer first, then a decision; the chat
//!    model must still be loaded afterwards (with enough GPU memory).
//! 3. A pipeline with a gate: "spam?" → topic. Spam stops the run and skips
//!    the topic step; a normal message runs both steps.
//! 4. With a recording: the built-in "Wiadomość głosowa → temat" template.
//!
//! `DECISION=<model>/<variant>` (default `basal-2.0-4.5b/q8_0`).
//! `SEED_MODELS=<dir>;<dir>` – folders laid out as `<model>/<variant>/<file>`;
//! missing files are downloaded from Hugging Face and checked with sha256.
//! `ENGINES=<dir>` – engines folder (default `<work dir>/engines`); a missing
//! llama.cpp is installed automatically. `BUDGET_MB=<n>` – GPU memory budget.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use futures_util::StreamExt;
use lokalsi_core::catalog::{Catalog, Modality};
use lokalsi_core::db::{Db, FileSource, InstalledFile};
use lokalsi_core::decisions::{Decision, NO, Question, QuestionKind};
use lokalsi_core::pipelines::{
    Pipeline, PipelineRun, RunInput, RunStatus, Runs, Step, StepMode, templates,
};
use lokalsi_engines::llama::ChatMessage;
use lokalsi_engines::manifest::EngineManifest;
use lokalsi_engines::modes::LibraryResolver;
use lokalsi_engines::scheduler::Scheduler;
use lokalsi_engines::service::{EngineEvents, EngineService};
use lokalsi_engines_media::media::{MediaEvents, MediaService};
use lokalsi_engines_media::media_modes::MediaModes;
use lokalsi_engines_media::pipeline::{PipelineEvents, PipelineRunner};
use lokalsi_engines_media::python::PythonEngine;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;

struct Print;
impl EngineEvents for Print {}
impl MediaEvents for Print {}
impl PipelineEvents for Print {}

fn split(spec: &str) -> (String, String) {
    let (m, v) = spec.split_once('/').expect("<model>/<variant>");
    (m.to_owned(), v.to_owned())
}

/// Registers `model/variant` from a seed folder, or downloads it into `work`.
async fn provide(
    db: &Db,
    catalog: &Catalog,
    http: &reqwest::Client,
    seeds: &[PathBuf],
    work: &Path,
    model_id: &str,
    variant_id: &str,
) -> Modality {
    let model = catalog
        .models
        .iter()
        .find(|m| m.id == model_id)
        .unwrap_or_else(|| panic!("{model_id} not in the catalog"));
    let variant = model.variant(variant_id).expect("variant");
    for f in &variant.files {
        let name = Path::new(&f.path).file_name().unwrap();
        let seeded = seeds
            .iter()
            .map(|s| s.join(model_id).join(variant_id).join(name))
            .find(|p| p.metadata().is_ok_and(|m| m.len() == f.size));
        let local = match seeded {
            Some(p) => p,
            None => {
                let dir = work.join("models").join(model_id).join(variant_id);
                std::fs::create_dir_all(&dir).unwrap();
                let path = dir.join(name);
                if !path.metadata().is_ok_and(|m| m.len() == f.size) {
                    download(http, &f.url(), &path, f.size).await;
                }
                path
            }
        };
        let sha = hex::encode(Sha256::digest(std::fs::read(&local).unwrap()));
        assert_eq!(sha, f.sha256, "{}: sha256 mismatch", local.display());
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
    db.set_default_model(model.modality.as_str(), model_id, variant_id)
        .unwrap();
    println!(
        "model {:?}: {} {} ({} MB)",
        model.modality,
        model.name,
        variant.label,
        variant.total_size() >> 20
    );
    model.modality
}

async fn download(http: &reqwest::Client, url: &str, path: &Path, size: u64) {
    println!("downloading {url} ({} MB)", size >> 20);
    let t = Instant::now();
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
    println!("  done in {} s", t.elapsed().as_secs());
}

fn q_choice(id: &str, text: &str, options: &[&str]) -> Question {
    Question {
        id: id.into(),
        instructions: text.into(),
        kind: QuestionKind::Choice {
            options: options.iter().map(|o| (*o).to_owned()).collect(),
        },
    }
}

fn q_yes_no(id: &str, text: &str) -> Question {
    Question {
        id: id.into(),
        instructions: text.into(),
        kind: QuestionKind::YesNo,
    }
}

fn q_score(id: &str, text: &str, levels: &[&str]) -> Question {
    Question {
        id: id.into(),
        instructions: text.into(),
        kind: QuestionKind::Score {
            levels: levels.iter().map(|o| (*o).to_owned()).collect(),
        },
    }
}

/// Prints the answers; true when every answer's probabilities sum to 1.
fn show(d: &Decision) -> bool {
    let mut ok = true;
    for a in &d.answers {
        let sum: f64 = a.probabilities.iter().map(|p| p.p).sum();
        ok &= (sum - 1.0).abs() < 0.01;
        let probs: Vec<String> = a
            .probabilities
            .iter()
            .map(|p| format!("{} {:.2}", p.label, p.p))
            .collect();
        println!(
            "    {}: {} (confidence {:.2}{}) [{}] sum {sum:.3}",
            a.id,
            a.label,
            a.confidence,
            a.score
                .map(|s| format!(", score {s:.2}"))
                .unwrap_or_default(),
            probs.join(", ")
        );
    }
    ok
}

async fn wait(runner: &PipelineRunner, db: &Db, id: i64) -> PipelineRun {
    while runner.is_running(id) {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    Runs::new(db).get(id).unwrap().unwrap()
}

fn report(run: &PipelineRun, ms: u128) {
    println!("  run → {} in {ms} ms", run.status.as_str());
    for (i, s) in run.steps.iter().enumerate() {
        println!(
            "    step {} {:?} {}{} {} ms: {}{}",
            i + 1,
            run.definition.steps[i].mode,
            s.status.as_str(),
            if s.skipped { " (skipped)" } else { "" },
            s.duration_ms.unwrap_or(0),
            s.output
                .as_ref()
                .map(|o| o.text.chars().take(200).collect::<String>())
                .unwrap_or_default(),
            s.output
                .as_ref()
                .and_then(|o| o.gate_passed)
                .map(|g| format!(" [gate {}]", if g { "open" } else { "closed" }))
                .unwrap_or_default()
        );
    }
}

const TEXTS: [&str; 3] = [
    "Klient: od wczoraj nie mogę zalogować się do bankowości internetowej, a jutro muszę zapłacić czynsz. Nikt nie odbiera infolinii!",
    "Dzień dobry, chciałabym zapytać, czy można zmienić limit na karcie kredytowej przez aplikację. Z góry dziękuję.",
    "Reklamuję pobranie opłaty za kartę w zeszłym miesiącu – miała być darmowa przy wpływach powyżej 1000 zł, a wpływy były.",
];

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let work = PathBuf::from(&args[1]);
    let recording = args.get(2).map(PathBuf::from);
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

    let (dm, dv) = split(&std::env::var("DECISION").unwrap_or("basal-2.0-4.5b/q8_0".into()));
    provide(&db, &catalog, &http, &seeds, &work, &dm, &dv).await;
    let chat = std::env::var("CHAT").ok().map(|c| split(&c));
    if let Some((m, v)) = &chat {
        provide(&db, &catalog, &http, &seeds, &work, m, v).await;
    }
    if recording.is_some() {
        provide(
            &db,
            &catalog,
            &http,
            &seeds,
            &work,
            "whisper-large-v3-turbo",
            "q5_0",
        )
        .await;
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
    let stt = mk(EngineManifest::whisper_cpp());
    stt.set_scheduler(Arc::clone(&scheduler));
    let media = MediaService::new(
        db.clone(),
        stt,
        mk(EngineManifest::sd_cpp()),
        tts,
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
    let cancel = CancellationToken::new();
    let mut ok = true;

    // 1. The three question types on Polish texts.
    println!(
        "\n=== 1. decisions (engine installed: {})",
        llm.installed().ok().flatten().is_some()
    );
    for (i, text) in TEXTS.iter().enumerate() {
        let questions = vec![
            q_choice(
                "dzial",
                "Który dział powinien się tym zająć?",
                &["karty", "logowanie i dostęp", "kredyty", "reklamacje"],
            ),
            q_yes_no("zdenerwowany", "Czy klient jest zdenerwowany?"),
            q_score(
                "pilnosc",
                "Jak pilna jest sprawa?",
                &["może poczekać", "w tym tygodniu", "dzisiaj", "natychmiast"],
            ),
        ];
        let t = Instant::now();
        match modes.decide(text, questions, None, &mut (), &cancel).await {
            Ok((_, d)) => {
                println!(
                    "  text {} in {} ms ({:?} tokens)",
                    i + 1,
                    t.elapsed().as_millis(),
                    d.input_tokens
                );
                ok &= show(&d);
            }
            Err(e) => {
                println!("  text {} FAILED: {e}", i + 1);
                ok = false;
            }
        }
    }
    println!(
        "  backend: {:?}",
        llm.installed().ok().flatten().map(|i| i.backend)
    );

    // 2. Chat and decision models side by side.
    if chat.is_some() {
        println!("\n=== 2. chat model stays loaded");
        let t = Instant::now();
        let (answer, name) = modes
            .chat(
                &[ChatMessage::text(
                    "user",
                    "Odpowiedz jednym słowem: jaka jest stolica Polski?",
                )],
                None,
                &Default::default(),
                &mut (),
                &cancel,
            )
            .await
            .expect("chat");
        println!("  {name}: {answer} ({} ms)", t.elapsed().as_millis());
        let t = Instant::now();
        let (_, d) = modes
            .decide(
                TEXTS[0],
                vec![q_yes_no("pilne", "Czy sprawa jest pilna?")],
                None,
                &mut (),
                &cancel,
            )
            .await
            .expect("decision");
        println!("  decision in {} ms", t.elapsed().as_millis());
        ok &= show(&d);
        let still = llm.loaded().is_some();
        println!(
            "  chat model loaded: {still}, decision model loaded: {}",
            modes.decider().loaded().is_some()
        );
        println!("  memory: {:?}", scheduler.status());
        ok &= still;
    }

    // 3. A gated pipeline.
    println!("\n=== 3. pipeline with a gate");
    let modes_for_runs = Arc::clone(&modes);
    let runner = PipelineRunner::new(db.clone(), modes_for_runs, Arc::new(Print));
    let gated = Pipeline {
        id: None,
        name: "spam → temat".into(),
        template: None,
        steps: vec![
            Step {
                question: Some(q_yes_no("spam", "Czy to spam lub oszustwo?")),
                gate: Some(lokalsi_core::decisions::Gate {
                    answer: NO.into(),
                    min_percent: None,
                }),
                ..Step::new(StepMode::Decide)
            },
            Step {
                from: Some(0),
                question: Some(q_choice(
                    "temat",
                    "Czego dotyczy wiadomość?",
                    &["praca", "rodzina", "zakupy", "zdrowie", "urząd", "inne"],
                )),
                ..Step::new(StepMode::Decide)
            },
        ],
    };
    let cases = [
        (
            "GRATULACJE! Wygrałeś iPhone'a! Kliknij link i podaj numer karty, aby odebrać nagrodę w 24 godziny!!!",
            false,
        ),
        (
            "Cześć, przypominam, że jutro o 10 mamy spotkanie zespołu w sprawie budżetu projektu. Weź laptopa.",
            true,
        ),
    ];
    for (text, passes) in cases {
        let t = Instant::now();
        let run = runner
            .start(
                &gated,
                RunInput {
                    text: Some(text.into()),
                    file: None,
                },
            )
            .unwrap();
        let done = wait(&runner, &db, run.id).await;
        report(&done, t.elapsed().as_millis());
        let second = &done.steps[1];
        ok &= done.status == RunStatus::Done && second.skipped != passes;
    }

    // 4. The built-in template with a recording.
    if let Some(rec) = recording {
        println!("\n=== 4. template \"Wiadomość głosowa → temat\"");
        let p = templates("pl")
            .into_iter()
            .find(|p| p.template.as_deref() == Some("topic"))
            .unwrap();
        let t = Instant::now();
        let run = runner
            .start(
                &p,
                RunInput {
                    text: None,
                    file: Some(rec),
                },
            )
            .unwrap();
        let done = wait(&runner, &db, run.id).await;
        report(&done, t.elapsed().as_millis());
        ok &= done.status == RunStatus::Done;
    }

    println!("\nmemory after: {:?}", scheduler.status());
    modes.decider().stop_server().await;
    llm.stop_server().await;
    println!("\nM5b DECISIONS {}", if ok { "PASSED" } else { "FAILED" });
    if !ok {
        std::process::exit(1);
    }
}
