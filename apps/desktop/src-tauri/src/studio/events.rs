//! Events of these parts, forwarded to the UI through the shell's emitter.

use std::sync::Arc;

use crate::events::TauriEvents;

pub const MCP_CHANGED: &str = "mcp://changed";
pub const AUTOMATION_RUN: &str = "automations://run";
pub const AGENTS_CHANGED: &str = "agents://changed";
pub const MCP_CONSENT: &str = "mcp://consent";
pub const MCP_CONSENT_CLOSED: &str = "mcp://consent-closed";

/// The shell's emitter, seen by these services.
pub struct StudioEvents(pub Arc<TauriEvents>);

impl lokalsi_mcp::manager::McpEvents for StudioEvents {
    fn server_changed(&self, status: &lokalsi_mcp::manager::ServerStatus) {
        self.0.emit(MCP_CHANGED, status.clone());
    }
}

impl lokalsi_engines_media::automation::AutomationEvents for StudioEvents {
    fn run_updated(&self, run: &lokalsi_automations::AutomationRun) {
        self.0.emit(AUTOMATION_RUN, run.clone());
    }
}

impl lokalsi_agents::service::AgentEvents for StudioEvents {
    fn agent_changed(&self, status: &lokalsi_agents::service::AgentStatus) {
        self.0.emit(AGENTS_CHANGED, status.clone());
    }
}
