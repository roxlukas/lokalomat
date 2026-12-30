//! The app's side: starts the player, waits for its window to close, stops it.

use std::io;
use std::process::Stdio;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use tokio::io::AsyncWriteExt as _;
use tokio::process::Command;
use tokio::sync::oneshot;

use crate::Document;

/// How long a player may take to close by itself before it is killed.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug)]
pub enum LaunchError {
    Start(io::Error),
    /// The player ended with an error, e.g. no webview on this computer.
    Failed(Option<i32>),
}

impl std::fmt::Display for LaunchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Start(e) => write!(f, "cannot start the artifact player: {e}"),
            Self::Failed(code) => write!(f, "the artifact player failed (exit code {code:?})"),
        }
    }
}

impl std::error::Error for LaunchError {}

/// At most one player at a time: a new one replaces the old one.
#[derive(Default)]
pub struct Launcher {
    current: Mutex<Option<oneshot::Sender<()>>>,
}

impl Launcher {
    fn current(&self) -> MutexGuard<'_, Option<oneshot::Sender<()>>> {
        self.current.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Runs the document in the player process `command` and returns once it has closed.
    pub async fn run(&self, mut command: Command, document: &Document) -> Result<(), LaunchError> {
        let (stop, mut stopped) = oneshot::channel();
        // Dropping the previous sender stops the previous player.
        drop(self.current().replace(stop));

        let mut line = serde_json::to_vec(document).map_err(|e| LaunchError::Start(e.into()))?;
        line.push(b'\n');
        // These override what the player asks WebView2 for: its folder and its arguments.
        for (name, _) in std::env::vars_os() {
            if name
                .to_string_lossy()
                .to_uppercase()
                .starts_with("WEBVIEW2_")
            {
                command.env_remove(name);
            }
        }
        let mut child = command
            .stdin(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(LaunchError::Start)?;
        tracing::info!(
            pid = child.id(),
            bytes = line.len(),
            "artifact player started"
        );
        // Kept open while the player runs; closing it asks the player to quit.
        let mut input = child.stdin.take();
        let send = async {
            match input.as_mut() {
                Some(pipe) => pipe.write_all(&line).await,
                None => Ok(()),
            }
        };
        if let Err(e) = send.await {
            tracing::warn!(error = %e, "artifact player did not take the document");
        }

        let status = tokio::select! {
            status = child.wait() => status.map_err(LaunchError::Start)?,
            _ = &mut stopped => {
                drop(input.take());
                if tokio::time::timeout(CLOSE_TIMEOUT, child.wait()).await.is_err() {
                    tracing::warn!("artifact player did not close, killing it");
                    child.kill().await.map_err(LaunchError::Start)?;
                }
                tracing::info!("artifact player stopped");
                return Ok(());
            }
        };
        if status.success() {
            tracing::info!("artifact player closed");
            Ok(())
        } else {
            tracing::warn!(code = status.code(), "artifact player failed");
            Err(LaunchError::Failed(status.code()))
        }
    }

    /// Closes the running player, if any.
    pub fn stop(&self) {
        drop(self.current().take());
    }
}
