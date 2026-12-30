//! Runs one HTML artifact with its scripts, sealed off from the app (ADR 0073).
//!
//! The code of an artifact comes from a model and counts as hostile. The app therefore
//! never runs it in its own webview: it starts itself again as a *player* ([`PLAYER_ARG`]),
//! a process with one window and one bare webview without IPC, storage or network.
//! A script that hangs hangs only there; closing the window or [`Launcher::stop`] ends it.

mod launcher;
mod player;

pub use launcher::{LaunchError, Launcher};
pub use player::{CSP, play, play_observed, player_dir};

use serde::{Deserialize, Serialize};

/// First argument of a player process; the second is the folder for the webview's files.
pub const PLAYER_ARG: &str = "--artifact-player";

/// What the app sends to the player: one line of JSON on its standard input. The input
/// then stays open; its end tells the player to quit (also when the app crashed).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Document {
    /// Text of the window's title bar.
    pub title: String,
    pub html: String,
}
