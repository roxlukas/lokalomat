//! Models the user already has in Ollama and LM Studio (ADR 0069).
//!
//! Lubito finds the model folders of both programs, reads what is in them and
//! runs the files with its own engine, from where they are. The folders belong
//! to the other program: nothing here writes, moves, renames or deletes in them.
//!
//! The last scan is kept in the database. Usable models also get rows in
//! `model_files`, so the rest of the app sees them as installed models.

mod lm_studio;
mod ollama;
mod places;

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::UNIX_EPOCH;

use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

pub use places::Places;

use crate::catalog::{
    Modality, Model, ModelFile, ROLE_DRAFTER, ROLE_MMPROJ, ROLE_NGRAM, estimate_memory_mb,
};
use crate::db::{CustomModelRow, Db, DbError, FileSource, now_secs};
use crate::gguf::{self, Summary};
use crate::library::{CUSTOM_VARIANT, custom_model, slug_id};

/// Every id of a model from another program starts with this.
pub const ID_PREFIX: &str = "ext-";

pub fn is_external(model_id: &str) -> bool {
    model_id.starts_with(ID_PREFIX)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Ollama,
    LmStudio,
}

impl Source {
    pub const ALL: [Source; 2] = [Source::Ollama, Source::LmStudio];

    /// The program's own name, the same in every language.
    pub fn name(self) -> &'static str {
        match self {
            Source::Ollama => "Ollama",
            Source::LmStudio => "LM Studio",
        }
    }

    fn id_prefix(self) -> &'static str {
        match self {
            Source::Ollama => "ext-ollama-",
            Source::LmStudio => "ext-lmstudio-",
        }
    }
}

/// Why a model that is there cannot be used (`models.external.problem.*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Problem {
    /// Not GGUF (MLX / safetensors).
    Format,
    /// Files are missing or shorter than they should be.
    Incomplete,
    /// GGUF that llama.cpp does not load: packed by Ollama for its own engine,
    /// an adapter on top of a model, or split into parts it cannot find.
    Unsupported,
    /// No chat template, so llama.cpp cannot format a conversation.
    NoTemplate,
    Unreadable,
}

/// One file of a model: its name for Lubito and where it is on the disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalFile {
    /// `ModelFile::path`. Ollama's files have no names of their own.
    pub path: String,
    pub local: PathBuf,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExternalModel {
    pub source: Source,
    pub problem: Option<Problem>,
    pub model: Model,
    pub files: Vec<ExternalFile>,
}

/// What the scan of one program found, for the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceStatus {
    pub source: Source,
    /// Model folders that exist.
    pub folders: Vec<PathBuf>,
    pub models: usize,
    /// Models that do not chat (embeddings and the like), left out of the list.
    pub skipped: usize,
    /// Models the user hid in Lubito.
    pub hidden: usize,
    /// A folder is there, but this user may not read it (Ollama's service on Linux).
    pub denied: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SyncReport {
    /// The list of models is different than after the last scan.
    pub changed: bool,
    pub sources: Vec<SourceStatus>,
}

/// Models of one program, before they are saved.
#[derive(Debug, Default)]
struct Found {
    models: Vec<ExternalModel>,
    skipped: usize,
}

/// File headers read so far. Reading one takes up to a few MB from the disk, so
/// a file with the same size and date is not read again.
#[derive(Debug, Default)]
struct Headers {
    known: HashMap<PathBuf, (u64, i64, Summary)>,
    used: HashMap<PathBuf, (u64, i64, Summary)>,
}

impl Headers {
    fn load(conn: &Connection) -> Result<Self, DbError> {
        let mut stmt =
            conn.prepare("SELECT path, size, modified, summary FROM external_headers")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        let mut known = HashMap::new();
        for row in rows {
            let (path, size, modified, json) = row?;
            if let Ok(summary) = serde_json::from_str(&json) {
                known.insert(PathBuf::from(path), (size as u64, modified, summary));
            }
        }
        Ok(Headers {
            known,
            used: HashMap::new(),
        })
    }

