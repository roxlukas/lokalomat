//! "Uruchom" on an artifact with scripts (ADR 0073): the page runs in a player process
//! of its own, never in the app's webview.

use lokalsi_artifact_player::{Document, Launcher, PLAYER_ARG};
use tauri::State;

use crate::AppState;
use crate::models::CmdError;

/// The longest page that runs; artifacts from the model are at most 200 000 characters.
const MAX_BYTES: usize = 4 * 1024 * 1024;

/// Runs the page and returns once the player has closed. One player at a time.
#[tauri::command]
pub async fn run_artifact(
    title: String,
    html: String,
    launcher: State<'_, Launcher>,
    state: State<'_, AppState>,
) -> Result<(), CmdError> {
    let failed = |e: String| CmdError::new("artifact_run_failed", e);
    if html.len() > MAX_BYTES {
        return Err(failed("page too large".into()));
    }
    let exe = std::env::current_exe().map_err(|e| failed(e.to_string()))?;
    let mut command = tokio::process::Command::new(exe);
    // Its own webview folder: nothing is shared with the app's webview.
    command
        .arg(PLAYER_ARG)
        .arg(state.home.join("artifact-player"));
    launcher
        .run(command, &Document { title, html })
        .await
        .map_err(|e| failed(e.to_string()))
}

#[tauri::command]
pub fn stop_artifact(launcher: State<'_, Launcher>) {
    launcher.stop();
}
