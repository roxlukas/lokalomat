//! LM Studio's model folder (ADR 0069): `<publisher>/<model>/<file>.gguf`, like
//! on Hugging Face. A vision projector is a file with `mmproj` in its name next
//! to the model; a split model is `…-00001-of-00003.gguf` and so on.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::{Described, ExternalFile, Found, Headers, Problem, Source, chats, problem_of};
use crate::gguf::Summary;

/// `publisher/model/folder of a split model`, and one more to spare.
const MAX_DEPTH: usize = 4;

pub(super) fn scan(roots: &[PathBuf], headers: &mut Headers) -> Found {
    let mut found = Found::default();
    for root in roots {
        scan_dir(root, root, 0, None, headers, &mut found);
    }
    found
}

/// Files of one folder: size and header, `None` when it cannot be read.
struct File {
    name: String,
    path: PathBuf,
    read: Option<(u64, Summary)>,
}

fn scan_dir(
    root: &Path,
    dir: &Path,
    depth: usize,
    parent_projector: Option<&ExternalFile>,
    headers: &mut Headers,
    found: &mut Found,
) {
    let (mut files, mut dirs, mut safetensors) = (Vec::new(), Vec::new(), 0u64);
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let (path, Ok(name)) = (entry.path(), entry.file_name().into_string()) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        // Follows links: `lms import --symbolic-link` makes them.
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        let lower = name.to_lowercase();
        if meta.is_dir() {
            dirs.push(path);
        } else if lower.ends_with(".gguf") {
            let read = headers
                .read(&path)
                .inspect_err(|e| tracing::debug!(path = %path.display(), error = %e, "LM Studio model file not readable"))
                .ok();
            files.push(File { name, path, read });
        } else if lower.ends_with(".safetensors") {
            safetensors += meta.len();
        }
    }
    files.sort_by(|a, b| a.name.cmp(&b.name));
    dirs.sort();

    let (projectors, models): (Vec<File>, Vec<File>) = files.into_iter().partition(|f| {
        f.name.to_lowercase().contains("mmproj")
            || f.read.as_ref().is_some_and(|(_, s)| s.arch == "clip")
    });
    let projectors: Vec<ExternalFile> = projectors
        .into_iter()
        .filter_map(|f| {
            let (size, summary) = f.read?;
            let named = f.name.to_lowercase().contains("mmproj");
            summary.sees_images.then(|| ExternalFile {
                // The engine tells projectors from models by this name.
                path: if named {
                    f.name
                } else {
                    format!("mmproj-{}", f.name)
                },
                local: f.path,
                size,
            })
        })
        .collect();

    if models.is_empty() && safetensors > 0 {
        found.models.push(mlx_model(root, dir, safetensors));
    }
    // The parts of a split model are one model.
    let mut groups: BTreeMap<String, (u32, Vec<File>)> = BTreeMap::new();
    for f in models {
        let (stem, parts) = split_name(&f.name);
        let key = format!("{stem}/{parts}");
        groups.entry(key).or_insert((parts, Vec::new())).1.push(f);
    }
    for (parts, group) in groups.into_values() {
        let projector = best_projector(&projectors, &group[0].name).or(parent_projector);
        add_model(root, dir, parts, group, projector, found);
    }

    if depth < MAX_DEPTH {
        // Split models often sit in a folder of their own, below the projector.
        let below = best_projector(&projectors, "").filter(|_| depth >= 2);
        for d in dirs {
            scan_dir(root, &d, depth + 1, below, headers, found);
        }
    }
}

/// Name without `.gguf` and the part number, and how many parts there are.
fn split_name(name: &str) -> (&str, u32) {
    let stem = &name[..name.len() - ".gguf".len()];
    let split = || {
        let (rest, total) = stem.rsplit_once("-of-")?;
        let (base, part) = rest.rsplit_once('-')?;
        let number = |s: &str| {
            (s.len() == 5 && s.bytes().all(|b| b.is_ascii_digit()))
                .then(|| s.parse::<u32>().ok())?
        };
        number(part)?;
        Some((base, number(total)?))
    };
    split().unwrap_or((stem, 1))
}

/// The projector whose name is most like the model's; F16 when equal, which
/// runs on every graphics card.
fn best_projector<'a>(all: &'a [ExternalFile], model: &str) -> Option<&'a ExternalFile> {
    let plain = |s: &str| {
        s.to_lowercase()
            .replace("mmproj", "")
            .replace("model", "")
            .trim_matches(['-', '_', '.'])
            .to_owned()
    };
    let model = plain(model);
    all.iter().rev().max_by_key(|p| {
        let name = plain(&p.path);
        let common = name.bytes().zip(model.bytes()).take_while(|(a, b)| a == b);
        let f16 = name.contains("f16") && !name.contains("bf16");
        (common.count(), f16)
    })
}

/// Path inside LM Studio's folder with `/`, which is how LM Studio names models.
fn key_of(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn publisher_of(key: &str) -> String {
    key.split_once('/').map_or("", |(p, _)| p).to_owned()
}

fn mlx_model(root: &Path, dir: &Path, size: u64) -> super::ExternalModel {
    let key = key_of(root, dir);
    let file = ExternalFile {
        path: "model.safetensors".into(),
        local: PathBuf::new(),
        size,
    };
    Described {
        source: Source::LmStudio,
        name: key.rsplit('/').next().unwrap_or(&key).to_owned(),
        publisher: publisher_of(&key),
        key: &key,
        quant: None,
        size_label: None,
    }
    .into_model(
        Some(Problem::Format),
        &Summary::default(),
        vec![file],
        None,
        None,
        None,
    )
}

fn add_model(
    root: &Path,
    dir: &Path,
    parts: u32,
    group: Vec<File>,
    projector: Option<&ExternalFile>,
    found: &mut Found,
) {
    let (stem, _) = split_name(&group[0].name);
    let key = key_of(root, &dir.join(stem));
    let summaries: Vec<&Summary> = group
        .iter()
        .filter_map(|f| f.read.as_ref().map(|(_, s)| s))
        .collect();
    // Only the first part of a split model says what it is.
    let first_part = parts == 1 || group[0].name.contains("-00001-of-");
    let mut summary = summaries
        .first()
        .filter(|_| first_part)
        .map(|s| (*s).clone())
        .unwrap_or_default();
    summary.packed = summaries.iter().any(|s| s.packed);
    let problem = if summaries.len() < group.len() {
        Some(Problem::Unreadable)
    } else if group.len() != parts as usize {
        Some(Problem::Incomplete)
    } else if !chats(&summary) {
        found.skipped += 1;
        return;
    } else {
        problem_of(&summary)
    };
    // Qwen4 keeps its n-gram table in a part of its own (ADR 0058).
    let ngram_part = (summary.arch == "qwen4exp")
        .then(|| {
            group
                .iter()
                .position(|f| f.read.as_ref().is_some_and(|(_, s)| s.ngram_table))
        })
        .flatten()
        .filter(|i| *i > 0);
    let described = Described {
        source: Source::LmStudio,
        name: stem.to_owned(),
        publisher: publisher_of(&key),
        quant: super::quant_in_name(stem),
        size_label: None,
        key: &key,
    };
    let files = group
        .iter()
        .map(|f| ExternalFile {
            path: f.name.clone(),
            local: f.path.clone(),
            size: f.read.as_ref().map_or(0, |(size, _)| *size),
        })
        .collect();
    found.models.push(described.into_model(
        problem,
        &summary,
        files,
        ngram_part,
        projector.cloned(),
        None,
    ));
}
