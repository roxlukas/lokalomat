//! Runs pipelines (PRD §8.2): validates the definition, then executes the
//! steps one after another. Media steps are ordinary jobs (queue, VRAM
//! scheduler, Gallery entries tagged with the run); chat steps are one-shot
//! completions. Every change of a step is stored and published, so the
//! editor shows the result of each step while the run goes on.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use lokalsi_core::chats::MessageStatus;
use lokalsi_core::db::Db;
use lokalsi_core::jobs::{Job, Jobs};
use lokalsi_core::pipelines::{
    self, Pipeline, PipelineRun, Port, RunInput, RunStatus, Runs, StepMode, StepOutput, StepRun,
};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::media_modes::{MediaModes, SpeechOptions};
use lokalsi_engines::llama::{ChatMessage, ChatParams};
use lokalsi_engines::modes::{ModeError, Progress};
use lokalsi_engines::service::error_codes;

pub mod run_errors {
    /// The definition did not pass [`lokalsi_core::pipelines::validate`].
    pub const INVALID: &str = "pipeline_invalid";
    /// The run needs a recording / text that was not given.
    pub const MISSING_INPUT: &str = "pipeline_missing_input";
    /// A step failed; the step holds the reason.
    pub const STEP_FAILED: &str = "pipeline_step_failed";
}

pub trait PipelineEvents: Send + Sync + 'static {
    fn run_updated(&self, _run: &PipelineRun) {}
}

pub struct PipelineRunner {
    db: Arc<Db>,
    modes: Arc<MediaModes>,
    events: Arc<dyn PipelineEvents>,
    runs: Mutex<HashMap<i64, CancellationToken>>,
}