    /// Size and header of the file in `path`.
    fn read(&mut self, path: &Path) -> io::Result<(u64, Summary)> {
        let meta = std::fs::metadata(path)?;
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis() as i64);
        let entry = match self.known.get(path) {
            Some(e) if e.0 == meta.len() && e.1 == modified => e.clone(),
            _ => (meta.len(), modified, gguf::summary(path)?),
        };
        self.used.insert(path.to_owned(), entry.clone());
        Ok((entry.0, entry.2))
    }

    fn save(&self, conn: &Connection) -> Result<(), DbError> {
        conn.execute("DELETE FROM external_headers", [])?;
        let mut stmt = conn.prepare(
            "INSERT INTO external_headers (path, size, modified, summary) VALUES (?1, ?2, ?3, ?4)",
        )?;
        for (path, (size, modified, summary)) in &self.used {
            stmt.execute(params![
                path.to_string_lossy(),
                *size as i64,
                modified,
                serde_json::to_string(summary)?
            ])?;
        }
        Ok(())
    }
}

/// One scan at a time: startup, window focus and a chat may ask together.
static SYNC: Mutex<()> = Mutex::new(());

/// Scans the folders of both programs and saves what is there now. `None` turns
/// the feature off: the models disappear from Lubito, their files stay.
pub fn sync(db: &Db, places: Option<&Places>) -> Result<SyncReport, DbError> {
    let _one = SYNC.lock().unwrap_or_else(PoisonError::into_inner);
    let started = std::time::Instant::now();
    let mut headers = Headers::load(&db.conn())?;
    let mut all = Vec::new();
    let mut sources = Vec::new();
    // The disk is read without holding the database.
    for source in Source::ALL {
        let candidates = match (places, source) {
            (None, _) => Vec::new(),
            (Some(p), Source::Ollama) => p.ollama(),
            (Some(p), Source::LmStudio) => p.lm_studio(),
        };
        let denied = candidates.iter().any(|dir| {
            std::fs::read_dir(dir).is_err_and(|e| e.kind() == io::ErrorKind::PermissionDenied)
        });
        let folders: Vec<PathBuf> = candidates.into_iter().filter(|d| d.is_dir()).collect();
        let mut found = match source {
            Source::Ollama => ollama::scan(&folders, &mut headers),
            Source::LmStudio => lm_studio::scan(&folders, &mut headers),
        };
        found.models.sort_by_key(|m| m.model.name.to_lowercase());
        tracing::debug!(
            source = source.name(),
            ?folders,
            models = found.models.len(),
            skipped = found.skipped,
            denied,
            "external models scanned"
        );
        sources.push(SourceStatus {
            source,
            folders,
            models: found.models.len(),
            skipped: found.skipped,
            hidden: 0,
            denied,
        });
        all.append(&mut found.models);
    }

    // An id stands for one model (the short hash in it could repeat).
    let mut ids = HashSet::new();
    all.retain(|m| ids.insert(m.model.id.clone()));
    let entries = all
        .iter()
        .map(|m| Ok((m.model.id.clone(), serde_json::to_string(m)?)))
        .collect::<Result<Vec<_>, DbError>>()?;
    let conn = db.conn();
    let changed = stored(&conn)? != entries;
    let tx = conn.unchecked_transaction()?;
    headers.save(&tx)?;
    if changed {
        tx.execute("DELETE FROM external_models", [])?;
        for (i, (id, entry)) in entries.iter().enumerate() {
            tx.execute(
                "INSERT OR IGNORE INTO external_models (id, position, entry) VALUES (?1, ?2, ?3)",
                params![id, i as i64, entry],
            )?;
        }
        publish(&tx)?;
    }
    tx.commit()?;
    let hidden = hidden_ids(&conn)?;
    for s in &mut sources {
        s.hidden = all
            .iter()
            .filter(|m| m.source == s.source && hidden.contains(&m.model.id))
            .count();
    }
    tracing::info!(
        models = all.len(),
        changed,
        ms = started.elapsed().as_millis() as u64,
        "models of other programs checked"
    );
    Ok(SyncReport { changed, sources })
}

