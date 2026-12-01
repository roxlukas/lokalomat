//! Default parameters of a chat model, set in the Inspector (ADR 0036, 0044).
//!
//! One row per model variant in `model_settings`; a missing row or a `None`
//! field means "Auto": the engine's or model's own default. Requests that
//! bring their own values (the local OpenAI-compatible server) keep them.
//!
//! Three kinds of values (ADR 0044):
//! - sampling (temperature … max_tokens) fill every chat and completion;
//! - conversation values (system prompt, stop strings, reasoning budget,
//!   structured output, context overflow) apply to the desktop chat only;
//! - load values (GPU layers, CPU threads, draft model) become `llama-server`
//!   arguments, so changing them reloads the model.
//!
//! Named sets of these values are presets (`param_presets`).

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::db::{Db, DbError, now_secs};

/// Highest temperature the Inspector offers.
pub const TEMPERATURE_MAX: f32 = 2.0;
/// Highest top-k the Inspector offers (0 turns top-k off).
pub const TOP_K_MAX: u32 = 200;
/// `gpu_layers` meaning "every layer on the GPU" (llama.cpp caps `-ngl` at the model's count).
pub const GPU_LAYERS_ALL: u32 = 999;
/// Highest repeat penalty the Inspector offers (1.0 = off).
pub const REPEAT_PENALTY_MAX: f32 = 2.0;
/// Presence penalty range is `-PRESENCE_PENALTY_MAX..=PRESENCE_PENALTY_MAX` (0 = off).
pub const PRESENCE_PENALTY_MAX: f32 = 2.0;
/// Longest answer limit accepted (tokens).
pub const MAX_TOKENS_MAX: u32 = 1_048_576;
/// Longest reasoning budget accepted (tokens).
pub const REASONING_BUDGET_MAX: u32 = 1_048_576;
/// Most CPU threads accepted for `-t`.
pub const CPU_THREADS_MAX: u32 = 512;
/// Longest system prompt accepted (characters).
pub const SYSTEM_PROMPT_MAX: usize = 100_000;
/// Most stop strings and their longest length (characters).
pub const STOP_MAX: usize = 16;
pub const STOP_LEN_MAX: usize = 200;
/// Largest JSON schema for structured output (characters of its JSON text).
pub const JSON_SCHEMA_MAX: usize = 64 * 1024;
/// Most tokens a draft model may propose at once.
pub const DRAFT_TOKENS_MAX: u32 = 64;
/// Longest preset name (characters).
pub const PRESET_NAME_MAX: usize = 80;

/// What the chat does when the conversation no longer fits the context window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextOverflow {
    /// Stop with "context full" (Auto does the same).
    StopAtLimit,
    /// Keep the system prompt and the first message, drop the oldest after it.
    TruncateMiddle,
    /// Keep the system prompt, drop the oldest messages.
    RollingWindow,
}

/// A draft model for speculative decoding: another installed variant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftRef {
    pub model_id: String,
    pub variant_id: String,
}

