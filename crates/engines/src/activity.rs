//! What the models are doing now, for the Serwer view (ADR 0058, 0072): every
//! request that reaches a `llama-server` slot – through the local server, from a
//! paired phone or from the chat on this computer – is tracked from its place in
//! the queue to its end. Only counts are kept, never the question or the answer.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use lokalsi_core::jobs::JobStatus;
use serde::Serialize;

/// Which `llama-server` slot a request goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Slot {
    Chat,
    Decision,
    /// Not served by `llama-server`: listed by `/v1/models`, used by the media endpoints.
    Image,
    Stt,
    Tts,
    Music,
}

/// What a request is doing now (ADR 0058).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// Waiting for its turn, the engine or the model to load.
    Waiting,
    /// The model reads the prompt.
    Prompt,
    /// The model writes; `tokens` counts up.
    Generating,
}

/// Who a request is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// A program, by the name of its key.
    Key(String),
    /// A paired phone, by the name shown on the list of phones.
    Phone(Option<String>),
    /// The chat on this computer.
    Desktop,
}

/// A request being answered.
#[derive(Debug, Clone)]
pub struct Live {
    pub slot: Slot,
    pub source: Source,
    /// The model it asked for; `None` = the default one.
    pub model: Option<String>,
    pub phase: Phase,
    pub tokens: u64,
    pub first_token: Option<Instant>,
    /// Speed reported by the engine at the end (`timings.predicted_per_second`).
    pub engine_tps: Option<f64>,
}

impl Live {
    pub fn new(slot: Slot, source: Source, model: Option<String>) -> Self {
        Live {
            slot,
            source,
            model,
            phase: Phase::Waiting,
            tokens: 0,
            first_token: None,
            engine_tps: None,
        }
    }

    pub fn tokens_per_second(&self) -> Option<f64> {
        if let Some(tps) = self.engine_tps {
            return Some(tps);
        }
        let secs = self.first_token?.elapsed().as_secs_f64();
        // The first token starts the clock: count the ones written after it.
        (secs >= 0.25 && self.tokens > 1).then(|| (self.tokens - 1) as f64 / secs)
    }
}

/// The last finished answer of a slot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LastRun {
    pub tokens: u64,
    pub tps: Option<f64>,
}

/// Requests in flight (by id, oldest first) and the last answer of each slot.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub live: HashMap<u64, Live>,
    pub last: HashMap<Slot, LastRun>,
}

#[derive(Default)]
struct State {
    next: u64,
    now: Snapshot,
}

/// Shared by the local server, the phone gateway and the chat.
#[derive(Default)]
pub struct Activity(Mutex<State>);

impl Activity {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Starts tracking a request; dropping the guard ends it.
    pub fn track(self: &Arc<Self>, slot: Slot, source: Source, model: Option<String>) -> Tracked {
        let mut a = self.lock();
        a.next += 1;
        let id = a.next;
        a.now.live.insert(id, Live::new(slot, source, model));
        Tracked {
            activity: Arc::clone(self),
            id,
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        self.lock().now.clone()
    }
}

/// A tracked request; dropping it records its last answer and forgets it, so a
/// request that failed, was stopped or lost its client never stays "working".
pub struct Tracked {
    activity: Arc<Activity>,
    id: u64,
}

impl Tracked {
    fn update(&self, f: impl FnOnce(&mut Live)) {
        if let Some(l) = self.activity.lock().now.live.get_mut(&self.id) {
            f(l);
        }
    }

    /// The model reads the prompt.
    pub fn prompt(&self) {
        self.update(|l| l.phase = Phase::Prompt);
    }

    /// The steps of a request that runs in the app: once it runs, the model reads.
    pub fn status(&self, status: JobStatus) {
        if status == JobStatus::Running {
            self.prompt();
        }
    }

    /// Tokens written so far: `add` more, or `total` when known exactly.
    pub fn tokens(&self, add: u64, total: Option<u64>, tps: Option<f64>) {
        self.update(|l| {
            let n = total.unwrap_or(l.tokens + add);
            if n > 0 && l.first_token.is_none() {
                l.first_token = Some(Instant::now());
            }
            if n > 0 {
                l.phase = Phase::Generating;
            }
            l.tokens = n.max(l.tokens);
            l.engine_tps = tps.or(l.engine_tps);
        });
    }
}

impl Drop for Tracked {
    fn drop(&mut self) {
        let mut a = self.activity.lock();
        if let Some(l) = a.now.live.remove(&self.id)
            && l.tokens > 0
        {
            let tps = l.tokens_per_second();
            a.now.last.insert(
                l.slot,
                LastRun {
                    tokens: l.tokens,
                    tps,
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_followed_from_the_queue_to_its_end() {
        let a = Arc::new(Activity::default());
        let phone = a.track(Slot::Chat, Source::Phone(Some("Pixel".into())), None);
        let program = a.track(Slot::Chat, Source::Key("curl".into()), None);
        let phase = |id: u64| a.snapshot().live[&id].phase;

        phone.status(JobStatus::Preparing);
        phone.status(JobStatus::LoadingModel);
        assert_eq!(phase(1), Phase::Waiting);
        phone.status(JobStatus::Running);
        assert_eq!((phase(1), phase(2)), (Phase::Prompt, Phase::Waiting));
        phone.tokens(1, None, None);
        phone.tokens(1, None, None);
        assert_eq!(phase(1), Phase::Generating);
        assert_eq!(a.snapshot().live[&1].tokens, 2);

        // One request ends; the other one stays, and the answer is remembered.
        drop(phone);
        let now = a.snapshot();
        assert_eq!(now.live.len(), 1);
        assert_eq!(now.last[&Slot::Chat].tokens, 2);
        // One that wrote nothing leaves the last answer alone.
        drop(program);
        let now = a.snapshot();
        assert!(now.live.is_empty());
        assert_eq!(now.last[&Slot::Chat].tokens, 2);
    }
}
