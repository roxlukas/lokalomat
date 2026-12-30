//! Saved linear pipelines and the built-in templates as graphs (ADR 0057 §4),
//! and the auto-layout of a graph on the canvas.

use lokalsi_core::pipelines::{self, Pipeline};

use crate::graph::{
    Graph, Node, NodeKind, NodeParams, Pos, SocketRef, Wire, input_sockets, order, output_socket,
};
use crate::store::Automation;

/// Id of the input node of a converted pipeline.
pub const INPUT_ID: &str = "in";
/// Canvas grid of the auto-layout.
pub const COLUMN_WIDTH: f64 = 300.0;
pub const ROW_HEIGHT: f64 = 200.0;

/// Id of the node made from step `n` (1-based).
pub fn step_id(n: usize) -> String {
    format!("s{n}")
}

/// A linear pipeline as a graph: one input node, one node per step, and a wire
/// for every `Step.from`. A closed decision gate used to stop every later step;
/// steps that do not hang below the gate get `after` so they stay skipped.
pub fn from_pipeline(p: &Pipeline) -> Graph {
    let mut g = Graph::default();
    let sources: Vec<usize> = p
        .steps
        .iter()
        .enumerate()
        .map(|(i, s)| s.source(i) as usize)
        .collect();
    if sources.contains(&0) {
        let port = pipelines::input_port(p).unwrap_or(pipelines::Port::Text);
        g.nodes.push(Node::new(INPUT_ID, NodeKind::input_for(port)));
    }
    for (i, step) in p.steps.iter().enumerate() {
        let kind = NodeKind::from_mode(step.mode);
        let mut node = Node::new(step_id(i + 1), kind);
        node.params = NodeParams {
            model: step.model.clone(),
            prompt: step.prompt.clone(),
            language: step.language.clone(),
            voice_id: step.voice_id,
            aspect: step.aspect.clone(),
            question: step.question.clone(),
            gate: step.gate.clone(),
            ..NodeParams::default()
        };
        let src = sources[i];
        if src <= i {
            let from_id = if src == 0 {
                INPUT_ID.to_owned()
            } else {
                step_id(src)
            };
            let from_kind = g.node(&from_id).map(|n| n.kind);
            let out = from_kind.and_then(output_socket);
            let input = input_sockets(&node).into_iter().next();
            if let (Some(out), Some(input)) = (out, input) {
                g.wires.push(Wire {
                    from: SocketRef::new(from_id, out.name),
                    to: SocketRef::new(node.id.clone(), input.name),
                });
            }
        }
        g.nodes.push(node);
    }

    // Step `j` (0-based) hangs below step `d` when following its sources reaches `d`.
    let below = |j: usize, d: usize| {
        let mut at = j;
        loop {
            let src = sources[at];
            if src == 0 || src > at {
                return false;
            }
            if src - 1 == d {
                return true;
            }
            at = src - 1;
        }
    };
    let offset = usize::from(g.node(INPUT_ID).is_some());
    for (d, step) in p.steps.iter().enumerate() {
        if step.gate.is_none() {
            continue;
        }
        for j in d + 1..p.steps.len() {
            if !below(j, d) {
                g.nodes[offset + j].params.after.push(step_id(d + 1));
            }
        }
    }
    layout(&mut g);
    g
}

/// Places the nodes on a grid: the column is the longest path from a node
/// without sources, the row is the order within the column.
pub fn layout(g: &mut Graph) {
    let Ok(sorted) = order(g) else { return };
    let index = |id: &str| g.nodes.iter().position(|n| n.id == id);
    let mut column = vec![0usize; g.nodes.len()];
    for &i in &sorted {
        let id = g.nodes[i].id.clone();
        let mut sources: Vec<usize> = g
            .wires
            .iter()
            .filter(|w| w.to.node == id)
            .filter_map(|w| index(&w.from.node))
            .collect();
        sources.extend(g.nodes[i].params.after.iter().filter_map(|a| index(a)));
        column[i] = sources.iter().map(|&s| column[s] + 1).max().unwrap_or(0);
    }
    let mut rows = vec![0usize; column.iter().max().map_or(0, |m| m + 1)];
    for &i in &sorted {
        let c = column[i];
        g.nodes[i].pos = Pos {
            x: c as f64 * COLUMN_WIDTH,
            y: rows[c] as f64 * ROW_HEIGHT,
        };
        rows[c] += 1;
    }
}

