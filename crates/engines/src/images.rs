//! Pictures made by the chat model (`image_create`, ADR 0071). The free crates do not
//! make images: an edition with an image mode plugs in an [`ImageMaker`]
//! ([`crate::service::EngineService::set_image_maker`]); without one the chat has no
//! such tool.
//!
//! A picture is an ordinary image job (queue, VRAM scheduler, Gallery). The chat keeps
//! its own copy next to the images users attach, so deleting one leaves the other.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use lokalsi_core::chat_images::{ChatImage, ImageStore};
use lokalsi_core::db::Db;
use lokalsi_core::jobs::{Job, JobStatus, Jobs};
use tokio_util::sync::CancellationToken;

use crate::builtin;
use crate::modes::{ModeError, Progress};
use crate::queue::output_files;
use crate::tools::BoxFuture;

/// Most pictures in one answer: a model that keeps asking stops here.
pub const MAX_PER_ANSWER: usize = lokalsi_core::chat_images::MAX_IMAGES;
/// How often the job is looked up for its status and progress.
const POLL: Duration = Duration::from_millis(500);
/// Progress is published in steps of this size: every update sends the whole message.
const PROGRESS_STEP: f64 = 0.1;

/// The image mode of the running edition.
pub trait ImageMaker: Send + Sync + 'static {
    /// An image model is installed: the chat may offer the tool.
    fn ready(&self) -> bool;
    /// Makes one picture as an image job with the default image model: reports the job's
    /// id to `progress` once it exists and returns the finished job. Must end soon after
    /// `cancel` fires (as `ModeRunner::wait_job` does).
    fn make<'a>(
        &'a self,
        prompt: &'a str,
        aspect: &'a str,
        progress: &'a mut dyn Progress,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Job, ModeError>>;
}

/// The job id once the maker created it (0 = not yet).
struct JobId(Arc<AtomicI64>);

impl Progress for JobId {
    fn job(&mut self, job_id: i64) {
        self.0.store(job_id, Ordering::SeqCst);
    }
}

/// Runs one `image_create` call: makes the picture and keeps the chat's copy in `dir`.
/// `on_change` gets the job's status and progress when they change enough to show.
/// `Err` is the result for the model.
pub(crate) async fn run(
    maker: &dyn ImageMaker,
    db: &Db,
    dir: &Path,
    args: &serde_json::Value,
    cancel: &CancellationToken,
    on_change: &mut (dyn FnMut(JobStatus, Option<f64>) + Send),
) -> Result<ChatImage, String> {
    let (prompt, aspect) = builtin::image_args(args)?;
    let id = Arc::new(AtomicI64::new(0));
    let mut progress = JobId(Arc::clone(&id));
    let mut work = maker.make(&prompt, aspect, &mut progress, cancel);
    let mut tick = tokio::time::interval(POLL);
    let mut shown: Option<(JobStatus, Option<f64>)> = None;
    let job = loop {
        tokio::select! {
            done = &mut work => break done,
            _ = tick.tick() => {
                let Ok(Some(job)) = Jobs::new(db).get(id.load(Ordering::SeqCst)) else {
                    continue;
                };
                let now = (job.status, job.progress);
                if worth_showing(shown, now) {
                    shown = Some(now);
                    on_change(now.0, now.1);
                }
            }
        }
    };
    let job = job.map_err(|e| {
        tracing::warn!(code = %e.code, "the picture for the chat was not made");
        builtin::error(&format!("the picture could not be made ({})", e.code))
    })?;
    keep(&job, dir).map_err(|e| {
        tracing::warn!(job_id = job.id, error = %e, "cannot keep the picture with the chat");
        builtin::error("the picture could not be saved")
    })
}

/// Copies the job's picture into the chat images; the original stays in the Gallery.
fn keep(job: &Job, dir: &Path) -> Result<ChatImage, lokalsi_core::chat_images::ImageError> {
    let file = output_files(job)
        .into_iter()
        .next()
        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
    ImageStore::at(dir.to_path_buf()).save_bytes(&std::fs::read(file)?)
}