/// Defaults of one model variant; `None` (or empty) = Auto.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelParams {
    /// Preset these values were taken from (the UI shows it as selected).
    pub preset_id: Option<i64>,

    // --- sampling: every chat and completion ---
    pub temperature: Option<f32>,
    pub top_p: Option<f32>,
    pub top_k: Option<u32>,
    pub min_p: Option<f32>,
    pub repeat_penalty: Option<f32>,
    pub presence_penalty: Option<f32>,
    /// Limit of the answer's length in tokens.
    pub max_tokens: Option<u32>,

    // --- conversation: desktop chat only ---
    pub system_prompt: Option<String>,
    /// Tokens the model may spend thinking; `None` = unrestricted.
    pub reasoning_budget: Option<u32>,
    pub stop: Vec<String>,
    /// JSON schema the answer must follow (structured output).
    pub json_schema: Option<serde_json::Value>,
    pub context_overflow: Option<ContextOverflow>,

    // --- load: `llama-server` arguments, a change reloads the model ---
    /// Layers on the GPU (`-ngl`, Expert only): 0 = processor only,
    /// [`GPU_LAYERS_ALL`] = all; `None` = the engine decides.
    pub gpu_layers: Option<u32>,
    /// `-t`: CPU threads for generation.
    pub cpu_threads: Option<u32>,
    /// Draft model for speculative decoding (`-md`).
    pub draft: Option<DraftRef>,
    /// `--spec-draft-p-min`: lowest probability of a drafted token.
    pub draft_p_min: Option<f32>,
    /// `--spec-draft-n-min` / `--spec-draft-n-max`.
    pub draft_min: Option<u32>,
    pub draft_max: Option<u32>,
    /// Show how many drafted tokens were accepted under each answer.
    pub show_draft: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum ModelParamsError {
    #[error("{0} is out of range")]
    OutOfRange(&'static str),
    #[error("the preset name is empty or already used")]
    PresetName,
    #[error("preset not found")]
    PresetMissing,
    #[error(transparent)]
    Db(#[from] DbError),
}

impl From<rusqlite::Error> for ModelParamsError {
    fn from(e: rusqlite::Error) -> Self {
        ModelParamsError::Db(DbError::Sql(e))
    }
}

/// Load arguments of a model, compared to decide whether a reload is needed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LoadParams {
    pub gpu_layers: Option<u32>,
    pub cpu_threads: Option<u32>,
    pub draft: Option<DraftRef>,
    pub draft_p_min: Option<f32>,
    pub draft_min: Option<u32>,
    pub draft_max: Option<u32>,
}

impl ModelParams {
    /// Every field is Auto.
    pub fn is_auto(&self) -> bool {
        *self == ModelParams::default()
    }

    /// The values that become `llama-server` arguments.
    pub fn load(&self) -> LoadParams {
        LoadParams {
            gpu_layers: self.gpu_layers,
            cpu_threads: self.cpu_threads,
            draft: self.draft.clone(),
            draft_p_min: self.draft_p_min,
            draft_min: self.draft_min,
            draft_max: self.draft_max,
        }
    }

    /// System prompt with surrounding whitespace removed; `None` when empty.
    pub fn system_prompt(&self) -> Option<&str> {
        self.system_prompt
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    pub fn validate(&self) -> Result<(), ModelParamsError> {
        let within = |v: Option<f32>, min: f32, max: f32| {
            v.is_none_or(|v| v.is_finite() && (min..=max).contains(&v))
        };
        let checks: [(bool, &'static str); 17] = [
            (
                within(self.temperature, 0.0, TEMPERATURE_MAX),
                "temperature",
            ),
            (within(self.top_p, 0.0, 1.0), "top_p"),
            (self.top_k.is_none_or(|k| k <= TOP_K_MAX), "top_k"),
            (within(self.min_p, 0.0, 1.0), "min_p"),
            (
                within(self.repeat_penalty, 0.0, REPEAT_PENALTY_MAX),
                "repeat_penalty",
            ),
            (
                within(
                    self.presence_penalty,
                    -PRESENCE_PENALTY_MAX,
                    PRESENCE_PENALTY_MAX,
                ),
                "presence_penalty",
            ),
            (
                self.max_tokens
                    .is_none_or(|n| (1..=MAX_TOKENS_MAX).contains(&n)),
                "max_tokens",
            ),
            (
                self.system_prompt
                    .as_ref()
                    .is_none_or(|s| s.chars().count() <= SYSTEM_PROMPT_MAX),
                "system_prompt",
            ),
            (
                self.reasoning_budget
                    .is_none_or(|n| n <= REASONING_BUDGET_MAX),
                "reasoning_budget",
            ),
            (
                self.stop.len() <= STOP_MAX
                    && self
                        .stop
                        .iter()
                        .all(|s| !s.is_empty() && s.chars().count() <= STOP_LEN_MAX),
                "stop",
            ),
            (
                self.json_schema
                    .as_ref()
                    .is_none_or(|s| s.is_object() && s.to_string().len() <= JSON_SCHEMA_MAX),
                "json_schema",
            ),
            (
                self.gpu_layers.is_none_or(|n| n <= GPU_LAYERS_ALL),
                "gpu_layers",
            ),
            (
                self.cpu_threads
                    .is_none_or(|n| (1..=CPU_THREADS_MAX).contains(&n)),
                "cpu_threads",
            ),
            (within(self.draft_p_min, 0.0, 1.0), "draft_p_min"),
            (
                self.draft_min.is_none_or(|n| n <= DRAFT_TOKENS_MAX),
                "draft_min",
            ),
            (
                self.draft_max
                    .is_none_or(|n| (1..=DRAFT_TOKENS_MAX).contains(&n)),
                "draft_max",
            ),
            (
                match (self.draft_min, self.draft_max) {
                    (Some(min), Some(max)) => min <= max,
                    _ => true,
                },
                "draft_min",
            ),
        ];
        match checks.iter().find(|(ok, _)| !ok) {
            Some((_, name)) => Err(ModelParamsError::OutOfRange(name)),
            None => Ok(()),
        }
    }
}

/// A named set of parameters (ADR 0044); shared by every model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub id: i64,
    pub name: String,
    pub params: ModelParams,
}

pub struct ModelSettings<'a> {
    db: &'a Db,
}

impl<'a> ModelSettings<'a> {
    pub fn new(db: &'a Db) -> Self {
        ModelSettings { db }
    }

    /// Saved defaults of a variant; Auto when nothing is saved. A row that
    /// cannot be read is treated as Auto (and logged), never as an error.
    pub fn get(&self, model_id: &str, variant_id: &str) -> Result<ModelParams, DbError> {
        let json: Option<String> = self
            .db
            .conn()
            .query_row(
                "SELECT params FROM model_settings WHERE model_id = ?1 AND variant_id = ?2",
                params![model_id, variant_id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(match json {
            Some(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
                tracing::warn!(model_id, variant_id, error = %e, "stored model parameters are invalid, using Auto");
                ModelParams::default()
            }),
            None => ModelParams::default(),
        })
    }

    /// Saves the defaults of a variant; all Auto removes the row.
    pub fn set(
        &self,
        model_id: &str,
        variant_id: &str,
        values: &ModelParams,
    ) -> Result<(), ModelParamsError> {
        values.validate()?;
        let conn = self.db.conn();
        if values.is_auto() {
            conn.execute(
                "DELETE FROM model_settings WHERE model_id = ?1 AND variant_id = ?2",
                params![model_id, variant_id],
            )?;
        } else {
            let json = serde_json::to_string(values).map_err(DbError::Json)?;
            conn.execute(
                "INSERT INTO model_settings (model_id, variant_id, params, updated_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(model_id, variant_id) DO UPDATE SET params = excluded.params, updated_at = excluded.updated_at",
                params![model_id, variant_id, json, now_secs()],
            )?;
        }
        // Contents (system prompt, schema) are not logged, only which fields are set.
        tracing::info!(
            model_id,
            variant_id,
            preset = ?values.preset_id,
            temperature = ?values.temperature,
            top_p = ?values.top_p,
            top_k = ?values.top_k,
            min_p = ?values.min_p,
            max_tokens = ?values.max_tokens,
            system_prompt = values.system_prompt().is_some(),
            json_schema = values.json_schema.is_some(),
            stop = values.stop.len(),
            gpu_layers = ?values.gpu_layers,
            cpu_threads = ?values.cpu_threads,
            draft = ?values.draft,
            "model parameters saved"
        );
        Ok(())
    }

    // --- presets ------------------------------------------------------------

    pub fn presets(&self) -> Result<Vec<Preset>, DbError> {
        let conn = self.db.conn();
        let mut stmt = conn
            .prepare("SELECT id, name, params FROM param_presets ORDER BY name COLLATE NOCASE")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, name, json) = row?;
            let params = serde_json::from_str(&json).unwrap_or_else(|e| {
                tracing::warn!(id, error = %e, "stored preset is invalid, using Auto");
                ModelParams::default()
            });
            out.push(Preset { id, name, params });
        }
        Ok(out)
    }

    /// Saves `values` as a new preset named `name` (its own `preset_id` is not stored).
    pub fn create_preset(
        &self,
        name: &str,
        values: &ModelParams,
    ) -> Result<Preset, ModelParamsError> {
        let name = preset_name(name)?;
        let values = ModelParams {
            preset_id: None,
            ..values.clone()
        };
        values.validate()?;
        let json = serde_json::to_string(&values).map_err(DbError::Json)?;
        let conn = self.db.conn();
        let now = now_secs();
        conn.execute(
            "INSERT INTO param_presets (name, params, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)",
            params![name, json, now],
        )
        .map_err(|e| match e {
            rusqlite::Error::SqliteFailure(f, _)
                if f.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                ModelParamsError::PresetName
            }
            other => other.into(),
        })?;
        let id = conn.last_insert_rowid();
        tracing::info!(id, "preset created");
        Ok(Preset {
            id,
            name,
            params: values,
        })
    }

    /// Replaces the values of preset `id`.
    pub fn update_preset(&self, id: i64, values: &ModelParams) -> Result<(), ModelParamsError> {
        let values = ModelParams {
            preset_id: None,
            ..values.clone()
        };
        values.validate()?;
        let json = serde_json::to_string(&values).map_err(DbError::Json)?;
        let n = self.db.conn().execute(
            "UPDATE param_presets SET params = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, json, now_secs()],
        )?;
        if n == 0 {
            return Err(ModelParamsError::PresetMissing);
        }
        tracing::info!(id, "preset updated");
        Ok(())
    }

    pub fn rename_preset(&self, id: i64, name: &str) -> Result<(), ModelParamsError> {
        let name = preset_name(name)?;
        let n = self
            .db
            .conn()
            .execute(
                "UPDATE param_presets SET name = ?2, updated_at = ?3 WHERE id = ?1",
                params![id, name, now_secs()],
            )
            .map_err(|e| match e {
                rusqlite::Error::SqliteFailure(f, _)
                    if f.code == rusqlite::ErrorCode::ConstraintViolation =>
                {
                    ModelParamsError::PresetName
                }
                other => other.into(),
            })?;
        if n == 0 {
            return Err(ModelParamsError::PresetMissing);
        }
        tracing::info!(id, "preset renamed");
        Ok(())
    }

    pub fn delete_preset(&self, id: i64) -> Result<(), DbError> {
        self.db
            .conn()
            .execute("DELETE FROM param_presets WHERE id = ?1", params![id])?;
        tracing::info!(id, "preset deleted");
        Ok(())
    }
}

