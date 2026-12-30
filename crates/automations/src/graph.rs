//! The graph format (ADR 0057 §1–2): nodes, typed sockets, wires, the node
//! catalogue and validation.

use std::collections::{BTreeMap, HashMap, HashSet};

use lokalsi_core::catalog::Modality;
use lokalsi_core::decisions::{self, Gate, Question};
use lokalsi_core::pipelines::{self, Port, StepMode};
use serde::{Deserialize, Serialize};

pub use lokalsi_core::pipelines::ModelRef;

/// Version of the stored graph format.
pub const VERSION: u32 = 1;
/// Most nodes an automation may have, input nodes included.
pub const MAX_NODES: usize = 24;
/// Longest prompt template of a chat node.
pub const MAX_PROMPT_CHARS: usize = pipelines::MAX_PROMPT_CHARS;
/// Most `{{name}}` variables a chat prompt may add besides `{{input}}`.
pub const MAX_VARIABLES: usize = 4;

/// Type of the data on a socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SocketType {
    Text,
    Number,
    Image,
    Audio,
    /// Text with timestamps (a transcript); usable wherever text is.
    Subtitles,
}

impl SocketType {
    /// True when a wire may carry data of this type into an input of type `into`:
    /// the same type, subtitles into text, or a number into text (written as a decimal).
    pub fn feeds(self, into: SocketType) -> bool {
        self == into
            || (into == SocketType::Text
                && matches!(self, SocketType::Subtitles | SocketType::Number))
    }

