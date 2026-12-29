//! Ollama's model store (ADR 0069), as in `manifest/` of ollama v0.40.
//!
//! `manifests-v2/<host>/<namespace>/<model>/<tag>` (newer versions) and
//! `manifests/…` (older ones) are JSON files that name the files of a model by
//! their sha256; the files are `blobs/sha256-<hex>`, without an extension. A
//! name in both trees belongs to `manifests-v2`. A manifest can also be a list
//! of versions for different engines (GGUF for llama.cpp, safetensors for MLX).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde::de::DeserializeOwned;

use super::{Described, ExternalFile, Found, Headers, Problem, Source, chats, problem_of};
use crate::gguf::Summary;

const LAYER_MODEL: &str = "application/vnd.ollama.image.model";
const LAYER_PROJECTOR: &str = "application/vnd.ollama.image.projector";
/// Drafter for speculative decoding (`DRAFT` in a Modelfile, ADR 0074).
const LAYER_DRAFT: &str = "application/vnd.ollama.image.draft";
const LAYER_ADAPTER: &str = "application/vnd.ollama.image.adapter";
const LAYER_TENSOR: &str = "application/vnd.ollama.image.tensor";
/// Manifests and configs are a few KB; anything bigger is something else.
const MAX_JSON: u64 = 4 * 1024 * 1024;

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Manifest {
    config: Option<Layer>,
    layers: Vec<Layer>,
    /// Versions of the model for different engines.
    manifests: Vec<Child>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Child {
    /// Blob with the manifest of this version, unless it is written here.
    digest: String,
    runner: String,
    config: Option<Layer>,
    layers: Vec<Layer>,
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
struct Layer {
    #[serde(rename = "mediaType")]
    media_type: String,
    digest: String,
    size: u64,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Config {
    /// Parameters, e.g. `8.0B`.
    model_type: String,
    /// Quantisation, e.g. `Q4_K_M`, or `unknown`.
    file_type: String,
}

/// `<host>/<namespace>/<model>:<tag>`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Name {
    host: String,
    namespace: String,
    model: String,
    tag: String,
}

impl Name {
    /// The same for both manifest trees and any letter case.
    fn key(&self) -> String {
        format!(
            "{}/{}/{}:{}",
            self.host, self.namespace, self.model, self.tag
        )
        .to_lowercase()
    }

    fn is_hugging_face(&self) -> bool {
        self.host == "hf.co" || self.host == "huggingface.co"
    }

    /// Like `ollama list`, but without the address for models of Hugging Face.
    fn shown(&self) -> String {
        if self.is_hugging_face() {
            let n = self.model.len().saturating_sub(5);
            return match self.model.get(n..) {
                Some(end) if n > 0 && end.eq_ignore_ascii_case("-gguf") => self.model[..n].into(),
                _ => self.model.clone(),
            };
        }
        if self.tag == "latest" {
            self.model.clone()
        } else {
            format!("{}:{}", self.model, self.tag)
        }
    }

    fn publisher(&self) -> String {
        match self.namespace.as_str() {
            "library" => String::new(),
            other => other.to_owned(),
        }
    }
}

pub(super) fn scan(roots: &[PathBuf], headers: &mut Headers) -> Found {
    let mut found = Found::default();
    let mut names: BTreeMap<String, ()> = BTreeMap::new();
    for root in roots {
        for (name, path) in manifests(root) {
            // The first folder that has a name wins.
            if names.insert(name.key(), ()).is_some() {
                continue;
            }
            let Some(manifest) = read_json::<Manifest>(&path) else {
                tracing::debug!(path = %path.display(), "Ollama manifest skipped: not readable");
                continue;
            };
            add_model(root, &name, manifest, headers, &mut found);
        }
    }
    found
}

/// Every manifest of the store, `manifests-v2` before `manifests`.
fn manifests(root: &Path) -> Vec<(Name, PathBuf)> {
    let mut out: BTreeMap<String, (Name, PathBuf)> = BTreeMap::new();
    for tree in ["manifests-v2", "manifests"] {
        for (host, dir) in entries(&root.join(tree)) {
            let host = host.replace("%3A", ":").replace("%3a", ":");
            // Both addresses are Ollama's own library.
            let host = match host.to_lowercase().as_str() {
                "ollama.com" => "registry.ollama.ai".to_owned(),
                _ => host,
            };
            for (namespace, dir) in entries(&dir) {
                for (model, dir) in entries(&dir) {
                    for (tag, path) in entries(&dir).into_iter().filter(|(_, p)| p.is_file()) {
                        let name = Name {
                            host: host.clone(),
                            namespace: namespace.clone(),
                            model: model.clone(),
                            tag,
                        };
                        out.entry(name.key()).or_insert((name, path));
                    }
                }
            }
        }
    }
    out.into_values().collect()
}

/// Names and paths in `dir`, without hidden files (`.DS_Store`); empty when it
/// cannot be read.
fn entries(dir: &Path) -> Vec<(String, PathBuf)> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path())))
        .filter(|(name, _)| !name.starts_with('.'))
        .collect()
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let len = std::fs::metadata(path).ok()?.len();
    if len > MAX_JSON {
        return None;
    }
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// File of a digest. Only a real sha256 becomes a path: a manifest is data from
/// the internet and must not point outside `blobs`.
fn blob(root: &Path, digest: &str) -> Option<PathBuf> {
    let hex = digest
        .strip_prefix("sha256:")
        .or_else(|| digest.strip_prefix("sha256-"))?;
    let valid = hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit());
    valid.then(|| root.join("blobs").join(format!("sha256-{hex}")))
}