fn preset_name(name: &str) -> Result<String, ModelParamsError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > PRESET_NAME_MAX {
        return Err(ModelParamsError::PresetName);
    }
    Ok(name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Db {
        Db::open_in_memory().unwrap()
    }

    #[test]
    fn missing_row_is_auto() {
        let db = db();
        let p = ModelSettings::new(&db).get("m", "v").unwrap();
        assert!(p.is_auto());
    }

    #[test]
    fn old_rows_still_read() {
        let db = db();
        db.conn()
            .execute(
                "INSERT INTO model_settings (model_id, variant_id, params, updated_at)
                 VALUES ('m', 'v', '{\"temperature\":0.2,\"top_p\":null,\"top_k\":40,\"gpu_layers\":0}', 0)",
                [],
            )
            .unwrap();
        let p = ModelSettings::new(&db).get("m", "v").unwrap();
        assert_eq!(p.temperature, Some(0.2));
        assert_eq!(p.top_k, Some(40));
        assert_eq!(p.gpu_layers, Some(0));
        assert!(p.stop.is_empty());
        assert_eq!(p.system_prompt, None);
    }

    #[test]
    fn set_get_and_back_to_auto() {
        let db = db();
        let store = ModelSettings::new(&db);
        let p = ModelParams {
            temperature: Some(0.2),
            top_k: Some(40),
            gpu_layers: Some(0),
            system_prompt: Some("Mów krótko.".into()),
            stop: vec!["###".into()],
            json_schema: Some(serde_json::json!({ "type": "object" })),
            context_overflow: Some(ContextOverflow::RollingWindow),
            draft: Some(DraftRef {
                model_id: "small".into(),
                variant_id: "q4".into(),
            }),
            draft_max: Some(16),
            ..Default::default()
        };
        store.set("m", "v", &p).unwrap();
        assert_eq!(store.get("m", "v").unwrap(), p);
        assert!(store.get("m", "other").unwrap().is_auto(), "per variant");
        store.set("m", "v", &ModelParams::default()).unwrap();
        assert!(store.get("m", "v").unwrap().is_auto());
        let rows: i64 = db
            .conn()
            .query_row("SELECT COUNT(*) FROM model_settings", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 0, "all Auto removes the row");
    }

    #[test]
    fn out_of_range_is_rejected() {
        let db = db();
        let store = ModelSettings::new(&db);
        for bad in [
            ModelParams {
                temperature: Some(2.5),
                ..Default::default()
            },
            ModelParams {
                temperature: Some(f32::NAN),
                ..Default::default()
            },
            ModelParams {
                top_p: Some(-0.1),
                ..Default::default()
            },
            ModelParams {
                top_k: Some(TOP_K_MAX + 1),
                ..Default::default()
            },
            ModelParams {
                gpu_layers: Some(GPU_LAYERS_ALL + 1),
                ..Default::default()
            },
            ModelParams {
                presence_penalty: Some(-2.5),
                ..Default::default()
            },
            ModelParams {
                max_tokens: Some(0),
                ..Default::default()
            },
            ModelParams {
                cpu_threads: Some(0),
                ..Default::default()
            },
            ModelParams {
                stop: vec![String::new()],
                ..Default::default()
            },
            ModelParams {
                json_schema: Some(serde_json::json!("not an object")),
                ..Default::default()
            },
            ModelParams {
                draft_min: Some(8),
                draft_max: Some(4),
                ..Default::default()
            },
        ] {
            assert!(
                matches!(
                    store.set("m", "v", &bad),
                    Err(ModelParamsError::OutOfRange(_))
                ),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn corrupt_row_reads_as_auto() {
        let db = db();
        db.conn()
            .execute(
                "INSERT INTO model_settings (model_id, variant_id, params, updated_at) VALUES ('m', 'v', '{oops', 0)",
                [],
            )
            .unwrap();
        assert!(ModelSettings::new(&db).get("m", "v").unwrap().is_auto());
    }

    #[test]
    fn presets_create_update_rename_delete() {
        let db = db();
        let store = ModelSettings::new(&db);
        let values = ModelParams {
            preset_id: Some(7),
            temperature: Some(0.3),
            ..Default::default()
        };
        let p = store.create_preset("  Kod  ", &values).unwrap();
        assert_eq!(p.name, "Kod");
        assert_eq!(
            p.params.preset_id, None,
            "a preset does not point at itself"
        );
        assert!(matches!(
            store.create_preset("Kod", &values),
            Err(ModelParamsError::PresetName)
        ));
        assert!(matches!(
            store.create_preset("  ", &values),
            Err(ModelParamsError::PresetName)
        ));
        let b = store
            .create_preset("Analiza", &ModelParams::default())
            .unwrap();
        let names: Vec<_> = store
            .presets()
            .unwrap()
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert_eq!(names, ["Analiza", "Kod"], "sorted by name");

        store
            .update_preset(
                p.id,
                &ModelParams {
                    temperature: Some(1.0),
                    ..Default::default()
                },
            )
            .unwrap();
        store.rename_preset(p.id, "Programowanie").unwrap();
        assert!(matches!(
            store.rename_preset(p.id, "Analiza"),
            Err(ModelParamsError::PresetName)
        ));
        let got = store.presets().unwrap();
        let kod = got.iter().find(|x| x.id == p.id).unwrap();
        assert_eq!(kod.name, "Programowanie");
        assert_eq!(kod.params.temperature, Some(1.0));

        store.delete_preset(b.id).unwrap();
        assert_eq!(store.presets().unwrap().len(), 1);
        assert!(matches!(
            store.update_preset(b.id, &ModelParams::default()),
            Err(ModelParamsError::PresetMissing)
        ));
    }
}
