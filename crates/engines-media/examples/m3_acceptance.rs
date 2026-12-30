//! M3 acceptance run without the UI (PRD §13): installs whisper.cpp and
//! stable-diffusion.cpp for this computer, downloads the default models,
//! transcribes an audio file to SRT and generates a 1024 px image, while a
//! pretend chat model sits in GPU memory to show the scheduler's policy.
//!
//! cargo run -p lokalsi-engines-media --example m3_acceptance -- <work dir> <audio> [script.txt]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures_util::StreamExt;
use lokalsi_core::catalog::Catalog;
use lokalsi_core::db::Db;
use lokalsi_core::jobs::{JobStatus, Jobs};
use lokalsi_core::transcript::{self, Segment};
use lokalsi_engines::manifest::EngineManifest;
use lokalsi_engines::scheduler::Scheduler;
use lokalsi_engines::service::{EngineEvents, EngineService};
use lokalsi_engines_media::media::{ImageRequest, MediaEvents, MediaService, TranscribeRequest};
use lokalsi_engines_media::sdcpp::{self, ImageParams};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

struct Print;
impl EngineEvents for Print {}
impl MediaEvents for Print {}

async fn fetch(http: &reqwest::Client, url: &str, dest: &Path, sha: &str) {
    if dest.is_file() {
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

/// Word error rate (Levenshtein over words).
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
    let audio = PathBuf::from(&args[2]);
    let script = args.get(3).map(PathBuf::from);
    std::fs::create_dir_all(work.join("models")).unwrap();

    let profile = lokalsi_hwprobe::probe();
    let budget = lokalsi_hwprobe::budget(&profile, 70);
    println!("budget: {} MB ({:?})", budget.main_mb, budget.kind);

    let db = Arc::new(Db::open(&work.join("app.db")).unwrap());
    let http = reqwest::Client::new();
    let platform = lokalsi_core::library::platform_key();
    let mk = |m: EngineManifest| {
        let e = EngineService::new(
            m,
            db.clone(),
            http.clone(),
            platform.clone(),
            work.join("engines"),
            &work.join("logs"),
            Arc::new(Print),
        );
        e.set_profile(Some(profile.clone()));
        e
    };
    let scheduler = Scheduler::new();
    scheduler.set_budget(Some(budget.main_mb));
    let media = MediaService::new(
        db.clone(),
        mk(EngineManifest::whisper_cpp()),
        mk(EngineManifest::sd_cpp()),
        lokalsi_engines_media::python::PythonEngine::new(
            db.clone(),
            http.clone(),
            platform.clone(),
            work.join("engines"),
            &work.join("logs"),
            Arc::new(Print),
        ),
        Arc::clone(&scheduler),
        Arc::new(Print),
        work.clone(),
        work.join("logs"),
    );

    // A pretend chat model (13.5 GB, like Bielik 11B Q8) that the scheduler may unload.
    let evicted = Arc::new(std::sync::atomic::AtomicBool::new(false));
    {
        let flag = Arc::clone(&evicted);
        let weak = Arc::downgrade(&scheduler);
        scheduler.register_evictor(
            "llama-cpp",
            Arc::new(move || {
                let (flag, weak) = (Arc::clone(&flag), weak.clone());
                Box::pin(async move {
                    flag.store(true, std::sync::atomic::Ordering::SeqCst);
                    if let Some(s) = weak.upgrade() {
                        s.resident_unloaded("llama-cpp");
                    }
                    true
                })
            }),
        );
    }
    let resident_mb: u64 = std::env::var("RESIDENT_MB")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(13_475);
    scheduler.resident_loaded("llama-cpp", "chat model (simulated)", resident_mb);
    println!("memory before: {} MB used", scheduler.status().used_mb);

    let catalog = Catalog::embedded().unwrap();
    let local = |model: &str,
                 variant: &str|
     -> (lokalsi_core::catalog::Model, lokalsi_core::catalog::Variant) {
        let m = catalog
            .models
            .iter()
            .find(|m| m.id == model)
            .unwrap()
            .clone();
        let v = m.variants.iter().find(|v| v.id == variant).unwrap().clone();
        (m, v)
    };

    // --- transcription -----------------------------------------------------------
    let (wm, wv) = local("whisper-large-v3-turbo", "q5_0");
    let wfile = &wv.files[0];
    let wpath = work.join("models").join(wfile.file_name());
    fetch(&http, &wfile.url(), &wpath, &wfile.sha256).await;
    let req = TranscribeRequest {
        model_id: wm.id.clone(),
        variant_id: wv.id.clone(),
        model_name: format!("{} {}", wm.name, wv.label),
        model_path: wpath,
        memory_estimate_mb: wv.memory_estimate_mb,
        input: audio.clone(),
        language: "pl".into(),
        translate: false,
    };
    let job = media.create_transcription(&req).unwrap();
    Arc::clone(&media).run_transcription(job.id, req).await;
    let job = Jobs::new(&db).get(job.id).unwrap().unwrap();
    println!(
        "stt: {:?} {:?} in {:?} ms",
        job.status, job.error, job.duration_ms
    );
    assert_eq!(job.status, JobStatus::Done);
    let segs: Vec<Segment> = serde_json::from_value(job.outputs["segments"].clone()).unwrap();
    let srt = transcript::to_srt(&segs);
    std::fs::write(work.join("result.srt"), &srt).unwrap();
    println!(
        "stt: {} segments, audio {} ms, language {}, last cue ends {} ms",
        segs.len(),
        job.outputs["audio_duration_ms"],
        job.outputs["language"],
        segs.last().map(|s| s.end_ms).unwrap_or(0)
    );
    if let Some(script) = script {
        let reference = words(&std::fs::read_to_string(script).unwrap());
        let hyp = words(&transcript::plain_text(&segs));
        println!(
            "stt: WER vs script = {:.1}% ({} reference words)",
            100.0 * wer(&reference, &hyp),
            reference.len()
        );
    }
    println!(
        "memory after stt: {} MB used, chat model unloaded: {}",
        scheduler.status().used_mb,
        evicted.load(std::sync::atomic::Ordering::SeqCst)
    );

    // --- image ------------------------------------------------------------------------
    let (im, iv) = local("z-image-turbo", "q4_k");
    let mut files = Vec::new();
    for f in &iv.files {
        let p = work.join("models").join(f.file_name());
        fetch(&http, &f.url(), &p, &f.sha256).await;
        files.push((f.role.clone().unwrap_or_else(|| "model".into()), p));
    }
    let (width, height) = sdcpp::size_for("1:1", 1024);
    let req = ImageRequest {
        model_id: im.id.clone(),
        variant_id: iv.id.clone(),
        model_name: format!("{} {}", im.name, iv.label),
        license: im.license.name.clone(),
        files,
        memory_estimate_mb: iv.memory_estimate_mb,
        params: ImageParams {
            prompt: "Akwarela: latarnia morska o świcie, spokojne morze".into(),
            negative_prompt: String::new(),
            width,
            height,
            seed: 42,
            count: 1,
            steps: None,
            cfg_scale: None,
            sd: Default::default(),
        },
        aspect: "1:1".into(),
    };
    let job = media.create_image(&req).unwrap();
    Arc::clone(&media).run_image(job.id, req).await;
    let job = Jobs::new(&db).get(job.id).unwrap().unwrap();
    println!(
        "image: {:?} {:?} in {:?} ms, offload {}",
        job.status, job.error, job.duration_ms, job.outputs["offload"]
    );
    assert_eq!(job.status, JobStatus::Done);
    let file = PathBuf::from(job.outputs["files"][0].as_str().unwrap());
    let png = std::fs::read(&file).unwrap();
    let w = u32::from_be_bytes(png[16..20].try_into().unwrap());
    let h = u32::from_be_bytes(png[20..24].try_into().unwrap());
    println!("image: {} ({w}x{h}, {} bytes)", file.display(), png.len());
    for (k, v) in sdcpp::read_png_text(&png) {
        println!("  meta {k}: {}", v.chars().take(120).collect::<String>());
    }
    println!(
        "memory after image: {} MB used, chat model unloaded: {}",
        scheduler.status().used_mb,
        evicted.load(std::sync::atomic::Ordering::SeqCst)
    );
}