/// The GGUF version of a model: the manifest itself, or the right one of a
/// list. `None` when the list has no GGUF version on this computer.
fn gguf_version(root: &Path, manifest: Manifest) -> Option<Manifest> {
    if manifest.manifests.is_empty() {
        return Some(manifest);
    }
    ["llamacpp", "ggml"].iter().find_map(|runner| {
        let child = manifest
            .manifests
            .iter()
            .find(|c| c.runner.trim().eq_ignore_ascii_case(runner))?;
        if child.layers.is_empty() {
            return read_json(&blob(root, &child.digest)?);
        }
        Some(Manifest {
            config: child.config.clone(),
            layers: child.layers.clone(),
            manifests: Vec::new(),
        })
    })
}

fn add_model(
    root: &Path,
    name: &Name,
    manifest: Manifest,
    headers: &mut Headers,
    found: &mut Found,
) {
    let key = name.key();
    let describe = |config: Config| Described {
        source: Source::Ollama,
        key: &key,
        name: name.shown(),
        publisher: name.publisher(),
        quant: Some(config.file_type)
            .filter(|q| !q.is_empty() && q != "unknown")
            // Hugging Face models have the quantisation as the tag.
            .or_else(|| {
                name.is_hugging_face()
                    .then(|| super::quant_in_name(&name.tag))
                    .flatten()
            }),
        size_label: Some(config.model_type),
    };
    let unusable = |problem: Problem, config: Config, size: u64| {
        let file = ExternalFile {
            path: "model.gguf".into(),
            local: PathBuf::new(),
            size,
        };
        describe(config).into_model(
            Some(problem),
            &Summary::default(),
            vec![file],
            None,
            None,
            None,
        )
    };

    let Some(manifest) = gguf_version(root, manifest) else {
        found
            .models
            .push(unusable(Problem::Format, Config::default(), 0));
        return;
    };
    let config: Config = manifest
        .config
        .as_ref()
        .and_then(|c| read_json(&blob(root, &c.digest)?))
        .unwrap_or_default();
    let layers = |kind: &'static str| manifest.layers.iter().filter(move |l| l.media_type == kind);
    let size = manifest.layers.iter().map(|l| l.size).sum();
    let Some(weights) = layers(LAYER_MODEL).next() else {
        // Without weights at all it is a model in Ollama's cloud.
        if layers(LAYER_TENSOR).next().is_some() {
            found.models.push(unusable(Problem::Format, config, size));
        }
        return;
    };
    let file = blob(root, &weights.digest);
    let on_disk = |p: &PathBuf| std::fs::metadata(p).is_ok_and(|m| m.len() == weights.size);
    let Some(file) = file.filter(on_disk) else {
        found
            .models
            .push(unusable(Problem::Incomplete, config, size));
        return;
    };
    let summary = match headers.read(&file) {
        Ok((_, s)) => s,
        Err(e) => {
            tracing::debug!(model = %key, error = %e, "Ollama model file not readable");
            found
                .models
                .push(unusable(Problem::Unreadable, config, size));
            return;
        }
    };
    if !chats(&summary) {
        found.skipped += 1;
        return;
    }
    // llama.cpp finds the parts of a split model by their names, and these have
    // none; an adapter changes the model, so without it the answers would be wrong.
    let apart = layers(LAYER_MODEL).count() > 1 || layers(LAYER_ADAPTER).next().is_some();
    let problem = if apart {
        Some(Problem::Unsupported)
    } else {
        problem_of(&summary)
    };
    let projector = layers(LAYER_PROJECTOR).find_map(|l| {
        let local = blob(root, &l.digest)?;
        let (size, summary) = headers.read(&local).ok()?;
        summary.sees_images.then(|| ExternalFile {
            path: "mmproj.gguf".into(),
            local,
            size,
        })
    });
    // Only DFlash: its file tells llama.cpp how to use it.
    let drafter = layers(LAYER_DRAFT).find_map(|l| {
        let local = blob(root, &l.digest)?;
        let (size, summary) = headers.read(&local).ok()?;
        (summary.arch == "dflash").then(|| ExternalFile {
            path: "dflash.gguf".into(),
            local,
            size,
        })
    });
    let part = ExternalFile {
        path: "model.gguf".into(),
        local: file,
        size: weights.size,
    };
    found.models.push(describe(config).into_model(
        problem,
        &summary,
        vec![part],
        None,
        projector,
        drafter,
    ));
}
