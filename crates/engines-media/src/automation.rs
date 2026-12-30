//! Runs automations (ADR 0057 §3): validates the graph and the input values,
//! then executes the nodes one at a time in topological order, passing each
//! output along its wires. Media nodes are ordinary jobs (queue, VRAM
//! scheduler, Gallery entries tagged with the run); chat nodes are one-shot
//! completions. Every change of a node is stored and published.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use base64::Engine as _;
use lokalsi_automations::{
    Automation, AutomationRun, AutomationRuns, Graph, InputValue, JOIN_INPUTS, Node, NodeKind,
    NodeOutput, NodeRun, SocketType, input_sockets, order, prompt_variables, validate,
};
use lokalsi_core::chats::MessageStatus;
use lokalsi_core::db::Db;
use lokalsi_core::jobs::{Job, Jobs};
use lokalsi_core::pipelines::{RunStatus, render_prompt};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::media_modes::{ImageOptions, MediaModes, SpeechOptions};
use lokalsi_engines::llama::{ChatMessage, ChatParams};
use lokalsi_engines::modes::{ModeError, Progress};
use lokalsi_engines::service::error_codes;

pub mod run_errors {
    /// The graph did not pass [`lokalsi_automations::validate`]; detail = first issue code.
    pub const INVALID: &str = "pipeline_invalid";
    /// An input node has no value; detail = the node id.
    pub const MISSING_INPUT: &str = "pipeline_missing_input";
    /// A node failed; the node holds the reason.
    pub const STEP_FAILED: &str = "pipeline_step_failed";
}

/// Largest image a chat node sends to a model that sees (as in the chat, ADR 0054).
const MAX_CHAT_IMAGE_BYTES: u64 = 20 * 1024 * 1024;

pub trait AutomationEvents: Send + Sync + 'static {
    fn run_updated(&self, _run: &AutomationRun) {}
}

pub struct AutomationRunner {
    db: Arc<Db>,
    modes: Arc<MediaModes>,
    events: Arc<dyn AutomationEvents>,
    runs: Mutex<HashMap<i64, CancellationToken>>,
}

/// The values of the input nodes after defaults and checks, by node id.
pub fn resolve_inputs(
    automation: &Automation,
    given: &BTreeMap<String, InputValue>,
) -> Result<BTreeMap<String, InputValue>, ModeError> {
    let mut out = BTreeMap::new();
    for node in automation.graph.inputs() {
        let v = given.get(&node.id).cloned().unwrap_or_default();
        let p = &node.params;
        let missing = || ModeError::new(run_errors::MISSING_INPUT, node.id.clone());
        let value = match node.kind {
            NodeKind::InputText => {
                let text = v
                    .text
                    .filter(|t| !t.trim().is_empty())
                    .or_else(|| p.text.clone().filter(|t| !t.trim().is_empty()))
                    .ok_or_else(missing)?;
                InputValue {
                    text: Some(text),
                    ..InputValue::default()
                }
            }
            NodeKind::InputNumber => {
                let mut n = v
                    .number
                    .or(p.number)
                    .filter(|n| n.is_finite())
                    .ok_or_else(missing)?;
                if let Some(min) = p.min {
                    n = n.max(min);
                }
                if let Some(max) = p.max {
                    n = n.min(max);
                }
                InputValue {
                    number: Some(n),
                    ..InputValue::default()
                }
            }
            NodeKind::InputImage | NodeKind::InputAudio => {
                let file = v.file.filter(|f| f.is_file()).ok_or_else(missing)?;
                InputValue {
                    file: Some(file),
                    ..InputValue::default()
                }
            }
            _ => continue,
        };
        out.insert(node.id.clone(), value);
    }
    Ok(out)
}

/// A node is skipped when a gate it waits for (`after`) did not pass, or a
/// node it reads was skipped or closed its gate.
pub fn is_skipped(
    graph: &Graph,
    node: &Node,
    outputs: &HashMap<String, NodeOutput>,
    skipped: &[String],
) -> bool {
    let gate_closed =
        node.params.after.iter().any(|a| {
            skipped.contains(a) || outputs.get(a).and_then(|o| o.gate_passed) != Some(true)
        });
    gate_closed
        || graph
            .wires
            .iter()
            .any(|w| w.to.node == node.id && skipped.contains(&w.from.node))
}

