//! IPC for automations as node graphs (ADR 0057). Logic lives in
//! `lokalsi_automations` (graph, validation, storage) and
//! `lokalsi_engines_media::automation` (runs).

use std::collections::BTreeMap;

use lokalsi_automations::{
    Automation, AutomationRun, AutomationRuns, Automations, InputValue, MAX_NODES, templates,
    validate,
};
use lokalsi_core::settings::Language;
use tauri::State;

use super::StudioAccess;
use crate::AppState;
use crate::models::CmdError;

type Res<T> = Result<T, CmdError>;

fn err(e: impl std::fmt::Display) -> CmdError {
    CmdError::new("error", e.to_string())
}

/// Built-in templates as graphs, with prompts in the UI language.
#[tauri::command]
pub fn automation_templates(state: State<'_, AppState>) -> Vec<Automation> {
    tracing::trace!(command = "automation_templates");
    let lang = match state.settings().language {
        Language::En => "en",
        _ => "pl",
    };
    templates(lang)
}

#[tauri::command]
pub fn list_automations(state: State<'_, AppState>) -> Res<Vec<Automation>> {
    tracing::trace!(command = "list_automations");
    Automations::new(&state.db).list().map_err(err)
}

/// Saves an automation even with problems in it (work in progress), but not
/// without a name or with more nodes than allowed.
#[tauri::command]
pub fn save_automation(automation: Automation, state: State<'_, AppState>) -> Res<Automation> {
    tracing::debug!(
        command = "save_automation",
        id = ?automation.id,
        nodes = automation.graph.nodes.len(),
        wires = automation.graph.wires.len()
    );
    if automation.graph.nodes.len() > MAX_NODES {
        return Err(CmdError::new("pipeline_invalid", "too_many_nodes"));
    }
    if let Some(issue) = validate(&automation.name, &automation.graph)
        .into_iter()
        .find(|i| i.code == "no_name")
    {
        return Err(CmdError::new("pipeline_invalid", issue.code));
    }
    Automations::new(&state.db).save(&automation).map_err(err)
}

#[tauri::command]
pub fn delete_automation(id: i64, state: State<'_, AppState>) -> Res<bool> {
    tracing::debug!(command = "delete_automation", id);
    Automations::new(&state.db).delete(id).map_err(err)
}

/// Validates and starts a run; progress arrives as `automations://run` events.
#[tauri::command]
pub async fn run_automation(
    automation: Automation,
    inputs: BTreeMap<String, InputValue>,
    state: State<'_, AppState>,
) -> Res<AutomationRun> {
    tracing::debug!(command = "run_automation", id = ?automation.id, template = ?automation.template, inputs = inputs.len());
    Ok(state.studio().automations.start(&automation, inputs)?)
}

#[tauri::command]
pub fn cancel_automation_run(id: i64, state: State<'_, AppState>) -> bool {
    tracing::debug!(command = "cancel_automation_run", id);
    state.studio().automations.cancel(id)
}

#[tauri::command]
pub fn list_automation_runs(
    limit: Option<u32>,
    state: State<'_, AppState>,
) -> Res<Vec<AutomationRun>> {
    tracing::trace!(command = "list_automation_runs");
    AutomationRuns::new(&state.db)
        .list(limit.unwrap_or(20))
        .map_err(err)
}

/// Removes a run from the history; its results stay in the Gallery.
#[tauri::command]
pub fn delete_automation_run(id: i64, state: State<'_, AppState>) -> Res<bool> {
    tracing::debug!(command = "delete_automation_run", id);
    state.studio().automations.cancel(id);
    AutomationRuns::new(&state.db).delete(id).map_err(err)
}
