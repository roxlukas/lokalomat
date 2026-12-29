use std::fs;

use tempfile::TempDir;

use super::*;
use crate::catalog::Catalog;
use crate::downloads::{DownloadConfig, DownloadManager, NoEvents};
use crate::gguf::fixture::{Value, chat_model, gguf, projector};
use crate::library::{Library, LibraryError, ModelView, VariantState};

/// A home folder with both programs' default model folders, and an app database.
struct Pc {
    dir: TempDir,
    db: Db,
    places: Places,
}

impl Pc {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let places = Places {
            home: dir.path().to_path_buf(),
            ..Places::default()
        };
        Pc {
            dir,
            db: Db::open_in_memory().unwrap(),
            places,
        }
    }

    fn ollama(&self) -> PathBuf {
        self.dir.path().join(".ollama").join("models")
    }

    fn lm_studio(&self) -> PathBuf {
        self.dir.path().join(".lmstudio").join("models")
    }

    fn write(path: &Path, bytes: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    /// Stores a blob under a made-up digest and returns its manifest layer.
    fn layer(&self, kind: &str, id: u8, bytes: &[u8]) -> serde_json::Value {
        let hex = format!("{id:02x}").repeat(32);
        Self::write(
            &self.ollama().join("blobs").join(format!("sha256-{hex}")),
            bytes,
        );
        serde_json::json!({
            "mediaType": format!("application/vnd.ollama.image.{kind}"),
            "digest": format!("sha256:{hex}"),
            "size": bytes.len(),
        })
    }

    fn manifest(&self, name: &str, layers: &[serde_json::Value]) {
        let json = serde_json::json!({ "schemaVersion": 2, "layers": layers });
        self.manifest_json(name, &json);
    }

    fn manifest_json(&self, name: &str, json: &serde_json::Value) {
        Self::write(&self.ollama().join(name), json.to_string().as_bytes());
    }

    fn lm_file(&self, path: &str, bytes: &[u8]) {
        Self::write(&self.lm_studio().join(path), bytes);
    }

    fn sync(&self) -> SyncReport {
        sync(&self.db, Some(&self.places)).unwrap()
    }

    /// Name, problem and number of files of every model found.
    fn found(&self) -> Vec<(String, Option<Problem>, usize)> {
        self.sync();
        models(&self.db)
            .unwrap()
            .into_iter()
            .map(|m| (m.model.name, m.problem, m.files.len()))
            .collect()
    }

    fn one(&self) -> ExternalModel {
        self.sync();
        let mut all = models(&self.db).unwrap();
        assert_eq!(all.len(), 1, "{all:?}");
        all.remove(0)
    }

    fn view(&self, catalog: &Catalog, id: &str) -> Option<ModelView> {
        Library::new(catalog, &self.db)
            .list(None, &[], None)
            .unwrap()
            .into_iter()
            .find(|m| m.model.id == id)
    }
}

const LIBRARY: &str = "manifests/registry.ollama.ai/library";

/// Every file below `dir` with its content.
fn snapshot(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            out.extend(snapshot(&p));
        } else {
            out.push((p.clone(), fs::read(&p).unwrap()));
        }
    }
    out.sort();
    out
}

#[test]
fn finds_an_ollama_model_with_its_projector() {
    let pc = Pc::new();
    let config = serde_json::json!({ "model_type": "8.0B", "file_type": "Q6_K" });
    let json = serde_json::json!({
        "config": pc.layer("config", 9, config.to_string().as_bytes()),
        "layers": [
            pc.layer("model", 1, &chat_model("qwen3vl")),
            pc.layer("projector", 2, &projector()),
            pc.layer("template", 3, b"{{ .Prompt }}"),
        ],
    });
    pc.manifest_json(&format!("{LIBRARY}/qwen3-vl/8b"), &json);
    let m = pc.one();
    assert_eq!((m.source, m.problem), (Source::Ollama, None));
    assert_eq!(m.model.name, "qwen3-vl:8b");
    assert_eq!(m.model.features, ["chat", "tools", "vision"]);
    assert_eq!(m.model.variants[0].label, "Q6_K · Ollama");
    assert_eq!(m.model.params_b, Some(4.0), "the file knows better");
    let names: Vec<_> = m.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(names, ["model.gguf", "mmproj.gguf"]);
    assert!(m.files.iter().all(|f| f.local.is_file()));
    assert!(m.model.variants[0].files[1].is_optional());
}