fn input_output(node: &Node, value: &InputValue) -> NodeOutput {
    let ty = match node.kind {
        NodeKind::InputNumber => SocketType::Number,
        NodeKind::InputImage => SocketType::Image,
        NodeKind::InputAudio => SocketType::Audio,
        _ => SocketType::Text,
    };
    NodeOutput {
        ty,
        text: value.text.clone().unwrap_or_default(),
        number: value.number,
        files: value.file.clone().into_iter().collect(),
        gate_passed: None,
    }
}

/// The text a value gives a text input: numbers written as decimals.
pub fn as_text(o: &NodeOutput) -> String {
    match (o.ty, o.number) {
        (SocketType::Number, Some(n)) => format_number(n),
        _ => o.text.clone(),
    }
}

fn format_number(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

/// The prompt of a chat node: `{{input}}` as in pipelines, then every other variable.
pub fn chat_prompt(template: Option<&str>, inputs: &HashMap<String, NodeOutput>) -> String {
    let input = inputs.get("input").map(as_text).unwrap_or_default();
    let mut prompt = render_prompt(template, input.trim());
    for name in prompt_variables(template.unwrap_or_default()) {
        let value = inputs.get(&name).map(as_text).unwrap_or_default();
        prompt = prompt.replace(&format!("{{{{{name}}}}}"), value.trim());
    }
    prompt
}

fn image_data_uri(path: &Path) -> Result<String, ModeError> {
    let mime = match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        _ => return Err(ModeError::new("bad_image", "png, jpeg or webp only")),
    };
    let size = std::fs::metadata(path)
        .map_err(|e| ModeError::new("not_found", e.to_string()))?
        .len();
    if size > MAX_CHAT_IMAGE_BYTES {
        return Err(ModeError::new("image_too_large", size.to_string()));
    }
    let bytes = std::fs::read(path).map_err(|e| ModeError::new("not_found", e.to_string()))?;
    Ok(format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

impl AutomationRunner {
    pub fn new(
        db: Arc<Db>,
        modes: Arc<MediaModes>,
        events: Arc<dyn AutomationEvents>,
    ) -> Arc<Self> {
        match AutomationRuns::new(&db).fail_unfinished(error_codes::INTERRUPTED) {
            Ok(n) if n > 0 => {
                tracing::info!(count = n, "unfinished automation runs marked as failed")
            }
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "cannot clean up unfinished automation runs"),
        }
        Arc::new(AutomationRunner {
            db,
            modes,
            events,
            runs: Mutex::new(HashMap::new()),
        })
    }

    pub fn modes(&self) -> &Arc<MediaModes> {
        &self.modes
    }

    pub fn db(&self) -> &Arc<Db> {
        &self.db
    }

    /// Checks the graph and the inputs, stores the run and starts it in the
    /// background. Returns the queued run.
    pub fn start(
        self: &Arc<Self>,
        automation: &Automation,
        inputs: BTreeMap<String, InputValue>,
    ) -> Result<AutomationRun, ModeError> {
        if let Some(first) = validate(&automation.name, &automation.graph).first() {
            return Err(ModeError::new(run_errors::INVALID, first.code.clone()));
        }
        let inputs = resolve_inputs(automation, &inputs)?;
        let run = AutomationRuns::new(&self.db)
            .create(automation, &inputs)
            .map_err(|e| ModeError::new("error", e.to_string()))?;
        tracing::info!(
            run_id = run.id,
            automation = ?automation.id,
            template = ?automation.template,
            nodes = automation.graph.nodes.len(),
            wires = automation.graph.wires.len(),
            "automation run started"
        );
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
                tracing::info!(run_id, "automation run cancelled by the user");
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
        if let Ok(Some(run)) = AutomationRuns::new(&self.db).get(run_id) {
            self.events.run_updated(&run);
        }
    }

    /// Executes a stored run to the end and waits for it.
    pub async fn run(self: Arc<Self>, run: AutomationRun, cancel: CancellationToken) {
        let id = run.id;
        let started = Instant::now();
        let runs = AutomationRuns::new(&self.db);
        let _ = runs.set_status(id, RunStatus::Running, None);
        self.publish(id);
        let graph = &run.definition.graph;
        let nodes = Arc::new(Mutex::new(run.nodes.clone()));
        let mut outputs: HashMap<String, NodeOutput> = HashMap::new();
        let mut skipped: Vec<String> = Vec::new();
        let mut failure: Option<(RunStatus, Option<String>)> = None;
        let sorted = order(graph).unwrap_or_default();

        for index in sorted {
            let node = &graph.nodes[index];
            if cancel.is_cancelled() {
                failure = Some((RunStatus::Cancelled, None));
                break;
            }
            let mut progress = NodeProgress {
                runner: &self,
                run_id: id,
                node: node.id.clone(),
                nodes: Arc::clone(&nodes),
            };

            if is_skipped(graph, node, &outputs, &skipped) {
                tracing::info!(run_id = id, node = %node.id, "node skipped by a decision gate");
                progress.set(|s| {
                    s.status = MessageStatus::Cancelled;
                    s.skipped = true;
                });
                skipped.push(node.id.clone());
                continue;
            }

            if node.kind.is_input() {
                let value = run.inputs.get(&node.id).cloned().unwrap_or_default();
                let out = input_output(node, &value);
                progress.set(|s| {
                    s.status = MessageStatus::Done;
                    s.output = Some(out.clone());
                });
                outputs.insert(node.id.clone(), out);
                continue;
            }

            let inputs: HashMap<String, NodeOutput> = input_sockets(node)
                .into_iter()
                .filter_map(|s| {
                    let w = graph.wire_into(&node.id, &s.name)?;
                    Some((s.name, outputs.get(&w.from.node)?.clone()))
                })
                .collect();
            progress.set(|s| s.status = MessageStatus::Running);
            let node_started = Instant::now();
            let tag = json!({ "pipeline_run": id, "pipeline": run.name, "node": node.id });
            tracing::info!(run_id = id, node = %node.id, kind = ?node.kind, "automation node started");
            let result = self.exec(node, &inputs, &tag, &mut progress, &cancel).await;
            let elapsed = node_started.elapsed().as_millis() as u64;
            match result {
                Ok(out) => {
                    tracing::info!(run_id = id, node = %node.id, elapsed_ms = elapsed, "automation node finished");
                    tracing::debug!(output = %lokalsi_core::logging::loggable_content(&out.text), "automation node output");
                    if out.gate_passed == Some(false) {
                        tracing::info!(run_id = id, node = %node.id, "decision gate closed");
                    }
                    progress.set(|s| {
                        s.status = MessageStatus::Done;
                        s.output = Some(out.clone());
                        s.duration_ms = Some(elapsed);
                    });
                    if out.gate_passed == Some(false) {
                        // Nodes reading this one stop here; other branches go on.
                        skipped.push(node.id.clone());
                    }
                    outputs.insert(node.id.clone(), out);
                }
                Err(e) => {
                    if cancel.is_cancelled() || e.code == error_codes::INTERRUPTED {
                        progress.set(|s| s.status = MessageStatus::Cancelled);
                        failure = Some((RunStatus::Cancelled, None));
                    } else {
                        tracing::error!(run_id = id, node = %node.id, error = %e, "automation node failed");
                        progress.set(|s| {
                            s.status = MessageStatus::Failed;
                            s.error = Some(e.to_string());
                            s.duration_ms = Some(elapsed);
                        });
                        failure = Some((
                            RunStatus::Failed,
                            Some(format!("{}: {}", run_errors::STEP_FAILED, node.id)),
                        ));
                    }
                    break;
                }
            }
        }

        if failure.is_some() {
            let mut n = nodes.lock().unwrap_or_else(|p| p.into_inner());
            for st in n.values_mut().filter(|s| s.status == MessageStatus::Queued) {
                st.status = MessageStatus::Cancelled;
            }
            let _ = runs.save_nodes(id, &n);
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
            "automation run finished"
        );
        self.publish(id);
    }

    async fn exec(
        &self,
        node: &Node,
        inputs: &HashMap<String, NodeOutput>,
        tag: &serde_json::Value,
        progress: &mut NodeProgress<'_>,
        cancel: &CancellationToken,
    ) -> Result<NodeOutput, ModeError> {
        let p = &node.params;
        let text_of = |socket: &str| inputs.get(socket).map(as_text).unwrap_or_default();
        // A wired Expert parameter wins over its value.
        let number_of = |socket: &str| {
            p.wired
                .iter()
                .any(|w| w == socket)
                .then(|| inputs.get(socket).and_then(|o| o.number))
                .flatten()
        };
        let output = |ty, text: String, files: Vec<PathBuf>| NodeOutput {
            ty,
            text,
            number: None,
            files,
            gate_passed: None,
        };
        match node.kind {
            NodeKind::Transcribe => {
                let file = inputs
                    .get("audio")
                    .and_then(|o| o.files.first().cloned())
                    .ok_or_else(|| ModeError::new(run_errors::MISSING_INPUT, "audio"))?;
                let job = self
                    .modes
                    .transcribe(
                        file,
                        p.language.clone(),
                        p.model.as_ref(),
                        Some(tag),
                        progress,
                        cancel,
                    )
                    .await?;
                Ok(output(SocketType::Subtitles, job.text.clone(), Vec::new()))
            }
            NodeKind::Chat => {
                let prompt = chat_prompt(p.prompt.as_deref(), inputs);
                let mut message = ChatMessage::text("user", prompt);
                if let Some(img) = inputs.get("image").and_then(|o| o.files.first()) {
                    message.images.push(image_data_uri(img)?);
                }
                let params = ChatParams {
                    temperature: number_of("temperature")
                        .map(|t| t as f32)
                        .or(p.temperature)
                        .filter(|t| t.is_finite())
                        .map(|t| t.clamp(0.0, 2.0)),
                    top_p: p.top_p.filter(|t| t.is_finite()).map(|t| t.clamp(0.0, 1.0)),
                    max_tokens: p.max_tokens,
                    ..ChatParams::default()
                };
                let (answer, _) = self
                    .modes
                    .chat(&[message], p.model.as_ref(), &params, progress, cancel)
                    .await?;
                if answer.trim().is_empty() {
                    return Err(ModeError::new("no_result", "empty answer"));
                }
                Ok(output(SocketType::Text, answer, Vec::new()))
            }
            NodeKind::Speak => {
                let text = text_of("text");
                let mut settings = p.speech.clone();
                if let Some(speed) = number_of("speed") {
                    settings.insert("speed".into(), speed as f32);
                }
                let opts = SpeechOptions {
                    language: p.language.clone(),
                    voice_id: p.voice_id,
                    model: p.model.clone(),
                    settings,
                };
                let job = self
                    .modes
                    .speak(&text, &opts, Some(tag), progress, cancel)
                    .await?;
                Ok(output(SocketType::Audio, text, files_with(&job, &["wav"])))
            }
            NodeKind::Image => {
                let prompt = text_of("prompt");
                let opts = ImageOptions {
                    negative_prompt: p.negative_prompt.clone().unwrap_or_default(),
                    count: None,
                    seed: number_of("seed")
                        .filter(|s| s.is_finite() && *s >= 0.0)
                        .map(|s| s as u64)
                        .or(p.seed),
                    steps: p.steps,
                    cfg_scale: p.cfg,
                    size: None,
                };
                let job = self
                    .modes
                    .image_with(
                        &prompt,
                        p.aspect.as_deref(),
                        p.model.as_ref(),
                        &opts,
                        Some(tag),
                        progress,
                        cancel,
                    )
                    .await?;
                Ok(output(
                    SocketType::Image,
                    prompt,
                    files_with(&job, &["png"]),
                ))
            }
            NodeKind::Decide => {
                let question = p
                    .question
                    .clone()
                    .ok_or_else(|| ModeError::new(run_errors::MISSING_INPUT, "question"))?;
                let (job, decision) = self
                    .modes
                    .decide(
                        text_of("text").trim(),
                        vec![question],
                        p.model.as_ref(),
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
                Ok(NodeOutput {
                    gate_passed: p.gate.as_ref().map(|g| g.passes(answer)),
                    ..output(SocketType::Text, answer.label.clone(), Vec::new())
                })
            }
            NodeKind::Join => {
                let separator = p.separator.as_deref().unwrap_or(
                    "

",
                );
                let parts: Vec<String> = JOIN_INPUTS
                    .iter()
                    .filter_map(|s| inputs.get(*s).map(as_text))
                    .collect();
                Ok(output(SocketType::Text, parts.join(separator), Vec::new()))
            }
            _ => Err(ModeError::new("unknown_kind", format!("{:?}", node.kind))),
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

struct NodeProgress<'a> {
    runner: &'a AutomationRunner,
    run_id: i64,
    node: String,
    nodes: Arc<Mutex<BTreeMap<String, NodeRun>>>,
}

impl NodeProgress<'_> {
    fn set(&mut self, f: impl FnOnce(&mut NodeRun)) {
        let snapshot = {
            let mut nodes = self.nodes.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(s) = nodes.get_mut(&self.node) {
                f(s);
            }
            nodes.clone()
        };
        if let Err(e) = AutomationRuns::new(&self.runner.db).save_nodes(self.run_id, &snapshot) {
            tracing::warn!(run_id = self.run_id, error = %e, "cannot save automation nodes");
        }
        self.runner.publish(self.run_id);
    }
}

impl Progress for NodeProgress<'_> {
    fn job(&mut self, job_id: i64) {
        self.set(|s| s.job_id = Some(job_id));
    }

    fn status(&mut self, _status: MessageStatus) {}
}

#[cfg(test)]
mod tests {
    use lokalsi_automations::{SocketRef, Wire, templates};
    use lokalsi_core::catalog::Modality;
    use lokalsi_core::pipelines::ModelRef;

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
    impl AutomationEvents for NoEvents {}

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

    fn runner(dir: &Path) -> Arc<AutomationRunner> {
        let db = Arc::new(Db::open(&dir.join("app.db")).unwrap());
        lokalsi_automations::migrate(&db).unwrap();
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
        AutomationRunner::new(db, modes, Arc::new(NoEvents))
    }

    fn text(t: &str) -> NodeOutput {
        NodeOutput {
            ty: SocketType::Text,
            text: t.into(),
            number: None,
            files: vec![],
            gate_passed: None,
        }
    }

    async fn finish(r: &AutomationRunner, id: i64) -> AutomationRun {
        for _ in 0..200 {
            if !r.is_running(id) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        AutomationRuns::new(&r.db).get(id).unwrap().unwrap()
    }

    #[test]
    fn chat_prompt_fills_every_variable() {
        let mut inputs = HashMap::new();
        inputs.insert("input".to_owned(), text(" kot "));
        inputs.insert(
            "n".to_owned(),
            NodeOutput {
                ty: SocketType::Number,
                number: Some(3.0),
                ..text("")
            },
        );
        assert_eq!(
            chat_prompt(Some("Napisz {{n}} zdania o: {{input}}"), &inputs),
            "Napisz 3 zdania o: kot"
        );
        assert_eq!(chat_prompt(Some("Streść"), &inputs), "Streść\n\nkot");
        assert_eq!(format_number(0.5), "0.5");
        assert_eq!(format_number(-2.0), "-2");
    }

    #[test]
    fn inputs_take_defaults_clamp_and_check_files() {
        let mut a = templates("pl").remove(2); // text input
        let mut num = Node::new("n", NodeKind::InputNumber);
        num.params.number = Some(50.0);
        num.params.max = Some(10.0);
        a.graph.nodes.push(num);
        let err = resolve_inputs(&a, &BTreeMap::new()).unwrap_err();
        assert_eq!(
            (err.code.as_str(), err.detail.as_str()),
            (run_errors::MISSING_INPUT, "in")
        );
        a.graph.nodes[0].params.text = Some("Las".into());
        let got = resolve_inputs(&a, &BTreeMap::new()).unwrap();
        assert_eq!(got["in"].text.as_deref(), Some("Las"));
        assert_eq!(got["n"].number, Some(10.0));

        let audio = templates("pl").remove(0);
        let mut given = BTreeMap::new();
        given.insert(
            "in".to_owned(),
            InputValue {
                file: Some("missing.wav".into()),
                ..InputValue::default()
            },
        );
        assert!(resolve_inputs(&audio, &given).is_err());
    }

    #[test]
    fn skipping_follows_gates_and_sources() {
        let mut g = Graph::default();
        g.nodes.push(Node::new("d", NodeKind::Decide));
        let mut late = Node::new("late", NodeKind::Chat);
        late.params.after = vec!["d".into()];
        g.nodes.push(late.clone());
        g.nodes.push(Node::new("below", NodeKind::Speak));
        g.wires.push(Wire {
            from: SocketRef::new("d", "answer"),
            to: SocketRef::new("below", "text"),
        });
        let mut outputs = HashMap::new();
        outputs.insert(
            "d".to_owned(),
            NodeOutput {
                gate_passed: Some(true),
                ..text("tak")
            },
        );
        assert!(!is_skipped(&g, &late, &outputs, &[]));
        assert!(!is_skipped(&g, &g.nodes[2], &outputs, &[]));
        outputs.get_mut("d").unwrap().gate_passed = Some(false);
        let skipped = vec!["d".to_owned()];
        assert!(is_skipped(&g, &late, &outputs, &skipped));
        assert!(is_skipped(&g, &g.nodes[2], &outputs, &skipped));
    }

    #[tokio::test]
    async fn invalid_graphs_and_missing_inputs_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let r = runner(dir.path());
        let mut a = templates("pl").remove(1);
        let err = r.start(&a, BTreeMap::new()).unwrap_err();
        assert_eq!(err.code, run_errors::MISSING_INPUT);
        a.graph.wires.clear();
        let err = r.start(&a, BTreeMap::new()).unwrap_err();
        assert_eq!(err.code, run_errors::INVALID);
    }

    #[tokio::test]
    async fn failing_node_stops_the_run_and_marks_the_rest_cancelled() {
        let dir = tempfile::tempdir().unwrap();
        let r = runner(dir.path());
        let a = templates("pl").remove(2); // in → chat → image; in → chat → speak
        let mut inputs = BTreeMap::new();
        inputs.insert(
            "in".to_owned(),
            InputValue {
                text: Some("Las nocą".into()),
                ..InputValue::default()
            },
        );
        let run = r.start(&a, inputs).unwrap();
        let done = finish(&r, run.id).await;
        assert_eq!(done.status, RunStatus::Failed);
        assert_eq!(done.nodes["in"].status, MessageStatus::Done);
        assert_eq!(done.nodes["in"].output.as_ref().unwrap().text, "Las nocą");
        // s1 runs first (row 0); it has no model
        assert_eq!(done.error.as_deref(), Some("pipeline_step_failed: s1"));
        assert_eq!(done.nodes["s1"].status, MessageStatus::Failed);
        for id in ["s2", "s3", "s4"] {
            assert_eq!(done.nodes[id].status, MessageStatus::Cancelled, "{id}");
        }
    }

    #[tokio::test]
    async fn join_runs_without_a_model_and_turns_numbers_into_text() {
        let dir = tempfile::tempdir().unwrap();
        let r = runner(dir.path());
        let mut g = Graph::default();
        g.nodes.push(Node::new("a", NodeKind::InputText));
        let mut n = Node::new("n", NodeKind::InputNumber);
        n.params.number = Some(3.0);
        g.nodes.push(n);
        let mut j = Node::new("j", NodeKind::Join);
        j.params.separator = Some(" | ".into());
        g.nodes.push(j);
        for (from, out, input) in [("a", "text", "text1"), ("n", "number", "text2")] {
            g.wires.push(Wire {
                from: SocketRef::new(from, out),
                to: SocketRef::new("j", input),
            });
        }
        let a = Automation {
            id: None,
            name: "join".into(),
            template: None,
            graph: g,
        };
        let mut inputs = BTreeMap::new();
        inputs.insert(
            "a".to_owned(),
            InputValue {
                text: Some("kot".into()),
                ..InputValue::default()
            },
        );
        let run = r.start(&a, inputs).unwrap();
        let done = finish(&r, run.id).await;
        assert_eq!(done.status, RunStatus::Done, "{:?}", done.error);
        assert_eq!(done.nodes["j"].output.as_ref().unwrap().text, "kot | 3");
    }

    #[tokio::test]
    async fn a_cancelled_run_stops_before_the_next_node() {
        let dir = tempfile::tempdir().unwrap();
        let r = runner(dir.path());
        let mut a = templates("pl").remove(2);
        a.graph.nodes[0].params.text = Some("x".into());
        let inputs = resolve_inputs(&a, &BTreeMap::new()).unwrap();
        let run = AutomationRuns::new(&r.db).create(&a, &inputs).unwrap();
        let cancel = CancellationToken::new();
        cancel.cancel();
        Arc::clone(&r).run(run.clone(), cancel).await;
        let done = AutomationRuns::new(&r.db).get(run.id).unwrap().unwrap();
        assert_eq!(done.status, RunStatus::Cancelled);
        assert!(
            done.nodes
                .values()
                .all(|n| n.status == MessageStatus::Cancelled)
        );
    }
}