    pub fn from_port(port: Port) -> Self {
        match port {
            Port::Text => SocketType::Text,
            Port::Audio => SocketType::Audio,
            Port::Image => SocketType::Image,
            Port::Subtitles => SocketType::Subtitles,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    InputText,
    InputNumber,
    InputImage,
    InputAudio,
    /// Speech to text (whisper.cpp): audio → subtitles.
    Transcribe,
    /// Language model (llama.cpp): text (+ variables, + image) → text.
    Chat,
    /// Text to speech (Python worker): text → audio.
    Speak,
    /// Text to image (stable-diffusion.cpp): text → image.
    Image,
    /// Decision model (ADR 0024): text → the chosen answer; a gate may skip what follows.
    Decide,
    /// Puts texts together in order with a separator; no model.
    Join,
    /// A kind this version does not know (a newer app saved it).
    #[serde(other)]
    Unknown,
}

impl NodeKind {
    pub const ALL: [NodeKind; 10] = [
        NodeKind::InputText,
        NodeKind::InputNumber,
        NodeKind::InputImage,
        NodeKind::InputAudio,
        NodeKind::Transcribe,
        NodeKind::Chat,
        NodeKind::Speak,
        NodeKind::Image,
        NodeKind::Decide,
        NodeKind::Join,
    ];

    pub fn is_input(self) -> bool {
        matches!(
            self,
            NodeKind::InputText
                | NodeKind::InputNumber
                | NodeKind::InputImage
                | NodeKind::InputAudio
        )
    }

    pub fn from_mode(mode: StepMode) -> Self {
        match mode {
            StepMode::Transcribe => NodeKind::Transcribe,
            StepMode::Chat => NodeKind::Chat,
            StepMode::Speak => NodeKind::Speak,
            StepMode::Image => NodeKind::Image,
            StepMode::Decide => NodeKind::Decide,
        }
    }

    /// The Workshop mode behind an operation node.
    pub fn mode(self) -> Option<StepMode> {
        match self {
            NodeKind::Transcribe => Some(StepMode::Transcribe),
            NodeKind::Chat => Some(StepMode::Chat),
            NodeKind::Speak => Some(StepMode::Speak),
            NodeKind::Image => Some(StepMode::Image),
            NodeKind::Decide => Some(StepMode::Decide),
            _ => None,
        }
    }

    /// Catalogue modality of the model the node uses.
    pub fn modality(self) -> Option<Modality> {
        self.mode().map(StepMode::modality)
    }

    /// The input node that provides data of `port`.
    pub fn input_for(port: Port) -> Self {
        match port {
            Port::Audio => NodeKind::InputAudio,
            Port::Image => NodeKind::InputImage,
            Port::Text | Port::Subtitles => NodeKind::InputText,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Pos {
    pub x: f64,
    pub y: f64,
}

/// Parameters of a node. One shape for every kind; each kind reads only its
/// own fields and keeps the rest. Unknown fields survive a load and save.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NodeParams {
    /// Operation nodes: `None` = the default model of the mode.
    pub model: Option<ModelRef>,
    /// Chat: prompt template with `{{input}}` and up to 4 more `{{name}}` variables.
    pub prompt: Option<String>,
    /// Transcribe: spoken language (`auto`); speak: language of the text.
    pub language: Option<String>,
    /// Speak: voice profile from the library.
    pub voice_id: Option<i64>,
    /// Image: aspect ratio (`1:1`, `3:4`, `16:9`).
    pub aspect: Option<String>,
    /// Decide: the question; the chosen answer is the output.
    pub question: Option<Question>,
    /// Decide: nodes downstream run only on this answer; `None` = always.
    pub gate: Option<Gate>,
    /// Run only if the gates of these decide nodes passed (migrated chains, ADR 0057 §4).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub after: Vec<String>,
    /// Input text: default text.
    pub text: Option<String>,
    /// Input number: default value and its range.
    pub number: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub step: Option<f64>,
    /// Input text: a box with several lines.
    pub multiline: Option<bool>,
    /// Chat (Expert).
    pub temperature: Option<f32>,
    pub max_tokens: Option<u32>,
    pub top_p: Option<f32>,
    /// Chat and image (Expert); `None` = random.
    pub seed: Option<u64>,
    /// Speak (Expert): `speed`, `exaggeration`, `cfg_weight`, `temperature`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub speech: BTreeMap<String, f32>,
    /// Join: what goes between the texts; `None` = an empty line.
    pub separator: Option<String>,
    /// Image (Expert).
    pub steps: Option<u32>,
    pub cfg: Option<f32>,
    pub negative_prompt: Option<String>,
    /// Parameters taken from a number socket instead of their value (Expert).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub wired: Vec<String>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Node {
    /// Unique in the graph.
    pub id: String,
    pub kind: NodeKind,
    /// Shown instead of the kind's name.
    #[serde(default)]
    pub label: Option<String>,
    /// Canvas position; the list ignores it.
    #[serde(default)]
    pub pos: Pos,
    #[serde(default)]
    pub params: NodeParams,
}

impl Node {
    pub fn new(id: impl Into<String>, kind: NodeKind) -> Self {
        Node {
            id: id.into(),
            kind,
            label: None,
            pos: Pos::default(),
            params: NodeParams::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SocketRef {
    pub node: String,
    pub socket: String,
}

impl SocketRef {
    pub fn new(node: impl Into<String>, socket: impl Into<String>) -> Self {
        SocketRef {
            node: node.into(),
            socket: socket.into(),
        }
    }
}

/// An output socket feeding an input socket.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Wire {
    pub from: SocketRef,
    pub to: SocketRef,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Graph {
    #[serde(default = "version")]
    pub version: u32,
    #[serde(default)]
    pub nodes: Vec<Node>,
    #[serde(default)]
    pub wires: Vec<Wire>,
}

fn version() -> u32 {
    VERSION
}

impl Default for Graph {
    fn default() -> Self {
        Graph {
            version: VERSION,
            nodes: Vec::new(),
            wires: Vec::new(),
        }
    }
}

impl Graph {
    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    /// The wire into `node`'s input `socket`, if any (the first one).
    pub fn wire_into(&self, node: &str, socket: &str) -> Option<&Wire> {
        self.wires
            .iter()
            .find(|w| w.to.node == node && w.to.socket == socket)
    }

    /// Nodes whose output no wire reads: the automation's results.
    pub fn results(&self) -> Vec<&Node> {
        self.nodes
            .iter()
            .filter(|n| !n.kind.is_input() && !self.wires.iter().any(|w| w.from.node == n.id))
            .collect()
    }

    pub fn inputs(&self) -> Vec<&Node> {
        self.nodes.iter().filter(|n| n.kind.is_input()).collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SocketSpec {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: SocketType,
    pub required: bool,
}

fn spec(name: &str, ty: SocketType, required: bool) -> SocketSpec {
    SocketSpec {
        name: name.to_owned(),
        ty,
        required,
    }
}

/// Inputs of a join node: the first two are required.
pub const JOIN_INPUTS: [&str; 4] = ["text1", "text2", "text3", "text4"];

/// Expert number parameters that may become a number socket (`NodeParams::wired`).
pub const WIRABLE: [(NodeKind, &str); 3] = [
    (NodeKind::Image, "seed"),
    (NodeKind::Chat, "temperature"),
    (NodeKind::Speak, "speed"),
];

pub fn is_wirable(kind: NodeKind, param: &str) -> bool {
    WIRABLE.iter().any(|(k, p)| *k == kind && *p == param)
}

/// The `{{name}}` variables of a chat prompt other than `{{input}}`, in order, once each.
pub fn prompt_variables(prompt: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = prompt;
    while let Some(start) = rest.find("{{") {
        rest = &rest[start + 2..];
        let Some(end) = rest.find("}}") else { break };
        let name = &rest[..end];
        let valid = !name.is_empty()
            && name.len() <= 32
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if valid && name != "input" && !out.iter().any(|n| n == name) {
            out.push(name.to_owned());
            rest = &rest[end + 2..];
        }
    }
    out
}

/// Input sockets of a node: fixed per kind, plus chat variables and wired parameters.
pub fn input_sockets(node: &Node) -> Vec<SocketSpec> {
    use SocketType::*;
    let mut out = match node.kind {
        NodeKind::Transcribe => vec![spec("audio", Audio, true)],
        NodeKind::Chat => {
            let mut v = vec![spec("input", Text, true)];
            if let Some(p) = &node.params.prompt {
                v.extend(prompt_variables(p).iter().map(|n| spec(n, Text, true)));
            }
            v.push(spec("image", Image, false));
            v
        }
        NodeKind::Speak | NodeKind::Decide => vec![spec("text", Text, true)],
        NodeKind::Image => vec![spec("prompt", Text, true)],
        NodeKind::Join => JOIN_INPUTS
            .iter()
            .enumerate()
            .map(|(i, n)| spec(n, Text, i < 2))
            .collect(),
        _ => Vec::new(),
    };
    for p in &node.params.wired {
        if is_wirable(node.kind, p) && !out.iter().any(|s| &s.name == p) {
            out.push(spec(p, Number, true));
        }
    }
    out
}

/// The output socket of a node kind (one per kind in v1).
pub fn output_socket(kind: NodeKind) -> Option<SocketSpec> {
    use SocketType::*;
    let (name, ty) = match kind {
        NodeKind::InputText => ("text", Text),
        NodeKind::InputNumber => ("number", Number),
        NodeKind::InputImage => ("image", Image),
        NodeKind::InputAudio => ("audio", Audio),
        NodeKind::Transcribe => ("text", Subtitles),
        NodeKind::Chat => ("text", Text),
        NodeKind::Speak => ("audio", Audio),
        NodeKind::Image => ("image", Image),
        NodeKind::Decide => ("answer", Text),
        NodeKind::Join => ("text", Text),
        NodeKind::Unknown => return None,
    };
    Some(spec(name, ty, false))
}

/// A problem found by [`validate`]: on a node, on a wire (index) or on the whole automation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    #[serde(default)]
    pub node: Option<String>,
    #[serde(default)]
    pub wire: Option<usize>,
    /// `pipelines.issues.*` in the UI.
    pub code: String,
}

impl Issue {
    fn node(id: &str, code: &str) -> Self {
        Issue {
            node: Some(id.to_owned()),
            wire: None,
            code: code.to_owned(),
        }
    }

    fn wire(index: usize, code: &str) -> Self {
        Issue {
            node: None,
            wire: Some(index),
            code: code.to_owned(),
        }
    }

    fn whole(code: &str) -> Self {
        Issue {
            node: None,
            wire: None,
            code: code.to_owned(),
        }
    }
}

/// Edges between node indices: wires between known nodes, plus `after` links.
fn edges(graph: &Graph) -> Vec<(usize, usize)> {
    let index: HashMap<&str, usize> = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i))
        .collect();
    let mut out: Vec<(usize, usize)> = graph
        .wires
        .iter()
        .filter_map(|w| {
            Some((
                *index.get(w.from.node.as_str())?,
                *index.get(w.to.node.as_str())?,
            ))
        })
        .collect();
    for (i, n) in graph.nodes.iter().enumerate() {
        for a in n.params.after.iter().filter_map(|a| index.get(a.as_str())) {
            out.push((*a, i));
        }
    }
    out
}

/// Node indices in the order they run: every node after its sources; ties
/// broken by canvas position (top to bottom, then left to right), then by
/// list order. `Err` holds the nodes that sit on a loop.
pub fn order(graph: &Graph) -> Result<Vec<usize>, Vec<usize>> {
    let n = graph.nodes.len();
    let edges = edges(graph);
    let mut indegree = vec![0usize; n];
    for &(_, to) in &edges {
        indegree[to] += 1;
    }
    let key = |i: usize| {
        let p = graph.nodes[i].pos;
        (p.y, p.x, i)
    };
    let mut done = Vec::with_capacity(n);
    let mut taken = vec![false; n];
    loop {
        let next = (0..n)
            .filter(|&i| !taken[i] && indegree[i] == 0)
            .min_by(|&a, &b| {
                key(a)
                    .partial_cmp(&key(b))
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        let Some(i) = next else { break };
        taken[i] = true;
        done.push(i);
        for &(from, to) in &edges {
            if from == i {
                indegree[to] -= 1;
            }
        }
    }
    if done.len() == n {
        return Ok(done);
    }
    // Left over: nodes on a loop and nodes downstream of one. Report only the first.
    let left: Vec<usize> = (0..n).filter(|&i| !taken[i]).collect();
    let on_loop = left
        .iter()
        .copied()
        .filter(|&start| {
            let mut seen = HashSet::new();
            let mut stack = vec![start];
            while let Some(v) = stack.pop() {
                for &(from, to) in &edges {
                    if from == v && !taken[to] {
                        if to == start {
                            return true;
                        }
                        if seen.insert(to) {
                            stack.push(to);
                        }
                    }
                }
            }
            false
        })
        .collect();
    Err(on_loop)
}

/// Checks an automation while it is edited and before it runs.
pub fn validate(name: &str, graph: &Graph) -> Vec<Issue> {
    let mut issues = Vec::new();
    if name.trim().is_empty() {
        issues.push(Issue::whole("no_name"));
    }
    if graph.nodes.is_empty() {
        issues.push(Issue::whole("no_nodes"));
        return issues;
    }
    if graph.nodes.len() > MAX_NODES {
        issues.push(Issue::whole("too_many_nodes"));
    }
    if graph.nodes.iter().all(|n| n.kind.is_input()) {
        issues.push(Issue::whole("no_result"));
    }

    let mut seen = HashSet::new();
    for n in &graph.nodes {
        if n.id.trim().is_empty() || !seen.insert(n.id.as_str()) {
            issues.push(Issue::node(&n.id, "duplicate_id"));
        }
        if n.kind == NodeKind::Unknown {
            issues.push(Issue::node(&n.id, "unknown_kind"));
        }
    }

    // Wires: both ends exist, types fit, one wire per input.
    let mut taken: HashSet<(&str, &str)> = HashSet::new();
    for (i, w) in graph.wires.iter().enumerate() {
        let from = graph
            .node(&w.from.node)
            .and_then(|n| output_socket(n.kind))
            .filter(|s| s.name == w.from.socket);
        let to = graph
            .node(&w.to.node)
            .and_then(|n| input_sockets(n).into_iter().find(|s| s.name == w.to.socket));
        let (Some(from), Some(to)) = (from, to) else {
            issues.push(Issue::wire(i, "unknown_socket"));
            continue;
        };
        if !from.ty.feeds(to.ty) {
            issues.push(Issue::wire(i, "type_mismatch"));
        }
        if !taken.insert((w.to.node.as_str(), w.to.socket.as_str())) {
            issues.push(Issue::wire(i, "input_taken"));
        }
    }

    if let Err(on_loop) = order(graph) {
        for i in on_loop {
            issues.push(Issue::node(&graph.nodes[i].id, "cycle"));
        }
    }

    for n in &graph.nodes {
        let id = n.id.as_str();
        if n.kind.is_input() {
            if !graph.wires.iter().any(|w| w.from.node == n.id) {
                issues.push(Issue::node(id, "unused_input"));
            }
            if let (Some(min), Some(max)) = (n.params.min, n.params.max)
                && min > max
            {
                issues.push(Issue::node(id, "bad_range"));
            }
            continue;
        }
        if input_sockets(n)
            .iter()
            .any(|s| s.required && graph.wire_into(id, &s.name).is_none())
        {
            issues.push(Issue::node(id, "missing_input"));
        }
        if let Some(p) = &n.params.prompt {
            if p.chars().count() > MAX_PROMPT_CHARS {
                issues.push(Issue::node(id, "prompt_too_long"));
            }
            if n.kind == NodeKind::Chat && prompt_variables(p).len() > MAX_VARIABLES {
                issues.push(Issue::node(id, "too_many_variables"));
            }
        }
        if n.kind == NodeKind::Decide {
            match &n.params.question {
                None => issues.push(Issue::node(id, "no_question")),
                Some(q) if decisions::validate("-", std::slice::from_ref(q)).is_err() => {
                    issues.push(Issue::node(id, "bad_question"));
                }
                Some(q) => {
                    if n.params.gate.as_ref().is_some_and(|g| !g.fits(q)) {
                        issues.push(Issue::node(id, "bad_gate"));
                    }
                }
            }
        }
        let bad_after = n.params.after.iter().any(|after| {
            after == id
                || !graph
                    .node(after)
                    .is_some_and(|a| a.kind == NodeKind::Decide && a.params.gate.is_some())
        });
        if bad_after {
            issues.push(Issue::node(id, "bad_after"));
        }
    }
    issues
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wire(from: &str, out: &str, to: &str, input: &str) -> Wire {
        Wire {
            from: SocketRef::new(from, out),
            to: SocketRef::new(to, input),
        }
    }

    fn chat(id: &str, prompt: &str) -> Node {
        let mut n = Node::new(id, NodeKind::Chat);
        n.params.prompt = Some(prompt.into());
        n
    }

    fn codes(g: &Graph) -> Vec<(Option<String>, Option<usize>, String)> {
        validate("x", g)
            .into_iter()
            .map(|i| (i.node, i.wire, i.code))
            .collect()
    }

    #[test]
    fn socket_types_convert_only_to_text() {
        use SocketType::*;
        assert!(Subtitles.feeds(Text));
        assert!(Number.feeds(Text));
        assert!(!Text.feeds(Number));
        assert!(!Image.feeds(Text));
        assert!(!Audio.feeds(Text));
        assert!(!Text.feeds(Subtitles));
    }

    #[test]
    fn prompt_variables_become_sockets() {
        assert_eq!(
            prompt_variables("{{input}} w temacie {{topic}}, {{ bad }}, {{topic}}, {{a_1}} {{"),
            vec!["topic", "a_1"]
        );
        let n = chat("c", "{{input}} – {{topic}}");
        let names: Vec<String> = input_sockets(&n).into_iter().map(|s| s.name).collect();
        assert_eq!(names, vec!["input", "topic", "image"]);
        let mut img = Node::new("i", NodeKind::Image);
        img.params.wired = vec!["seed".into(), "nope".into()];
        let s = input_sockets(&img);
        assert_eq!(s.len(), 2);
        assert_eq!(s[1].ty, SocketType::Number);
    }

    /// in → chat ⇒ (image, speak) ; topic text + chat → second chat (fan-in)
    fn branching() -> Graph {
        let mut topic = Node::new("topic", NodeKind::InputText);
        topic.pos.y = 200.0;
        Graph {
            nodes: vec![
                Node::new("in", NodeKind::InputText),
                topic,
                chat("c1", "Opisz scenę: {{input}}"),
                Node::new("img", NodeKind::Image),
                Node::new("say", NodeKind::Speak),
                chat("c2", "{{input}} w temacie {{topic}}"),
            ],
            wires: vec![
                wire("in", "text", "c1", "input"),
                wire("c1", "text", "img", "prompt"),
                wire("c1", "text", "say", "text"),
                wire("c1", "text", "c2", "input"),
                wire("topic", "text", "c2", "topic"),
            ],
            ..Graph::default()
        }
    }

    #[test]
    fn branching_graph_is_valid_and_ordered() {
        let g = branching();
        assert_eq!(codes(&g), vec![]);
        let ids: Vec<&str> = order(&g)
            .unwrap()
            .into_iter()
            .map(|i| g.nodes[i].id.as_str())
            .collect();
        assert_eq!(ids.len(), 6);
        let pos = |id: &str| ids.iter().position(|x| *x == id).unwrap();
        assert!(pos("in") < pos("c1"));
        assert!(pos("c1") < pos("img") && pos("c1") < pos("c2"));
        assert!(pos("topic") < pos("c2"));
        let results: Vec<&str> = g.results().iter().map(|n| n.id.as_str()).collect();
        assert_eq!(results, vec!["img", "say", "c2"]);
    }

    #[test]
    fn order_breaks_ties_by_position() {
        let mut g = branching();
        g.wires.clear();
        g.nodes[0].pos = Pos { x: 0.0, y: 50.0 };
        g.nodes[2].pos = Pos { x: 0.0, y: -10.0 };
        let first = order(&g).unwrap()[0];
        assert_eq!(g.nodes[first].id, "c1");
    }

    #[test]
    fn loops_are_reported_on_their_nodes_only() {
        let mut g = branching();
        g.wires.push(wire("c2", "text", "c1", "image")); // wrong type too
        g.wires.push(wire("say", "audio", "say", "text")); // self loop, wrong type
        let c = codes(&g);
        assert!(c.contains(&(None, Some(5), "type_mismatch".into())));
        assert!(c.contains(&(Some("c1".into()), None, "cycle".into())));
        assert!(c.contains(&(Some("c2".into()), None, "cycle".into())));
        assert!(c.contains(&(Some("say".into()), None, "cycle".into())));
        // img only sits downstream of the loop
        assert!(!c.contains(&(Some("img".into()), None, "cycle".into())));
    }

    #[test]
    fn wire_problems() {
        let mut g = branching();
        g.wires.push(wire("in", "text", "c1", "input")); // second wire into one input
        g.wires.push(wire("in", "text", "ghost", "input"));
        g.wires.push(wire("in", "nope", "say", "text"));
        g.wires.push(wire("img", "image", "say", "text")); // image → text
        let c = codes(&g);
        assert!(c.contains(&(None, Some(5), "input_taken".into())));
        assert!(c.contains(&(None, Some(6), "unknown_socket".into())));
        assert!(c.contains(&(None, Some(7), "unknown_socket".into())));
        assert!(c.contains(&(None, Some(8), "type_mismatch".into())));
    }

    #[test]
    fn node_problems() {
        let mut g = branching();
        g.wires.retain(|w| w.to.socket != "topic"); // c2 misses a variable, topic unused
        g.nodes.push(Node::new("d", NodeKind::Decide));
        g.nodes.push(Node {
            kind: NodeKind::Unknown,
            ..Node::new("d", NodeKind::Unknown)
        });
        g.nodes[4].params.after = vec!["img".into()];
        let mut n = Node::new("num", NodeKind::InputNumber);
        n.params.min = Some(5.0);
        n.params.max = Some(1.0);
        g.nodes.push(n);
        g.nodes.push(chat("many", "{{a}}{{b}}{{c}}{{d}}{{e}}"));
        let c = codes(&g);
        for (node, code) in [
            ("c2", "missing_input"),
            ("topic", "unused_input"),
            ("d", "no_question"),
            ("d", "duplicate_id"),
            ("d", "unknown_kind"),
            ("say", "bad_after"),
            ("num", "bad_range"),
            ("many", "too_many_variables"),
        ] {
            assert!(
                c.contains(&(Some(node.into()), None, code.into())),
                "{node} {code}: {c:?}"
            );
        }
    }

    #[test]
    fn empty_and_input_only_graphs() {
        assert_eq!(
            validate(" ", &Graph::default())
                .into_iter()
                .map(|i| i.code)
                .collect::<Vec<_>>(),
            vec!["no_name", "no_nodes"]
        );
        let g = Graph {
            nodes: vec![Node::new("in", NodeKind::InputText)],
            ..Graph::default()
        };
        let c: Vec<String> = validate("x", &g).into_iter().map(|i| i.code).collect();
        assert_eq!(c, vec!["no_result", "unused_input"]);
    }

    #[test]
    fn json_roundtrip_keeps_unknown_fields_and_kinds() {
        let raw = r#"{"nodes":[{"id":"a","kind":"warp_drive","params":{"future":1}},
            {"id":"b","kind":"chat","params":{"prompt":"x","future":[1,2]}}],"wires":[]}"#;
        let g: Graph = serde_json::from_str(raw).unwrap();
        assert_eq!(g.version, VERSION);
        assert_eq!(g.nodes[0].kind, NodeKind::Unknown);
        assert_eq!(g.nodes[1].params.extra["future"], serde_json::json!([1, 2]));
        let back: Graph = serde_json::from_str(&serde_json::to_string(&g).unwrap()).unwrap();
        assert_eq!(back.nodes[1], g.nodes[1]);
    }
}