/// ADR 0074: a drafter comes along, one of another kind is left out.
#[test]
fn finds_the_drafter_of_an_ollama_model() {
    for (arch, expected) in [("dflash", true), ("llama", false)] {
        let pc = Pc::new();
        let draft = gguf(&[("general.architecture", Value::Text(arch))], &[]);
        let layers = [
            pc.layer("model", 1, &chat_model("muse-glimmer")),
            pc.layer("draft", 2, &draft),
        ];
        pc.manifest(&format!("{LIBRARY}/muse-glimmer-1.5/latest"), &layers);
        let m = pc.one();
        assert_eq!(m.problem, None);
        let found = m.files.iter().any(|f| f.path == "dflash.gguf");
        assert_eq!(found, expected, "{arch}");
        let roles = &m.model.variants[0].files;
        assert_eq!(roles.iter().any(|f| f.is_drafter()), expected, "{arch}");
        assert!(!m.model.features.iter().any(|f| f == "vision"));
    }
}

#[test]
fn names_of_ollama_models() {
    let pc = Pc::new();
    let layers = [pc.layer("model", 1, &chat_model("llama"))];
    for path in [
        "manifests/registry.ollama.ai/library/llama3.2/latest",
        "manifests/registry.ollama.ai/someone/tuned/7b",
        "manifests/hf.co/bartowski/Tiny-3B-GGUF/Q8_0",
    ] {
        pc.manifest(path, &layers);
    }
    pc.sync();
    let all: Vec<_> = models(&pc.db)
        .unwrap()
        .into_iter()
        .map(|m| {
            (
                m.model.name.clone(),
                m.model.publisher.clone(),
                m.model.variants[0].label.clone(),
            )
        })
        .collect();
    let row = |a: &str, b: &str, c: &str| (a.to_owned(), b.to_owned(), c.to_owned());
    assert_eq!(
        all,
        [
            row("llama3.2", "", "Q4_K_M · Ollama"),
            row("Tiny-3B", "bartowski", "Q8_0 · Ollama"),
            row("tuned:7b", "someone", "Q4_K_M · Ollama"),
        ]
    );
}

#[test]
fn newer_manifests_win_and_lists_name_the_gguf_version() {
    let pc = Pc::new();
    let old = pc.layer("model", 1, &chat_model("llama"));
    let new = pc.layer("model", 2, &chat_model("qwen3"));
    pc.manifest(&format!("{LIBRARY}/both/latest"), &[old]);
    let child = serde_json::json!({ "layers": [new] }).to_string();
    let child = pc.layer("manifest", 3, child.as_bytes());
    let list = |runner: &str| {
        serde_json::json!({
            "mediaType": "application/vnd.ollama.manifest.list.v2+json",
            "manifests": [
                { "digest": "sha256:00", "runner": "mlx", "format": "safetensors" },
                { "digest": child["digest"], "runner": runner, "format": "gguf" },
            ],
        })
    };
    pc.manifest_json(
        "manifests-v2/ollama.com/library/both/latest",
        &list("llamacpp"),
    );
    pc.manifest_json(
        "manifests-v2/ollama.com/library/mlx-only/latest",
        &list("mlx"),
    );
    assert_eq!(
        pc.found(),
        [
            ("both".into(), None, 1),
            ("mlx-only".into(), Some(Problem::Format), 1)
        ]
    );
    let both = models(&pc.db).unwrap().remove(0);
    assert!(
        both.files[0]
            .local
            .ends_with(format!("sha256-{}", "02".repeat(32)))
    );
}

#[test]
fn says_why_an_ollama_model_cannot_be_used() {
    let pc = Pc::new();
    let good = pc.layer("model", 1, &chat_model("llama"));
    let packed = gguf(
        &[
            ("general.architecture", Value::Text("gemma3")),
            ("tokenizer.chat_template", Value::Text("x")),
        ],
        &["blk.0.weight", "v.blk.0.weight"],
    );
    let bare = gguf(&[("general.architecture", Value::Text("gptoss"))], &["a"]);
    let mut short = pc.layer("model", 4, b"GGUF");
    short["size"] = 1000.into();
    let mut gone = good.clone();
    gone["digest"] = format!("sha256:{}", "ff".repeat(32)).into();
    let mut outside = good.clone();
    outside["digest"] = "sha256:../../../secret".into();
    let cases = [
        ("adapter", vec![good.clone(), pc.layer("adapter", 5, b"x")]),
        ("bare", vec![pc.layer("model", 3, &bare)]),
        ("gone", vec![gone]),
        ("outside", vec![outside]),
        ("packed", vec![pc.layer("model", 2, &packed)]),
        (
            "rubbish",
            vec![pc.layer("model", 6, b"this is not a model")],
        ),
        ("short", vec![short]),
        (
            "split",
            vec![good.clone(), pc.layer("model", 7, &chat_model("llama"))],
        ),
        ("tensors", vec![pc.layer("tensor", 8, b"x")]),
        // A cloud model has no files at all, so there is nothing to show.
        ("cloud", vec![]),
    ];
    for (name, layers) in &cases {
        pc.manifest(&format!("{LIBRARY}/{name}/latest"), layers);
    }
    Pc::write(
        &pc.ollama().join(LIBRARY).join("broken").join("latest"),
        b"{",
    );
    let problems: Vec<_> = pc
        .found()
        .into_iter()
        .map(|(n, p, _)| (n, p.unwrap()))
        .collect();
    use Problem::*;
    let expected = [
        ("adapter", Unsupported),
        ("bare", NoTemplate),
        ("gone", Incomplete),
        ("outside", Incomplete),
        ("packed", Unsupported),
        ("rubbish", Unreadable),
        ("short", Incomplete),
        ("split", Unsupported),
        ("tensors", Format),
    ];
    assert_eq!(problems, expected.map(|(n, p)| (n.to_owned(), p)));
    // None of them can be picked anywhere.
    assert!(pc.db.installed_files().unwrap().is_empty());
}

