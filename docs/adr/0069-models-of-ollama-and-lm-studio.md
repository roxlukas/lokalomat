# ADR 0069: models of Ollama and LM Studio, used where they are

- Status: accepted
- Date: 2026-12-28

## Context

Many users already have tens of GB of models from Ollama or LM Studio. The product
owner asked for Lubito to use them. Downloading them again wastes disk and time, and
talking to the other program's server would make Lubito depend on it running, with its
own context window, tools and memory rules.

## Decision

Lubito reads the model folders of both programs and runs the GGUF files with its own
llama.cpp, from where they are (`crates/core/src/external`).

**Read-only.** Lubito never writes, moves, renames or deletes anything in these
folders. "Hide" on such a model writes its id to `external_hidden` and nothing else;
`Library::delete_variant` and `remove_custom` do the same when they get such an id.
Files get `model_files` rows with the source `external`.

### Where the folders are

| Program | Order |
| --- | --- |
| Ollama | folder chosen in the Ollama app (its `db.sqlite`, `settings.models`), `OLLAMA_MODELS`, `OLLAMA_MODELS` in the systemd unit and its drop-ins, `~/.ollama/models`, `/usr/share/ollama/.ollama/models` |
| LM Studio | `downloadsFolder` in `<home>/settings.json`, else `<home>/models`; `<home>` is what `~/.lmstudio-home-pointer` says, else `~/.cache/lm-studio` when it exists, else `~/.lmstudio` |

All Ollama folders that exist are read; the first one with a name wins. A folder
chosen in Lubito (Expert) replaces the found ones. Ollama's database is opened
read-only, as immutable when the app is closed, so that SQLite leaves no files next to
it. LM Studio's `settings.json` also holds tokens: only `downloadsFolder` is taken out
of it and the file is never logged.

### What is read

- **Ollama**: `manifests-v2/` before `manifests/` (the same name can be in both);
  a manifest list gives its `llamacpp` or `ggml` version. Files are
  `blobs/sha256-<hex>`, without an extension, so the library gives them the names
  `model.gguf` and `mmproj.gguf`. Only a real sha256 becomes a path.
- **LM Studio**: `publisher/model/*.gguf`. Parts `-00001-of-0000N` are one model, a
  file with `mmproj` in its name is the projector (closest name, then F16).
- The GGUF header of every file (`gguf::summary`): architecture, quantisation, chat
  template, tools, tensor names. Headers are cached by path, size and date.
- Models that do not chat (embeddings, drafters) are left out and counted.

The scan runs at the start, when the window gets the focus (at most every 30 s), when
the Models view opens, after a change in the settings, and when the file of a chosen
model is gone.

### Models that do not work

They are listed with the reason, cannot be chosen, and have no `model_files` rows:

| Problem | Cause |
| --- | --- |
| `unsupported` | vision, audio or MTP tensors inside the model file, or an architecture name only Ollama uses; an adapter; a model in several blobs |
| `no_template` | no chat template in the file (Ollama keeps its own, in a different language) |
| `format` | MLX / safetensors |
| `incomplete` | missing or cut files |
| `unreadable` | not a GGUF file, or damaged |

The first row matters most. Ollama packs its own versions of several models for its
own engine. Checked with llama-server b13563 on real files: gemma3, gemma4,
ministral-3, qwen3-vl, qwen3.5, deepseek-ocr and glm-4.7-flash from Ollama do not load.

The header does not tell everything: gemma3n and lfm2.5-thinking look right and still
fail. `llama::StartError::Unsupported` recognises these messages in the engine's log
and gives the error `model_unsupported` ("Lubito can't run this model").

### In the app

- Basic: a tab "From other apps" in Models, shown when there is something in it, and a
  switch in the settings. Expert: the two folders in the settings.
- The variant label ends with the program (`Q4_K_M · Ollama`), so the model lists of
  the chat, the server and the phone say where a model comes from without changes.
- They come last in every list: a model of the catalog is preferred when no default is
  set. A default stays set while its model is away, and another model is used.
- The engine is not installed because of them before the first-run wizard is finished.

### Checked

the main test PC (Windows 11), Ollama 0.40.26 with its models in `D:\models` (a folder set in
the Ollama app) and LM Studio in `D:\AI\lmstudio`, engine on the CPU, with
`cargo run -p lokalsi-engines --example external_models`:

- 75 models listed (73 from Ollama, 2 from LM Studio), 17 embedding models left out,
  19 listed with a reason. First scan 1.7 s, the next ones 0.2 s.
- An answer from llama3.2 (Ollama), Qwen3-4B (LM Studio) and lfm3-vl (Ollama, with a
  picture and the projector from a blob without an extension).
- gemma3 and gemma3n, loaded on purpose, gave `model_unsupported`.
- The same in the built app with a scratch home: the list, chats with llama3.2 and
  Qwen3-4B, hiding and showing, and a clear error for a model deleted (from a copied
  folder) just before the question.
- No file in the two libraries had a different size or date afterwards.

Only covered by tests with small made-up files: split models, LM Studio projectors,
manifest lists, MLX. Not run on macOS and Linux.

## Consequences

- No second copy on the disk and no second download.
- While Lubito has a model loaded, Windows locks its file, so `ollama rm` or LM Studio
  may fail to delete it until Lubito unloads it.
- Models Ollama packed for its own engine stay unusable; the same model from Lubito's
  catalog or Hugging Face works.
- Go templates, parameters and system prompts from Ollama's manifests are not used.
- Draft layers of Ollama are ignored, and these models are not offered as draft models
  (reading dozens of vocabularies takes too long).
- A single-file Qwen4 counts its n-gram table as GPU memory (ADR 0058 needs a split file).
- An unknown architecture does not trigger an engine update (ADR 0059 works from the
  catalog's `min_engine_version`).