fn worth_showing(shown: Option<(JobStatus, Option<f64>)>, now: (JobStatus, Option<f64>)) -> bool {
    match shown {
        None => true,
        Some((status, _)) if status != now.0 => true,
        Some((_, before)) => {
            now.1.unwrap_or(0.0) - before.unwrap_or(0.0) >= PROGRESS_STEP - f64::EPSILON
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lokalsi_core::jobs::{JobKind, NewJob};

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";

    struct Fake {
        db: Arc<Db>,
        file: std::path::PathBuf,
        fail: bool,
    }

    impl ImageMaker for Fake {
        fn ready(&self) -> bool {
            true
        }

        fn make<'a>(
            &'a self,
            prompt: &'a str,
            _aspect: &'a str,
            progress: &'a mut dyn Progress,
            _cancel: &'a CancellationToken,
        ) -> BoxFuture<'a, Result<Job, ModeError>> {
            Box::pin(async move {
                if self.fail {
                    return Err(ModeError::new("out_of_memory", "secret detail"));
                }
                let jobs = Jobs::new(&self.db);
                let job = jobs
                    .create(
                        JobKind::Image,
                        &NewJob {
                            model_id: None,
                            variant_id: None,
                            model_name: "m",
                            engine: "e",
                            params: serde_json::json!({}),
                            inputs: serde_json::json!({}),
                            text: prompt,
                        },
                    )
                    .unwrap();
                progress.job(job.id);
                jobs.set_status(job.id, JobStatus::Running, None).unwrap();
                tokio::time::sleep(POLL * 3).await;
                jobs.save_outputs(
                    job.id,
                    &serde_json::json!({ "files": [self.file] }),
                    None,
                    None,
                )
                .unwrap();
                Ok(jobs.get(job.id).unwrap().unwrap())
            })
        }
    }

    fn fake(dir: &Path, fail: bool) -> Fake {
        let file = dir.join("img-1.png");
        std::fs::write(&file, PNG).unwrap();
        Fake {
            db: Arc::new(Db::open(&dir.join("app.db")).unwrap()),
            file,
            fail,
        }
    }

    #[tokio::test]
    async fn the_chat_keeps_its_own_copy_and_reports_the_job() {
        let dir = tempfile::tempdir().unwrap();
        let maker = fake(dir.path(), false);
        let images = dir.path().join("chat-images");
        let mut seen = Vec::new();
        let img = run(
            &maker,
            &maker.db,
            &images,
            &serde_json::json!({ "prompt": "a fox" }),
            &CancellationToken::new(),
            &mut |s, _| seen.push(s),
        )
        .await
        .unwrap();
        assert_eq!(img.mime, "image/png");
        std::fs::remove_file(&maker.file).unwrap();
        assert_eq!(std::fs::read(images.join(&img.file)).unwrap(), PNG);
        assert_eq!(seen, [JobStatus::Running], "one change, not one per poll");
    }

    #[tokio::test]
    async fn a_failure_is_an_error_for_the_model_without_details() {
        let dir = tempfile::tempdir().unwrap();
        let maker = fake(dir.path(), true);
        let result = |args: serde_json::Value| {
            let maker = &maker;
            let images = dir.path().join("chat-images");
            async move {
                run(
                    maker,
                    &maker.db,
                    &images,
                    &args,
                    &CancellationToken::new(),
                    &mut |_, _| {},
                )
                .await
                .unwrap_err()
            }
        };
        let e = result(serde_json::json!({ "prompt": "a fox" })).await;
        assert!(e.contains("out_of_memory") && !e.contains("secret"), "{e}");
        let e = result(serde_json::json!({})).await;
        assert!(e.contains("prompt is empty"), "{e}");
    }

    #[test]
    fn progress_is_shown_in_steps() {
        let run = JobStatus::Running;
        assert!(worth_showing(None, (run, None)));
        assert!(!worth_showing(Some((run, None)), (run, None)));
        assert!(!worth_showing(Some((run, Some(0.2))), (run, Some(0.25))));
        assert!(worth_showing(Some((run, Some(0.2))), (run, Some(0.31))));
        assert!(worth_showing(
            Some((JobStatus::LoadingModel, None)),
            (run, None)
        ));
    }
}