impl PipelineRunner {
    pub fn new(db: Arc<Db>, modes: Arc<MediaModes>, events: Arc<dyn PipelineEvents>) -> Arc<Self> {
        match Runs::new(&db).fail_unfinished(error_codes::INTERRUPTED) {
            Ok(n) if n > 0 => {
                tracing::info!(count = n, "unfinished pipeline runs marked as failed")
            }
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "cannot clean up unfinished pipeline runs"),
        }
        Arc::new(PipelineRunner {
            db,
            modes,
            events,
            runs: Mutex::new(HashMap::new()),
        })
    }

    pub fn modes(&self) -> &Arc<MediaModes> {
        &self.modes
    }

    /// Checks the definition and the input, stores the run and starts it in
    /// the background. Returns the queued run.
    pub fn start(
        self: &Arc<Self>,
        pipeline: &Pipeline,
        input: RunInput,
    ) -> Result<PipelineRun, ModeError> {
        let issues = pipelines::validate(pipeline);
        if let Some(first) = issues.first() {
            return Err(ModeError::new(run_errors::INVALID, first.code.clone()));
        }
        match pipelines::input_port(pipeline) {
            Some(Port::Audio) if !input.file.as_ref().is_some_and(|f| f.is_file()) => {
                return Err(ModeError::new(run_errors::MISSING_INPUT, "audio"));
            }
            Some(Port::Text | Port::Subtitles)
                if input.text.as_deref().is_none_or(|t| t.trim().is_empty()) =>
            {
                return Err(ModeError::new(run_errors::MISSING_INPUT, "text"));
            }
            _ => {}
        }
        let run = Runs::new(&self.db)
            .create(pipeline, &input)
            .map_err(|e| ModeError::new("error", e.to_string()))?;
        tracing::info!(run_id = run.id, pipeline = ?pipeline.id, template = ?pipeline.template, steps = pipeline.steps.len(), "pipeline run started");
        let cancel = CancellationToken::new();
        self.runs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(run.id, cancel.clone());
        let this = Arc::clone(self);
        let queued = run.clone();
        tokio::spawn(async move { this.run(queued, cancel).await });
        Ok(run)
    }

    pub fn cancel(&self, run_id: i64) -> bool {
        match self
            .runs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&run_id)
        {
            Some(t) => {
                tracing::info!(run_id, "pipeline run cancelled by the user");
                t.cancel();
                true
            }
            None => false,
        }
    }

    pub fn is_running(&self, run_id: i64) -> bool {
        self.runs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains_key(&run_id)
    }

    fn publish(&self, run_id: i64) {
        if let Ok(Some(run)) = Runs::new(&self.db).get(run_id) {
            self.events.run_updated(&run);
        }
    }

    /// Executes a stored run to the end and waits for it (also used by tests
    /// and the acceptance example through [`PipelineRunner::start`]).
    pub async fn run(self: Arc<Self>, run: PipelineRun, cancel: CancellationToken) {
        let id = run.id;
        let started = Instant::now();
        let runs = Runs::new(&self.db);
        let _ = runs.set_status(id, RunStatus::Running, None);
        self.publish(id);
        let steps = Arc::new(Mutex::new(run.steps.clone()));
        let mut outputs: Vec<StepOutput> = Vec::new();
        let mut failure: Option<(RunStatus, Option<String>)> = None;

        for (i, step) in run.definition.steps.iter().enumerate() {
            if cancel.is_cancelled() {
                failure = Some((RunStatus::Cancelled, None));
                break;
            }
            let source = step.source(i);
            let input = if source == 0 {
                StepOutput {
                    port: pipelines::input_port(&run.definition).unwrap_or(Port::Text),
                    text: run.input.text.clone().unwrap_or_default(),
                    files: run.input.file.clone().into_iter().collect(),
                    gate_passed: None,
                }
            } else {
                outputs[source as usize - 1].clone()
            };
            let mut progress = StepProgress {
                runner: &self,
                run_id: id,
                index: i,
                steps: Arc::clone(&steps),
            };
            progress.set(|s| s.status = MessageStatus::Running);
            let step_started = Instant::now();
            let tag = json!({ "pipeline_run": id, "pipeline": run.name, "step": i + 1 });
            tracing::info!(run_id = id, step = i + 1, mode = ?step.mode, "pipeline step started");
            let result = self.exec(step, &input, &tag, &mut progress, &cancel).await;
            let elapsed = step_started.elapsed().as_millis() as u64;
            match result {
                Ok(out) => {
                    tracing::info!(
                        run_id = id,
                        step = i + 1,
                        elapsed_ms = elapsed,
                        "pipeline step finished"
                    );
                    tracing::debug!(output = %lokalsi_core::logging::loggable_content(&out.text), "pipeline step output");
                    progress.set(|s| {
                        s.status = MessageStatus::Done;
                        s.output = Some(out.clone());
                        s.duration_ms = Some(elapsed);
                    });
                    let stop = out.gate_passed == Some(false);
                    outputs.push(out);
                    if stop {
                        // A decision gate said no: the run ends here as done
                        // and the remaining steps are skipped (ADR 0024).
                        tracing::info!(
                            run_id = id,
                            step = i + 1,
                            "decision gate closed, skipping the rest"
                        );
                        let mut s = steps.lock().unwrap_or_else(|p| p.into_inner());
                        for st in s.iter_mut().filter(|s| s.status == MessageStatus::Queued) {
                            st.status = MessageStatus::Cancelled;
                            st.skipped = true;
                        }
                        let _ = runs.save_steps(id, &s);
                        break;
                    }
                }
                Err(e) => {
                    let cancelled = cancel.is_cancelled() || e.code == error_codes::INTERRUPTED;
                    if cancelled {
                        progress.set(|s| s.status = MessageStatus::Cancelled);
                        failure = Some((RunStatus::Cancelled, None));
                    } else {
                        tracing::error!(run_id = id, step = i + 1, error = %e, "pipeline step failed");
                        progress.set(|s| {
                            s.status = MessageStatus::Failed;
                            s.error = Some(e.to_string());
                            s.duration_ms = Some(elapsed);
                        });
                        failure = Some((
                            RunStatus::Failed,
                            Some(format!("{}: {}", run_errors::STEP_FAILED, i + 1)),
                        ));
                    }
                    break;
                }
            }
        }

        // Steps that never started stay "queued"; mark them cancelled when the run stopped.
        if failure.is_some() {
            let mut s = steps.lock().unwrap_or_else(|p| p.into_inner());
            for st in s.iter_mut().filter(|s| s.status == MessageStatus::Queued) {
                st.status = MessageStatus::Cancelled;
            }
            let _ = runs.save_steps(id, &s);
        }
        let (status, error) = failure.unwrap_or((RunStatus::Done, None));
        let _ = runs.set_status(id, status, error.as_deref());
        self.runs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&id);
        tracing::info!(
            run_id = id,
            status = status.as_str(),
            elapsed_ms = started.elapsed().as_millis() as u64,
            "pipeline run finished"
        );
        self.publish(id);
    }

    async fn exec(
        &self,
        step: &pipelines::Step,
        input: &StepOutput,
        tag: &serde_json::Value,
        progress: &mut StepProgress<'_>,
        cancel: &CancellationToken,
    ) -> Result<StepOutput, ModeError> {
        match step.mode {
            StepMode::Transcribe => {
                let file = input
                    .files
                    .first()
                    .cloned()
                    .ok_or_else(|| ModeError::new(run_errors::MISSING_INPUT, "audio"))?;
                let job = self
                    .modes
                    .transcribe(
                        file,
                        step.language.clone(),
                        step.model.as_ref(),
                        Some(tag),
                        progress,
                        cancel,
                    )
                    .await?;
                Ok(StepOutput {
                    port: Port::Subtitles,
                    text: job.text.clone(),
                    files: Vec::new(),
                    gate_passed: None,
                })
            }
            StepMode::Chat => {
                let prompt = pipelines::render_prompt(step.prompt.as_deref(), input.text.trim());
                let messages = [ChatMessage::text("user", prompt)];
                let (answer, _) = self
                    .modes
                    .chat(
                        &messages,
                        step.model.as_ref(),
                        &ChatParams::default(),
                        progress,
                        cancel,
                    )
                    .await?;
                if answer.trim().is_empty() {
                    return Err(ModeError::new("no_result", "empty answer"));
                }
                Ok(StepOutput {
                    port: Port::Text,
                    text: answer,
                    files: Vec::new(),
                    gate_passed: None,
                })
            }
            StepMode::Speak => {
                let opts = SpeechOptions {
                    language: step.language.clone(),
                    voice_id: step.voice_id,
                    model: step.model.clone(),
                    ..Default::default()
                };
                let job = self
                    .modes
                    .speak(&input.text, &opts, Some(tag), progress, cancel)
                    .await?;
                Ok(StepOutput {
                    port: Port::Audio,
                    text: input.text.clone(),
                    files: files_with(&job, &["wav"]),
                    gate_passed: None,
                })
            }
            StepMode::Image => {
                let job = self
                    .modes
                    .image(
                        &input.text,
                        step.aspect.as_deref(),
                        step.model.as_ref(),
                        Some(tag),
                        progress,
                        cancel,
                    )
                    .await?;
                Ok(StepOutput {
                    port: Port::Image,
                    text: input.text.clone(),
                    files: files_with(&job, &["png"]),
                    gate_passed: None,
                })
            }
            StepMode::Decide => {
                let question = step
                    .question
                    .clone()
                    .ok_or_else(|| ModeError::new(run_errors::MISSING_INPUT, "question"))?;
                let (job, decision) = self
                    .modes
                    .decide(
                        input.text.trim(),
                        vec![question],
                        step.model.as_ref(),
                        progress,
                        cancel,
                    )
                    .await?;
                if let Err(e) = Jobs::new(&self.db).set_source(job.id, tag) {
                    tracing::warn!(job_id = job.id, error = %e, "cannot tag the decision job");
                }
                let answer = decision
                    .answers
                    .first()
                    .ok_or_else(|| ModeError::new("no_result", "no answer"))?;
                Ok(StepOutput {
                    port: Port::Text,
                    text: answer.label.clone(),
                    files: Vec::new(),
                    gate_passed: step.gate.as_ref().map(|g| g.passes(answer)),
                })
            }
        }
    }
}