fn stored(conn: &Connection) -> Result<Vec<(String, String)>, DbError> {
    let mut stmt = conn.prepare("SELECT id, entry FROM external_models ORDER BY position")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn hidden_ids(conn: &Connection) -> Result<Vec<String>, DbError> {
    let mut stmt = conn.prepare("SELECT id FROM external_hidden")?;
    let rows = stmt.query_map([], |r| r.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn visible(conn: &Connection) -> Result<Vec<ExternalModel>, DbError> {
    let hidden = hidden_ids(conn)?;
    Ok(stored(conn)?
        .into_iter()
        .filter(|(id, _)| !hidden.contains(id))
        .filter_map(|(id, entry)| {
            serde_json::from_str(&entry)
                .inspect_err(|e| tracing::warn!(%id, error = %e, "saved external model is invalid"))
                .ok()
        })
        .collect())
}

/// Makes the usable, visible models installed ones (`model_files`).
fn publish(conn: &Connection) -> Result<(), DbError> {
    let source = FileSource::External.as_str();
    conn.execute("DELETE FROM model_files WHERE source = ?1", [source])?;
    for m in visible(conn)?.iter().filter(|m| m.problem.is_none()) {
        for f in &m.files {
            conn.execute(
                "INSERT OR REPLACE INTO model_files
                 (model_id, variant_id, file_path, repo, local_path, size, sha256, source, installed_at)
                 VALUES (?1, ?2, ?3, '', ?4, ?5, NULL, ?6, ?7)",
                params![
                    m.model.id,
                    CUSTOM_VARIANT,
                    f.path,
                    f.local.to_string_lossy(),
                    f.size as i64,
                    source,
                    now_secs()
                ],
            )?;
        }
    }
    Ok(())
}

/// Models found by the last scan, without the hidden ones.
pub fn models(db: &Db) -> Result<Vec<ExternalModel>, DbError> {
    visible(&db.conn())
}

/// "Remove" for a model of another program: Lubito stops showing it. Its files
/// and the other program are not touched.
pub fn hide(db: &Db, model_id: &str) -> Result<(), DbError> {
    let conn = db.conn();
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "INSERT OR IGNORE INTO external_hidden (id) VALUES (?1)",
        [model_id],
    )?;
    tx.execute("DELETE FROM default_models WHERE model_id = ?1", [model_id])?;
    publish(&tx)?;
    tx.commit()?;
    tracing::info!(id = %model_id, "external model hidden");
    Ok(())
}

/// Shows every hidden model again.
pub fn show_all(db: &Db) -> Result<(), DbError> {
    let conn = db.conn();
    let tx = conn.unchecked_transaction()?;
    tx.execute("DELETE FROM external_hidden", [])?;
    publish(&tx)?;
    tx.commit()?;
    tracing::info!("hidden external models shown again");
    Ok(())
}

// --- shared by both programs ------------------------------------------------

/// Architectures that turn text into vectors or scores.
fn embeds(s: &Summary) -> bool {
    s.pooling
        || ["bert", "embedding", "encoder"]
            .iter()
            .any(|p| s.arch.contains(p))
}

/// Something you can talk to: not an embedding model, a projector, an adapter
/// or a drafter for speculative decoding.
fn chats(s: &Summary) -> bool {
    let whole_model = s.kind.is_empty() || s.kind == "model";
    whole_model && !embeds(s) && !["clip", "dflash", "eagle3"].contains(&s.arch.as_str())
}

/// Architecture names only Ollama uses; llama.cpp has the same models under
/// other names and does not know these.
const OLLAMA_ONLY_ARCHS: &[&str] = &["glm4moelite", "deepseekocr"];

fn problem_of(s: &Summary) -> Option<Problem> {
    if s.packed || OLLAMA_ONLY_ARCHS.contains(&s.arch.as_str()) {
        Some(Problem::Unsupported)
    } else if !s.chat_template {
        Some(Problem::NoTemplate)
    } else {
        None
    }
}

/// Name of a quantisation (`LLAMA_FTYPE_*` in llama.h).
fn quant_name(file_type: u32) -> Option<&'static str> {
    Some(match file_type {
        0 => "F32",
        1 => "F16",
        2 => "Q4_0",
        3 => "Q4_1",
        7 => "Q8_0",
        8 => "Q5_0",
        9 => "Q5_1",
        10 => "Q2_K",
        11 => "Q3_K_S",
        12 => "Q3_K_M",
        13 => "Q3_K_L",
        14 => "Q4_K_S",
        15 => "Q4_K_M",
        16 => "Q5_K_S",
        17 => "Q5_K_M",
        18 => "Q6_K",
        19 => "IQ2_XXS",
        20 => "IQ2_XS",
        21 => "Q2_K_S",
        22 => "IQ3_XS",
        23 => "IQ3_XXS",
        24 => "IQ1_S",
        25 => "IQ4_NL",
        26 => "IQ3_S",
        27 => "IQ3_M",
        28 => "IQ2_S",
        29 => "IQ2_M",
        30 => "IQ4_XS",
        31 => "IQ1_M",
        32 => "BF16",
        _ => return None,
    })
}

/// The quantisation in a file name or tag: `Qwen3-4B-UD-Q4_K_XL` → `UD-Q4_K_XL`.
fn quant_in_name(name: &str) -> Option<String> {
    let parts: Vec<&str> = name.split(['-', '.']).collect();
    let at = parts.iter().rposition(|p| {
        let p = p.to_ascii_uppercase();
        let digits = p.strip_prefix("IQ").or_else(|| p.strip_prefix('Q'));
        digits.is_some_and(|d| d.starts_with(|c: char| c.is_ascii_digit()))
            || ["F16", "F32", "BF16", "MXFP4"].contains(&p.as_str())
    })?;
    let quant = parts[at].to_ascii_uppercase();
    let unsloth = at > 0 && parts[at - 1].eq_ignore_ascii_case("UD");
    Some(if unsloth {
        format!("UD-{quant}")
    } else {
        quant
    })
}

/// Billions of parameters from `8.0B`, `595.78M` or `35B-A3B` (all, active).
fn params_of(label: &str) -> (Option<f32>, Option<f32>) {
    let one = |s: &str| -> Option<f32> {
        let (number, scale) = match s.chars().last()? {
            'B' | 'b' => (&s[..s.len() - 1], 1.0),
            'M' | 'm' => (&s[..s.len() - 1], 0.001),
            _ => return None,
        };
        Some(number.parse::<f32>().ok()? * scale).filter(|n| *n > 0.0)
    };
    match label.split_once("-A") {
        Some((all, active)) => (one(all), one(active)),
        None => (one(label), None),
    }
}

/// A model as its program describes it.
struct Described<'a> {
    source: Source,
    /// What the other program calls the model; the id is made from it.
    key: &'a str,
    name: String,
    publisher: String,
    quant: Option<String>,
    /// Billions of parameters as text, when the program knows them.
    size_label: Option<String>,
}