#[test]
fn finds_lm_studio_models_split_files_and_projectors() {
    let pc = Pc::new();
    pc.lm_file("qwen/VL-4B-GGUF/VL-4B-Q4_K_M.gguf", &chat_model("qwen3vl"));
    pc.lm_file(
        "qwen/VL-4B-GGUF/VL-4B-UD-Q8_K_XL.gguf",
        &chat_model("qwen3vl"),
    );
    pc.lm_file("qwen/VL-4B-GGUF/mmproj-VL-4B-BF16.gguf", &projector());
    pc.lm_file("qwen/VL-4B-GGUF/mmproj-VL-4B-F16.gguf", &projector());
    // Only the first part of a split model carries the metadata.
    let rest = gguf(&[("split.no", Value::U32(1))], &["blk.9.weight"]);
    pc.lm_file(
        "big/Split/Q4/Split-Q4_0-00001-of-00002.gguf",
        &chat_model("llama"),
    );
    pc.lm_file("big/Split/Q4/Split-Q4_0-00002-of-00002.gguf", &rest);
    pc.lm_file("big/Half/Half-00001-of-00003.gguf", &chat_model("llama"));
    pc.lm_file("mlx/Some-MLX/model.safetensors", b"12345");
    pc.lm_file("mlx/Some-MLX/config.json", b"{}");
    pc.lm_file("qwen/VL-4B-GGUF/._VL-4B-Q4_K_M.gguf", b"macOS leftovers");
    pc.lm_file("qwen/VL-4B-GGUF/VL-4B-Q6_K.gguf.part", b"GGUF");
    assert_eq!(
        pc.found(),
        [
            ("Half".into(), Some(Problem::Incomplete), 1),
            ("Some-MLX".into(), Some(Problem::Format), 1),
            ("Split-Q4_0".into(), None, 2),
            ("VL-4B-Q4_K_M".into(), None, 2),
            ("VL-4B-UD-Q8_K_XL".into(), None, 2),
        ]
    );
    let all = models(&pc.db).unwrap();
    assert_eq!(all[3].files[1].path, "mmproj-VL-4B-F16.gguf");
    assert_eq!(all[3].model.publisher, "qwen");
    assert_eq!(all[4].model.variants[0].label, "UD-Q8_K_XL · LM Studio");
    assert!(all[2].files[0].path.contains("-00001-of-"), "opened first");
}

#[test]
fn a_split_model_with_an_ngram_table_marks_it() {
    let pc = Pc::new();
    pc.lm_file("q/Q4/Q4-00001-of-00002.gguf", &chat_model("qwen4exp"));
    let table = gguf(&[], &["per_layer_token_embd.weight"]);
    pc.lm_file("q/Q4/Q4-00002-of-00002.gguf", &table);
    let m = pc.one();
    assert_eq!(m.problem, None);
    assert!(m.model.variants[0].files[1].is_ngram_table());
}

#[test]
fn embedding_models_are_counted_not_listed() {
    let pc = Pc::new();
    let embed = gguf(
        &[
            ("general.architecture", Value::Text("nomic-bert")),
            ("nomic-bert.pooling_type", Value::U32(1)),
        ],
        &["a"],
    );
    pc.lm_file("nomic/embed/embed.gguf", &embed);
    pc.manifest(
        &format!("{LIBRARY}/embed/latest"),
        &[pc.layer("model", 1, &embed)],
    );
    let report = pc.sync();
    assert!(models(&pc.db).unwrap().is_empty());
    for s in &report.sources {
        assert_eq!((s.models, s.skipped, s.folders.len()), (0, 1, 1), "{s:?}");
    }
}