/// Output files of a job with one of `exts`.
fn files_with(job: &Job, exts: &[&str]) -> Vec<PathBuf> {
    crate::media::output_files(job)
        .into_iter()
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| exts.contains(&e))
        })
        .collect()
}

struct StepProgress<'a> {
    runner: &'a PipelineRunner,
    run_id: i64,
    index: usize,
    steps: Arc<Mutex<Vec<StepRun>>>,
}

impl StepProgress<'_> {
    fn set(&mut self, f: impl FnOnce(&mut StepRun)) {
        let snapshot = {
            let mut steps = self.steps.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(s) = steps.get_mut(self.index) {
                f(s);
            }
            steps.clone()
        };
        if let Err(e) = Runs::new(&self.runner.db).save_steps(self.run_id, &snapshot) {
            tracing::warn!(run_id = self.run_id, error = %e, "cannot save pipeline steps");
        }
        self.runner.publish(self.run_id);
    }
}

impl Progress for StepProgress<'_> {
    fn job(&mut self, job_id: i64) {
        self.set(|s| s.job_id = Some(job_id));
    }

    fn status(&mut self, _status: MessageStatus) {}
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use lokalsi_core::catalog::Modality;
    use lokalsi_core::pipelines::{ModelRef, Step, templates};

    use super::*;
    use crate::media::{MediaEvents, MediaService};
    use crate::python::PythonEngine;
    use lokalsi_engines::manifest::EngineManifest;
    use lokalsi_engines::modes::{ModelResolver, Resolved};
    use lokalsi_engines::scheduler::Scheduler;
    use lokalsi_engines::service::{EngineEvents, EngineService};

    struct NoEvents;
    impl EngineEvents for NoEvents {}
    impl MediaEvents for NoEvents {}
    impl PipelineEvents for NoEvents {}

    /// Nothing is installed.
    struct Empty;
    impl ModelResolver for Empty {
        fn resolve(
            &self,
            _: Modality,
            _: Option<&ModelRef>,
            _: bool,
        ) -> Result<Resolved, ModeError> {
            Err(ModeError::new("no_media_model", "none"))
        }
    }

    fn runner(dir: &Path) -> Arc<PipelineRunner> {
        let db = Arc::new(Db::open(&dir.join("app.db")).unwrap());
        let mk = |m: EngineManifest| {
            EngineService::new(
                m,
                db.clone(),
                reqwest::Client::new(),
                "windows-x64".into(),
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
                "windows-x64".into(),
                dir.join("engines"),
                &dir.join("logs"),
                Arc::new(NoEvents),
            ),
            Scheduler::new(),
            Arc::new(NoEvents),
            dir.to_path_buf(),
            dir.join("logs"),
        );
        let modes = MediaModes::with_media(
            db.clone(),
            media,
            mk(EngineManifest::llama_cpp()),
            Arc::new(Empty),
        );
        PipelineRunner::new(db, modes, Arc::new(NoEvents))
    }

    #[tokio::test]
    async fn invalid_definitions_and_missing_inputs_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let r = runner(dir.path());
        let mut p = templates("pl").remove(1);
        let err = r.start(&p, RunInput::default()).unwrap_err();
        assert_eq!(err.code, run_errors::MISSING_INPUT);
        p.steps.push(Step::new(StepMode::Chat)); // audio → chat
        let err = r
            .start(
                &p,
                RunInput {
                    file: Some(dir.path().join("x.wav")),
                    text: None,
                },
            )
            .unwrap_err();
        assert_eq!(err.code, run_errors::INVALID);
    }

    #[tokio::test]
    async fn failing_step_stops_the_run_and_marks_the_rest_cancelled() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("a.wav");
        std::fs::write(&wav, b"RIFF").unwrap();
        let r = runner(dir.path());
        let p = templates("pl").remove(1);
        let run = r
            .start(
                &p,
                RunInput {
                    file: Some(wav),
                    text: None,
                },
            )
            .unwrap();
        for _ in 0..100 {
            if !r.is_running(run.id) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let done = Runs::new(&r.db).get(run.id).unwrap().unwrap();
        assert_eq!(done.status, RunStatus::Failed);
        assert_eq!(done.error.as_deref(), Some("pipeline_step_failed: 1"));
        assert_eq!(done.steps[0].status, MessageStatus::Failed);
        assert!(
            done.steps[0]
                .error
                .as_deref()
                .unwrap()
                .starts_with("no_media_model")
        );
        assert_eq!(done.steps[1].status, MessageStatus::Cancelled);
        assert_eq!(done.steps[2].status, MessageStatus::Cancelled);
    }
}
