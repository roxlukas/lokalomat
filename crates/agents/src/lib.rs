//! Third-party agents (PRD §15 point 11, ADR 0026): the catalogue, separate
//! profiles that point each agent at the local server (ADR 0025), installation
//! (official binaries or npm with a private Node.js) and launching in a
//! terminal window.
//!
//! * [`catalog`] – `catalog/agents.json`,
//! * [`profile`] – per-agent settings in the agent's own folder inside the
//!   Lokalomat data folder; the user's own agent setup stays untouched,
//! * [`launch`] – a start script per agent and the terminal that runs it,
//! * [`service`] – install / uninstall / status / start.

pub mod catalog;
pub mod launch;
pub mod profile;
pub mod service;

pub use catalog::{AgentManifest, Catalog, Install, LaunchKind};