/// Built-in templates (the free `templates()`) as graphs.
pub fn templates(lang: &str) -> Vec<Automation> {
    pipelines::templates(lang)
        .iter()
        .map(|p| Automation {
            id: None,
            name: p.name.clone(),
            template: p.template.clone(),
            graph: from_pipeline(p),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use lokalsi_core::decisions::{self, Gate, Question};
    use lokalsi_core::pipelines::{Step, StepMode};

    use super::*;
    use crate::graph::validate;

    #[test]
    fn templates_convert_to_valid_graphs() {
        for lang in ["pl", "en"] {
            for a in templates(lang) {
                let issues = validate(&a.name, &a.graph);
                assert!(issues.is_empty(), "{lang} {}: {issues:?}", a.name);
            }
        }
        let all = templates("pl");
        // summary: audio input → transcribe → chat
        let g = &all[0].graph;
        assert_eq!(g.nodes[0].kind, NodeKind::InputAudio);
        assert_eq!(g.wires[0].to, SocketRef::new("s1", "audio"));
        assert_eq!(g.wires[1].from, SocketRef::new("s1", "text"));
        assert_eq!(g.wires[1].to, SocketRef::new("s2", "input"));
        // illustration: chat feeds the image, the input also feeds the narration (fan-out)
        let g = &all[2].graph;
        assert_eq!(g.nodes[0].kind, NodeKind::InputText);
        assert_eq!(
            g.wires.iter().filter(|w| w.from.node == INPUT_ID).count(),
            2
        );
        let results: Vec<&str> = g.results().iter().map(|n| n.id.as_str()).collect();
        assert_eq!(results, vec!["s2", "s4"]);
        // layout: s1 and s3 in column 1, one below the other
        let pos = |id: &str| g.node(id).unwrap().pos;
        assert_eq!(pos("in").x, 0.0);
        assert_eq!(pos("s1").x, COLUMN_WIDTH);
        assert_eq!(pos("s3").x, COLUMN_WIDTH);
        assert_ne!(pos("s1").y, pos("s3").y);
        assert_eq!(pos("s4").x, 2.0 * COLUMN_WIDTH);
    }

    #[test]
    fn gate_keeps_skipping_steps_that_read_the_start() {
        let question = Question {
            id: "q".into(),
            instructions: "Czy to pilne?".into(),
            kind: decisions::QuestionKind::YesNo,
        };
        let p = Pipeline {
            id: Some(3),
            name: "x".into(),
            template: None,
            steps: vec![
                Step::new(StepMode::Chat),
                Step {
                    question: Some(question),
                    gate: Some(Gate {
                        answer: decisions::YES.into(),
                        min_percent: None,
                    }),
                    ..Step::new(StepMode::Decide)
                },
                Step::new(StepMode::Speak),
                Step {
                    from: Some(0),
                    ..Step::new(StepMode::Chat)
                },
                Step::new(StepMode::Speak),
            ],
        };
        let g = from_pipeline(&p);
        assert!(validate("x", &g).is_empty(), "{:?}", validate("x", &g));
        // s3 hangs below the gate; s4 reads the start and s5 hangs below s4
        assert!(g.node("s3").unwrap().params.after.is_empty());
        assert_eq!(g.node("s4").unwrap().params.after, vec!["s2"]);
        assert_eq!(g.node("s5").unwrap().params.after, vec!["s2"]);
        assert!(g.node("s1").unwrap().params.after.is_empty());
    }

    #[test]
    fn a_bad_source_leaves_the_input_unwired() {
        let p = Pipeline {
            id: None,
            name: "x".into(),
            template: None,
            steps: vec![Step {
                from: Some(1),
                ..Step::new(StepMode::Chat)
            }],
        };
        let g = from_pipeline(&p);
        assert!(g.wires.is_empty());
        let codes: Vec<String> = validate("x", &g).into_iter().map(|i| i.code).collect();
        assert_eq!(codes, vec!["missing_input"]);
    }
}