impl Described<'_> {
    /// `parts`: files of the model, the first one is the one to open.
    fn into_model(
        self,
        problem: Option<Problem>,
        summary: &Summary,
        parts: Vec<ExternalFile>,
        ngram_part: Option<usize>,
        projector: Option<ExternalFile>,
        drafter: Option<ExternalFile>,
    ) -> ExternalModel {
        let row = CustomModelRow {
            id: slug_id(self.source.id_prefix(), &self.name, self.key),
            name: self.name,
            source: "external".into(),
            repo: None,
            file_path: String::new(),
            size: 0,
            sha256: None,
            added_at: 0,
        };
        let mut model = custom_model(&row);
        model.publisher = self.publisher;
        if summary.tools {
            model.features.push("tools".into());
        }
        if projector.is_some() {
            model.features.push("vision".into());
        }
        if summary.experts {
            model.tags.push("moe".into());
        }
        let labels = [summary.size_label.as_deref(), self.size_label.as_deref()];
        for (all, active) in labels.into_iter().flatten().map(params_of) {
            model.params_b = model.params_b.or(all);
            model.active_params_b = model.active_params_b.or(active);
        }
        let quant = self
            .quant
            .or_else(|| summary.file_type.and_then(quant_name).map(str::to_owned));
        let file = |f: &ExternalFile, role: &str| ModelFile {
            repo: String::new(),
            path: f.path.clone(),
            revision: None,
            size: f.size,
            sha256: String::new(),
            role: Some(role.into()),
            local: None,
        };
        let variant = &mut model.variants[0];
        // The program's name is part of the label, so that every list of models
        // (chat, server, phone) says where the model comes from.
        variant.label = match quant {
            Some(q) => format!("{q} · {}", self.source.name()),
            None => self.source.name().to_owned(),
        };
        variant.files = parts
            .iter()
            .enumerate()
            .map(|(i, f)| match i {
                0 => file(f, "model"),
                _ if ngram_part == Some(i) => file(f, ROLE_NGRAM),
                _ => file(f, "shard"),
            })
            .chain(projector.iter().map(|f| file(f, ROLE_MMPROJ)))
            .chain(drafter.iter().map(|f| file(f, ROLE_DRAFTER)))
            .collect();
        variant.memory_estimate_mb = estimate_memory_mb(Modality::Llm, variant.memory_size());
        ExternalModel {
            source: self.source,
            problem,
            model,
            files: parts.into_iter().chain(projector).chain(drafter).collect(),
        }
    }
}

#[cfg(test)]
mod tests;
