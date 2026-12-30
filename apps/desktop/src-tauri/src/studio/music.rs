//! Workshop mode "Muzyka" (ADR 0022): a song from a style description and
//! lyrics with ACE-Step 1.5. A thin IPC layer over `MediaService`.

use std::collections::BTreeMap;
use std::sync::Arc;

use lokalsi_core::catalog::Modality;
use lokalsi_core::jobs::Job;
use lokalsi_engines_media::media::MusicRequest;
use serde::Deserialize;
use tauri::State;

use super::StudioAccess;
use crate::AppState;
use crate::models::CmdError;

type Res<T> = Result<T, CmdError>;

/// Longest style description and lyrics accepted (the worker refuses more).
const MAX_CAPTION_CHARS: usize = 2_000;
const MAX_LYRICS_CHARS: usize = 10_000;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MusicForm {
    caption: String,
    lyrics: String,
    /// Language of the lyrics (`pl`, `en`, …); `None` = Polish.
    language: Option<String>,
    /// Song length in seconds (10–600); `None` = the model decides.
    duration: Option<f32>,
    seed: Option<u32>,
    model_id: Option<String>,
    variant_id: Option<String>,
}

#[tauri::command]
pub fn compose_music(form: MusicForm, state: State<'_, AppState>) -> Res<Job> {
    let caption = form.caption.trim().to_owned();
    let lyrics = form.lyrics.trim().to_owned();
    tracing::debug!(command = "compose_music", caption_chars = caption.chars().count(), lyrics_chars = lyrics.chars().count(), model = ?form.model_id);
    if caption.is_empty() && lyrics.is_empty() {
        return Err(CmdError::new("empty", "empty description"));
    }
    if caption.chars().count() > MAX_CAPTION_CHARS {
        return Err(CmdError::new(
            "text_too_long",
            MAX_CAPTION_CHARS.to_string(),
        ));
    }
    if lyrics.chars().count() > MAX_LYRICS_CHARS {
        return Err(CmdError::new("text_too_long", MAX_LYRICS_CHARS.to_string()));
    }
    let (model, variant, files) = crate::resolve::resolve(
        &state,
        Modality::Music,
        form.model_id.clone().zip(form.variant_id.clone()),
    )?;
    let mut params = BTreeMap::new();
    if let Some(d) = form.duration.filter(|d| d.is_finite() && *d > 0.0) {
        params.insert("duration".to_owned(), d.clamp(10.0, 600.0));
    }
    if let Some(s) = form.seed {
        // Settings travel as f32: keep the seed exact (below 2^24).
        params.insert("seed".to_owned(), (s % (1 << 24)) as f32);
    }
    let req = MusicRequest {
        model_id: model.id.clone(),
        variant_id: variant.id.clone(),
        model_name: format!("{} {}", model.name, variant.label),
        license: model.license.name.clone(),
        engine: model.engine.clone(),
        files,
        memory_estimate_mb: variant.memory_estimate_mb,
        caption,
        lyrics,
        language: form.language.unwrap_or_else(|| "pl".into()),
        params,
    };
    let service = Arc::clone(&state.studio().media);
    let job = service
        .create_music(&req)
        .map_err(|e| CmdError::new("error", e.to_string()))?;
    let id = job.id;
    tauri::async_runtime::spawn(async move { service.run_music(id, req).await });
    Ok(job)
}
