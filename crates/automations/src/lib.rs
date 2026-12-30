//! Automations as node graphs (ADR 0057): every operation is a node with
//! typed input sockets and one output; wires connect an output to inputs and
//! form a DAG. This crate holds the format, the node catalogue, validation,
//! the conversion of saved linear pipelines and their tables. Running a
//! graph lives in `lokalsi_engines_media::automation`.

pub mod convert;
pub mod graph;
pub mod store;

pub use convert::{from_pipeline, layout, templates};
pub use graph::*;
pub use store::{
    Automation, AutomationRun, AutomationRuns, Automations, InputValue, NodeOutput, NodeRun,
    migrate,
};
