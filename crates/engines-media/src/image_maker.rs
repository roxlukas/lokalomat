//! Pictures in the chat (`image_create`, ADR 0071 in the free repository): the free chat
//! has only the seam [`ImageMaker`], the image mode of [`MediaModes`] fills it.

use lokalsi_core::catalog::Modality;
use lokalsi_core::jobs::Job;
use lokalsi_engines::images::ImageMaker;
use lokalsi_engines::modes::{ModeError, Progress};
use lokalsi_engines::service::error_codes;
use lokalsi_engines::tools::BoxFuture;
use tokio_util::sync::CancellationToken;

use crate::media_modes::MediaModes;

impl ImageMaker for MediaModes {
    fn ready(&self) -> bool {
        self.resolver()
            .resolve(Modality::Image, None, false)
            .is_ok()
    }

    fn make<'a>(
        &'a self,
        prompt: &'a str,
        aspect: &'a str,
        progress: &'a mut dyn Progress,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Job, ModeError>> {
        Box::pin(async move {
            // The job can be cancelled only once it runs: do not start one for an answer
            // that was stopped already.
            if cancel.is_cancelled() {
                return Err(ModeError::new(error_codes::INTERRUPTED, "cancelled"));
            }
            let source = serde_json::json!({ "chat": true });
            self.image(prompt, Some(aspect), None, Some(&source), progress, cancel)
                .await
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;
    use std::time::Duration;

    use lokalsi_core::catalog::{Catalog, ModelRef};
    use lokalsi_core::db::Db;
    use lokalsi_core::jobs::{JobStatus, Jobs};
    use lokalsi_engines::manifest::EngineManifest;
    use lokalsi_engines::modes::{ModelResolver, Resolved};
    use lokalsi_engines::scheduler::Scheduler;
    use lokalsi_engines::service::{EngineEvents, EngineService, job_errors};

    use super::*;
    use crate::media::{MediaEvents, MediaService};
    use crate::python::PythonEngine;

    struct NoEvents;
    impl EngineEvents for NoEvents {}
    impl MediaEvents for NoEvents {}

    /// Only an image model is installed, or nothing.
    struct Installed(Option<Resolved>);
    impl ModelResolver for Installed {
        fn resolve(
            &self,
            modality: Modality,
            _: Option<&ModelRef>,
            _: bool,
        ) -> Result<Resolved, ModeError> {
            self.0
                .clone()
                .filter(|r| r.model.modality == modality)
                .ok_or_else(|| ModeError::new("no_media_model", "none"))
        }
    }

    fn image_model() -> Resolved {
        let model = Catalog::embedded()
            .unwrap()
            .models
            .into_iter()
            .find(|m| m.modality == Modality::Image)
            .unwrap();
        Resolved {
            variant: model.variants[0].clone(),
            model,
            files: vec![],
        }
    }

    /// Modes on a platform without any engine build, so nothing is downloaded.
    fn modes(dir: &Path, installed: Option<Resolved>) -> Arc<MediaModes> {
        let db = Arc::new(Db::open(&dir.join("app.db")).unwrap());
        let mk = |m: EngineManifest| {
            EngineService::new(
                m,
                db.clone(),
                reqwest::Client::new(),
                "none".into(),
                dir.join("engines"),
                &dir.join("logs"),
                Arc::new(NoEvents),
            )
        };
        let media = MediaService::new(
            db.clone(),
            mk(EngineManifest::whisper_cpp()),
            mk(EngineManifest::sd_cpp()),
            PythonEngine::new(
                db.clone(),
                reqwest::Client::new(),
                "none".into(),
                dir.join("engines"),
                &dir.join("logs"),
                Arc::new(NoEvents),
            ),
            Scheduler::new(),
            Arc::new(NoEvents),
            dir.to_path_buf(),
            dir.join("logs"),
        );
        let llm = mk(EngineManifest::llama_cpp());
        MediaModes::with_media(db.clone(), media, llm, Arc::new(Installed(installed)))
    }

    #[derive(Default)]
    struct JobId(Option<i64>);
    impl Progress for JobId {
        fn job(&mut self, job_id: i64) {
            self.0 = Some(job_id);
        }
    }

    #[tokio::test]
    async fn ready_only_with_an_image_model() {
        let dir = tempfile::tempdir().unwrap();
        assert!(modes(dir.path(), Some(image_model())).ready());

        let dir = tempfile::tempdir().unwrap();
        let none = modes(dir.path(), None);
        assert!(!none.ready());
        let mut id = JobId::default();
        let e = none
            .make("a fox", "1:1", &mut id, &CancellationToken::new())
            .await
            .unwrap_err();
        assert_eq!((e.code.as_str(), id.0), ("no_media_model", None));
    }

    #[tokio::test]
    async fn the_picture_is_an_image_job_from_the_chat() {
        let dir = tempfile::tempdir().unwrap();
        let modes = modes(dir.path(), Some(image_model()));
        let mut id = JobId::default();
        let e = modes
            .make("a fox", "16:9", &mut id, &CancellationToken::new())
            .await
            .unwrap_err();
        assert_eq!(e.code, job_errors::ENGINE_UNAVAILABLE);
        let job = Jobs::new(modes.db()).get(id.0.unwrap()).unwrap().unwrap();
        assert_eq!(job.params["prompt"], "a fox");
        assert_eq!(job.params["aspect"], "16:9");
        assert!(job.params["width"].as_i64() > job.params["height"].as_i64());
        assert_eq!(job.inputs["source"]["chat"], true);
    }

    #[tokio::test]
    async fn stopping_the_answer_ends_the_job() {
        let dir = tempfile::tempdir().unwrap();
        let modes = modes(dir.path(), Some(image_model()));
        // Another picture holds the image engine, so the job waits for its turn.
        let _turn = modes.media().image_lock.lock().await;
        let cancel = CancellationToken::new();
        let mut id = JobId::default();
        let stop = async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            cancel.cancel();
        };
        let work = modes.make("a fox", "1:1", &mut id, &cancel);
        let (made, ()) =
            tokio::time::timeout(Duration::from_secs(5), async { tokio::join!(work, stop) })
                .await
                .expect("ends soon after the stop");
        assert_eq!(made.unwrap_err().code, error_codes::INTERRUPTED);
        let job = Jobs::new(modes.db()).get(id.0.unwrap()).unwrap().unwrap();
        assert_eq!(job.status, JobStatus::Cancelled);

        // Stopped before the picture was asked for: no job at all.
        let mut id = JobId::default();
        assert!(modes.make("a fox", "1:1", &mut id, &cancel).await.is_err());
        assert_eq!(id.0, None);
    }
}
