//! Model catalog (`catalog/models.json`, PRD §6). The manifest is embedded in
//! the binary; sizes and sha256 sums are filled by `tools/catalog-sync` from
//! the Hugging Face API, never by hand.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

pub const CATALOG_JSON: &str = include_str!("../../../catalog/models.json");
pub const SCHEMA_VERSION: u32 = 1;

/// A model and variant picked by id (pipeline steps, requests, agents).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelRef {
    pub model_id: String,
    pub variant_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Modality {
    Llm,
    Image,
    Stt,
    Tts,
    /// Songs with vocals or instrumentals (ADR 0022).
    Music,
    /// Typed decisions with probabilities (Basal on llama.cpp, ADR 0024).
    Decision,
}

impl Modality {
    pub const ALL: [Modality; 6] = [
        Modality::Llm,
        Modality::Image,
        Modality::Stt,
        Modality::Tts,
        Modality::Music,
        Modality::Decision,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Modality::Llm => "llm",
            Modality::Image => "image",
            Modality::Stt => "stt",
            Modality::Tts => "tts",
            Modality::Music => "music",
            Modality::Decision => "decision",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Commercial {
    Yes,
    Conditions,
    No,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct License {
    pub name: String,
    pub url: String,
    pub commercial: Commercial,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conditions_pl: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conditions_en: Option<String>,
    pub eu_allowed: bool,
    /// Requires a Hugging Face account and accepting the licence on the website.
    pub gated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelFile {
    pub repo: String,
    pub path: String,
    /// Commit the size/sha256 were read from; downloads are pinned to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// Bytes; 0 = not synced yet.
    pub size: u64,
    /// Lower-case hex; empty or `TODO…` = not synced yet.
    pub sha256: String,
    /// What the engine uses the file for, e.g. `model`, `vae`, `text_encoder`, `config`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// Path inside the variant folder when the engine needs a folder tree
    /// (ACE-Step, ADR 0022); `None` = the file name alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local: Option<String>,
}

/// Role of a llama.cpp vision projector (ADR 0054).
pub const ROLE_MMPROJ: &str = "mmproj";
/// Role of the n-gram embedding table of a split GGUF (Qwen4, ADR 0058): the
/// second shard, loaded by llama.cpp next to the first one. It stays off the
/// graphics card, in RAM or read from the disk.
pub const ROLE_NGRAM: &str = "ngram";
/// Role of a drafter made for the model (DFlash, ADR 0074): a small model that
/// guesses the next tokens, which the large one only checks.
pub const ROLE_DRAFTER: &str = "drafter";
/// GPU memory a drafter takes besides its file: its cache and compute buffers
/// (measured: about 620 MB with a 32k window, ADR 0074).
pub const DRAFTER_BUFFERS_MB: u64 = 700;

impl ModelFile {
    /// A file the model also runs without: a vision projector or a drafter
    /// added to an installed model later must not make it unusable (ADR 0054, 0074).
    pub fn is_optional(&self) -> bool {
        self.is_projector() || self.is_drafter()
    }

    /// The vision projector of a model that can see (ADR 0054).
    pub fn is_projector(&self) -> bool {
        self.role.as_deref() == Some(ROLE_MMPROJ)
    }

    /// The drafter made for the model (ADR 0074).
    pub fn is_drafter(&self) -> bool {
        self.role.as_deref() == Some(ROLE_DRAFTER)
    }

    /// The n-gram embedding table of a split GGUF (ADR 0058).
    pub fn is_ngram_table(&self) -> bool {
        self.role.as_deref() == Some(ROLE_NGRAM)
    }

    pub fn has_valid_sha256(&self) -> bool {
        is_sha256(&self.sha256)
    }

    /// Download URL, pinned to `revision` when known.
    pub fn url(&self) -> String {
        crate::hf::resolve_url(&self.repo, self.revision.as_deref(), &self.path)
    }

    /// File name used on disk.
    pub fn file_name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }

    /// Path inside the variant folder: `local`, else the file name.
    pub fn local_path(&self) -> &str {
        self.local.as_deref().unwrap_or_else(|| self.file_name())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Variant {
    pub id: String,
    pub label: String,
    pub files: Vec<ModelFile>,
    /// Estimated memory needed to run, see [`estimate_memory_mb`].
    pub memory_estimate_mb: u64,
    pub platforms: Vec<String>,
    pub recommended_backends: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub recommended: bool,
}

impl Variant {
    pub fn total_size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    /// Bytes read for every token: the files without the optional vision
    /// projector, which only runs on images (ADR 0054), the drafter, and the
    /// n-gram table, of which a token reads a few rows (ADR 0058).
    pub fn weights_size(&self) -> u64 {
        self.files
            .iter()
            .filter(|f| !f.is_optional() && !f.is_ngram_table())
            .map(|f| f.size)
            .sum()
    }

    /// Bytes [`estimate_memory_mb`] is computed from: every file but the n-gram
    /// table, which stays off the graphics card in RAM or on the disk (ADR 0058),
    /// and the drafter, which is loaded only when there is room (ADR 0074).
    pub fn memory_size(&self) -> u64 {
        self.files
            .iter()
            .filter(|f| !f.is_ngram_table() && !f.is_drafter())
            .map(|f| f.size)
            .sum()
    }

    /// The n-gram embedding table of the variant, if it has one (ADR 0058).
    pub fn ngram_table(&self) -> Option<&ModelFile> {
        self.files.iter().find(|f| f.is_ngram_table())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub publisher: String,
    pub modality: Modality,
    pub engine: String,
    /// Parameters in billions (LLMs), from the model card.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params_b: Option<f32>,
    /// Active parameters per token for mixture-of-experts models (e.g. 35B-A3B → 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_params_b: Option<f32>,
    pub description_pl: String,
    pub description_en: String,
    pub languages: Vec<String>,
    pub features: Vec<String>,
    pub license: License,
    pub variants: Vec<Variant>,
    pub tags: Vec<String>,
    /// Model names in the AI Transformation LLM benchmark (`catalog/benchmark.json`),
    /// in order of preference. Empty when the model was not tested.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub benchmark: Vec<String>,
    /// Oldest version of [`Self::engine`] that can run the model (e.g. "v1.1.1"
    /// for Qwen4's new architecture). An older installed engine is updated by
    /// itself before the model loads (ADR 0059).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_engine_version: Option<String>,
}

/// Orders engine versions like "v1.1.1" or "1.2"; parts that are not numbers
/// count as 0, so an unknown version is never newer than a real one.
pub fn engine_version_at_least(version: &str, min: &str) -> bool {
    fn parts(v: &str) -> Vec<u64> {
        v.trim()
            .trim_start_matches(['v', 'V'])
            .split('.')
            .map(|p| p.parse().unwrap_or(0))
            .collect()
    }
    let (a, b) = (parts(version), parts(min));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (
            a.get(i).copied().unwrap_or(0),
            b.get(i).copied().unwrap_or(0),
        );
        if x != y {
            return x > y;
        }
    }
    true
}

impl Model {
    pub fn variant(&self, id: &str) -> Option<&Variant> {
        self.variants.iter().find(|v| v.id == id)
    }

    /// Parameters used per token: active ones for MoE, else all.
    pub fn compute_params_b(&self) -> Option<f32> {
        self.active_params_b.or(self.params_b)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Catalog {
    pub version: u32,
    pub models: Vec<Model>,
}

#[derive(Debug, thiserror::Error)]
pub enum CatalogError {
    #[error("catalog is not valid JSON: {0}")]
    Parse(#[from] serde_json::Error),
    #[error("catalog schema version {0} is not supported")]
    Version(u32),
    #[error("catalog is invalid: {}", .0.join("; "))]
    Invalid(Vec<String>),
}

impl Catalog {
    /// The catalog shipped with the application.
    pub fn embedded() -> Result<Self, CatalogError> {
        Self::parse(CATALOG_JSON)
    }

    /// Keeps only the models of `allowed` kinds: an edition offers the models of the
    /// modes it has (ADR 0035). The shipped catalog is the large list; the free
    /// edition filters it when the app starts.
    pub fn retain_modalities(&mut self, allowed: &[Modality]) {
        self.models.retain(|m| allowed.contains(&m.modality));
    }

    pub fn parse(json: &str) -> Result<Self, CatalogError> {
        let catalog: Catalog = serde_json::from_str(json)?;
        if catalog.version != SCHEMA_VERSION {
            return Err(CatalogError::Version(catalog.version));
        }
        let problems = catalog.structural_problems();
        if !problems.is_empty() {
            return Err(CatalogError::Invalid(problems));
        }
        Ok(catalog)
    }

    pub fn model(&self, id: &str) -> Option<&Model> {
        self.models.iter().find(|m| m.id == id)
    }

    /// Errors that make the catalog unusable (duplicate ids, empty variants…).
    pub fn structural_problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        let mut ids = HashSet::new();
        for m in &self.models {
            if !ids.insert(&m.id) {
                problems.push(format!("duplicate model id `{}`", m.id));
            }
            if m.variants.is_empty() {
                problems.push(format!("`{}` has no variants", m.id));
            }
            let mut vids = HashSet::new();
            for v in &m.variants {
                if !vids.insert(&v.id) {
                    problems.push(format!("`{}` has duplicate variant `{}`", m.id, v.id));
                }
                if v.files.is_empty() {
                    problems.push(format!("`{}/{}` has no files", m.id, v.id));
                }
                for f in &v.files {
                    let bad_local = f.local.as_deref().is_some_and(|l| !is_safe_relative(l));
                    if f.repo.split('/').count() != 2
                        || f.path.is_empty()
                        || f.path.contains("..")
                        || bad_local
                    {
                        problems.push(format!(
                            "`{}/{}` has an invalid file `{}/{}`",
                            m.id, v.id, f.repo, f.path
                        ));
                    }
                }
                let mut locals = HashSet::new();
                for f in &v.files {
                    if !locals.insert(f.local_path()) {
                        problems.push(format!(
                            "`{}/{}` stores two files as `{}`",
                            m.id,
                            v.id,
                            f.local_path()
                        ));
                    }
                }
            }
        }
        problems
    }

    /// Files whose size or sha256 has not been synced from Hugging Face yet.
    pub fn unsynced_files(&self) -> Vec<String> {
        self.models
            .iter()
            .flat_map(|m| m.variants.iter().map(move |v| (m, v)))
            .flat_map(|(m, v)| v.files.iter().map(move |f| (m, v, f)))
            .filter(|(_, _, f)| f.size == 0 || !f.has_valid_sha256())
            .map(|(m, v, f)| format!("{}/{}: {}/{}", m.id, v.id, f.repo, f.path))
            .collect()
    }
}

/// `a/b/c.json`: relative, forward slashes, no `.`/`..`, no drive or root.
pub fn is_safe_relative(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains('\\')
        && !path.contains(':')
        && path
            .split('/')
            .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

pub fn is_sha256(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Rough memory needed to run a model of `total_bytes` (weights on disk).
///
/// * LLM and decision models: weights + 10% + 1 GiB for KV cache (≈8k context)
///   and compute buffers,
/// * image: weights + 20% + 1 GiB activations at 1024 px,
/// * STT: weights × 1.5 + 300 MiB,
/// * TTS: weights × 1.3 + 500 MiB,
/// * music: weights × 1.35 + 1 GiB (ACE-Step 1.5 turbo + LM 1.7B: 10.1 GB of
///   files peaked at 14.4 GB on an RTX 3090, ADR 0022).
///
/// Used by `catalog-sync` and for custom GGUF files (PRD §6.2).
pub fn estimate_memory_mb(modality: Modality, total_bytes: u64) -> u64 {
    let mb = total_bytes as f64 / (1024.0 * 1024.0);
    let est = match modality {
        Modality::Llm | Modality::Decision => mb * 1.10 + 1024.0,
        Modality::Image => mb * 1.20 + 1024.0,
        Modality::Stt => mb * 1.50 + 300.0,
        Modality::Tts => mb * 1.30 + 500.0,
        Modality::Music => mb * 1.35 + 1024.0,
    };
    est.ceil() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_paths_stay_inside_the_variant_folder() {
        assert!(is_safe_relative("acestep-v15-turbo/config.json"));
        assert!(is_safe_relative("model.gguf"));
        for bad in ["", "/etc/x", "a/../b", "a//b", "./a", "C:/x", "a\\b"] {
            assert!(!is_safe_relative(bad), "{bad}");
        }
        let c = Catalog::embedded().unwrap();
        let ace = c.model("ace-step-1.5").expect("ACE-Step in the catalogue");
        assert_eq!(ace.modality, Modality::Music);
        for v in &ace.variants {
            assert!(
                v.files.iter().any(|f| f.role.as_deref() == Some("dit")),
                "{}",
                v.id
            );
            assert!(
                v.files.iter().all(|f| f.local_path().contains('/')),
                "{}",
                v.id
            );
        }
        // Two files may not land on the same path.
        let mut dup = c.clone();
        let files = &mut dup
            .models
            .iter_mut()
            .find(|m| m.id == "ace-step-1.5")
            .unwrap()
            .variants[0]
            .files;
        files[1].local = files[0].local.clone();
        assert!(
            dup.structural_problems()
                .iter()
                .any(|p| p.contains("stores two files"))
        );
    }

    #[test]
    fn embedded_catalog_is_valid() {
        let c = Catalog::embedded().expect("catalog/models.json must parse");
        assert!(!c.models.is_empty());
        for modality in Modality::ALL {
            assert!(
                c.models.iter().any(|m| m.modality == modality),
                "catalog has no {modality:?} model"
            );
        }
    }

    /// PRD §6.2: every size and sum comes from the HF API (`tools/catalog-sync`).
    #[test]
    fn embedded_catalog_is_fully_synced() {
        let c = Catalog::embedded().unwrap();
        let missing = c.unsynced_files();
        assert!(
            missing.is_empty(),
            "run `cargo run -p catalog-sync` – unsynced files: {missing:#?}"
        );
        for m in &c.models {
            for v in &m.variants {
                assert!(
                    v.memory_estimate_mb > 0,
                    "{}/{} has no memory estimate",
                    m.id,
                    v.id
                );
            }
        }
    }

    #[test]
    fn detects_structural_problems() {
        let json = r#"{"version":1,"models":[
          {"id":"a","name":"A","publisher":"p","modality":"llm","engine":"llama-cpp",
           "description_pl":"","description_en":"","languages":[],"features":[],
           "license":{"name":"MIT","url":"","commercial":"yes","eu_allowed":true,"gated":false},
           "variants":[],"tags":[]},
          {"id":"a","name":"A","publisher":"p","modality":"llm","engine":"llama-cpp",
           "description_pl":"","description_en":"","languages":[],"features":[],
           "license":{"name":"MIT","url":"","commercial":"yes","eu_allowed":true,"gated":false},
           "variants":[{"id":"q","label":"Q","files":[{"repo":"bad","path":"../x","size":0,"sha256":""}],
             "memory_estimate_mb":0,"platforms":[],"recommended_backends":[]}],"tags":[]}]}"#;
        match Catalog::parse(json) {
            Err(CatalogError::Invalid(p)) => assert_eq!(p.len(), 3, "{p:?}"),
            other => panic!("expected invalid catalog, got {other:?}"),
        }
    }

    #[test]
    fn sha256_format() {
        assert!(is_sha256(&"a".repeat(64)));
        assert!(!is_sha256(&"A".repeat(64)));
        assert!(!is_sha256("TODO-z-HF-API"));
    }

    /// ADR 0058: the n-gram table is downloaded and required, but it does not
    /// count towards graphics memory or the bytes read per token.
    #[test]
    fn ngram_table_stays_out_of_the_memory_estimate() {
        let c = Catalog::embedded().unwrap();
        let q = c.model("qwen4-35b-a3b").expect("Qwen4 in the catalogue");
        let v = &q.variants[0];
        let table = v.ngram_table().expect("an n-gram table");
        assert!(!table.is_optional(), "the model does not load without it");
        assert_eq!(v.memory_size(), v.total_size() - table.size);
        assert_eq!(
            v.memory_estimate_mb,
            estimate_memory_mb(Modality::Llm, v.memory_size())
        );
        assert!(v.weights_size() < v.memory_size(), "no projector, no table");
        // Both shards land in the variant folder side by side, as llama.cpp expects.
        let names: Vec<_> = v.files.iter().map(ModelFile::local_path).collect();
        assert!(names.contains(&"Qwen4-35B-A3B-UD-IQ4_XS-00001-of-00002.gguf"));
        assert!(names.contains(&"Qwen4-35B-A3B-UD-IQ4_XS-00002-of-00002.gguf"));
    }

    /// ADR 0074: the drafter is loaded only when there is room, so it is
    /// optional and not part of the memory estimate.
    #[test]
    fn drafter_is_optional_and_stays_out_of_the_memory_estimate() {
        let c = Catalog::embedded().unwrap();
        let v = &c.model("muse-glimmer-1.5-30b").unwrap().variants[0];
        let drafter = v.files.iter().find(|f| f.is_drafter()).expect("a drafter");
        assert!(drafter.is_optional() && !drafter.is_projector());
        assert_eq!(v.memory_size(), v.total_size() - drafter.size);
        assert_eq!(v.memory_estimate_mb, 19_226, "as without the drafter");
    }

    /// ADR 0059: Qwen4 needs llama.cpp b12977 (v1.1.1); older builds fail
    /// with "unknown pre-tokenizer type: 'qwen4'".
    #[test]
    fn engine_versions_compare_by_number() {
        assert!(engine_version_at_least("v1.1.1", "v1.1.1"));
        assert!(engine_version_at_least("v1.10.0", "v1.9.9"));
        assert!(engine_version_at_least("1.2", "v1.1.1"));
        assert!(!engine_version_at_least("v0.9.0", "v1.1.1"));
        assert!(!engine_version_at_least("v1.1", "v1.1.1"));
        assert!(!engine_version_at_least("b12110", "v1.1.1"));
        let c = Catalog::embedded().unwrap();
        let q = c.model("qwen4-35b-a3b").unwrap();
        assert_eq!(q.min_engine_version.as_deref(), Some("v1.1.1"));
    }

    #[test]
    fn memory_estimates() {
        let gib = 1024 * 1024 * 1024;
        assert_eq!(estimate_memory_mb(Modality::Llm, 5 * gib), 6656);
        assert_eq!(estimate_memory_mb(Modality::Stt, gib / 2), 1068);
    }
}