#[test]
fn follows_what_the_other_program_adds_and_removes() {
    let pc = Pc::new();
    assert!(!pc.sync().changed, "no programs, no models");
    pc.lm_file("a/A/A.gguf", &chat_model("llama"));
    assert!(pc.sync().changed);
    assert!(!pc.sync().changed, "nothing new");
    let id = models(&pc.db).unwrap()[0].model.id.clone();
    let catalog = Catalog::embedded().unwrap();
    let library = Library::new(&catalog, &pc.db);
    library.set_default(&id, CUSTOM_VARIANT).unwrap();
    let view = pc.view(&catalog, &id).unwrap();
    assert_eq!(view.variants[0].state, VariantState::Installed);
    assert_eq!(view.external.map(|e| e.source), Some(Source::LmStudio));

    // A file replaced by another one is read again.
    pc.lm_file("a/A/A.gguf", b"GGUF, but damaged");
    assert!(pc.sync().changed);
    let view = pc.view(&catalog, &id).unwrap();
    assert_eq!(view.variants[0].state, VariantState::NotInstalled);
    assert_eq!(
        view.external.and_then(|e| e.problem),
        Some(Problem::Unreadable)
    );

    fs::remove_dir_all(pc.lm_studio().join("a")).unwrap();
    assert!(pc.sync().changed);
    assert!(pc.view(&catalog, &id).is_none());
    assert!(pc.db.installed_files().unwrap().is_empty());

    // Back again (a disk that was unplugged): the same id and still the default.
    pc.lm_file("a/A/A.gguf", &chat_model("llama"));
    pc.sync();
    let view = pc.view(&catalog, &id).unwrap();
    assert_eq!(view.default_variant.as_deref(), Some(CUSTOM_VARIANT));

    // Turned off in the settings.
    assert!(sync(&pc.db, None).unwrap().changed);
    assert!(pc.view(&catalog, &id).is_none());
}

#[test]
fn removing_only_hides_and_never_touches_the_files() {
    let pc = Pc::new();
    pc.lm_file("a/A/A-Q4_0.gguf", &chat_model("llama"));
    pc.lm_file("a/A/mmproj-A.gguf", &projector());
    pc.manifest(
        &format!("{LIBRARY}/b/latest"),
        &[pc.layer("model", 1, &chat_model("llama"))],
    );
    let before = snapshot(pc.dir.path());
    pc.sync();
    let catalog = Catalog::embedded().unwrap();
    let library = Library::new(&catalog, &pc.db);
    let own_db = std::sync::Arc::new(Db::open_in_memory().unwrap());
    let downloads = DownloadManager::new(
        own_db,
        std::sync::Arc::new(NoEvents),
        DownloadConfig::default(),
    )
    .unwrap();
    let ids: Vec<_> = models(&pc.db)
        .unwrap()
        .into_iter()
        .map(|m| m.model.id)
        .collect();
    assert_eq!(ids.len(), 2);
    // Even when Lubito's own data folder is the folder of the other program.
    let data_dir = pc.dir.path().join(".lmstudio");
    library.set_default(&ids[0], CUSTOM_VARIANT).unwrap();
    library
        .delete_variant(&downloads, &ids[0], CUSTOM_VARIANT, Some(&data_dir))
        .unwrap();
    library
        .remove_custom(&downloads, &ids[1], Some(&data_dir))
        .unwrap();
    assert!(matches!(
        library.plan(&ids[0], CUSTOM_VARIANT, &data_dir),
        Err(LibraryError::External(_))
    ));
    assert!(models(&pc.db).unwrap().is_empty());
    assert!(pc.db.installed_files().unwrap().is_empty());
    assert!(pc.db.default_models().unwrap().is_empty());

    // Hidden models stay hidden after the next scan, until shown again.
    let report = pc.sync();
    assert_eq!(report.sources.iter().map(|s| s.hidden).sum::<usize>(), 2);
    assert!(models(&pc.db).unwrap().is_empty());
    show_all(&pc.db).unwrap();
    assert_eq!(models(&pc.db).unwrap().len(), 2);
    assert_eq!(pc.db.installed_files().unwrap().len(), 3);
    assert_eq!(snapshot(pc.dir.path()), before);
}

#[test]
fn quantisation_and_parameters_from_names() {
    for (name, quant) in [
        ("Qwen3-4B-Q4_K_M", Some("Q4_K_M")),
        ("Qwen3-4B-UD-IQ2_XXS", Some("UD-IQ2_XXS")),
        ("model.f16", Some("F16")),
        ("gpt-oss-20b-MXFP4", Some("MXFP4")),
        ("Qwen3-4B", None),
    ] {
        assert_eq!(quant_in_name(name).as_deref(), quant, "{name}");
    }
    assert_eq!(params_of("35B-A3B"), (Some(35.0), Some(3.0)));
    assert_eq!(params_of("500M"), (Some(0.5), None));
    assert_eq!(params_of(""), (None, None));
    assert_eq!(params_of("8x7B"), (None, None));
}
