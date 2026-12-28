//! IPC for the models of Ollama and LM Studio (ADR 0069). The other programs'
//! folders are only read; see `lokalsi_core::external`.

use std::path::Path;

use lokalsi_core::external::{self, Places, SyncReport};
use lokalsi_core::settings::AppSettings;
use tauri::{AppHandle, Manager, State};

use crate::AppState;
use crate::events::EXTERNAL_CHANGED;
use crate::models::CmdError;

type Res<T> = Result<T, CmdError>;

fn err(e: impl std::fmt::Display) -> CmdError {
    CmdError::new("error", e.to_string())
}

/// Looks at the other programs' folders again and tells the UI when the models
/// are different. Reads the disk: not for the main thread.
fn sync(state: &AppState) -> Res<SyncReport> {
    let places = Places::from_settings(&state.settings());
    let report = external::sync(&state.db, places.as_ref())
        .inspect_err(|e| tracing::warn!(error = %e, "cannot check the models of other programs"))
        .map_err(err)?;
    if report.changed {
        state.events.emit(EXTERNAL_CHANGED, ());
    }
    Ok(report)
}

/// Checks the folders in the background (start, changed settings) and gets the
/// chat engine ready when there is a model for it.
pub fn spawn_sync(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        if sync(&state).is_ok() && crate::chat::needs_chat_engine(&state) {
            crate::chat::ensure_chat_engine(&app);
        }
    });
}

/// New settings were saved: look again when they change where the models are.
pub fn on_settings(app: &AppHandle, old: &AppSettings, new: &AppSettings) {
    let relevant = |s: &AppSettings| {
        (
            s.external_models,
            s.ollama_models_dir.clone(),
            s.lmstudio_models_dir.clone(),
            s.onboarded,
        )
    };
    if relevant(old) != relevant(new) {
        spawn_sync(app);
    }
}

/// The other program may have removed or replaced a model since the last look.
/// Checks the folders again when `file` of an external model is gone; true when
/// it did, so the caller should look the model up again.
pub fn refresh_if_gone(state: &AppState, model_id: &str, file: &Path) -> bool {
    if !external::is_external(model_id) || file.is_file() {
        return false;
    }
    tracing::info!(model = %model_id, "the model's file is gone, checking the other programs again");
    sync(state).is_ok()
}

#[tauri::command]
pub async fn sync_external_models(app: AppHandle) -> Res<SyncReport> {
    tracing::debug!(command = "sync_external_models");
    tauri::async_runtime::spawn_blocking(move || sync(&app.state::<AppState>()))
        .await
        .map_err(err)?
}

/// Shows the models hidden with "Hide" again.
#[tauri::command]
pub fn show_external_models(state: State<'_, AppState>) -> Res<()> {
    tracing::debug!(command = "show_external_models");
    external::show_all(&state.db).map_err(err)
}
