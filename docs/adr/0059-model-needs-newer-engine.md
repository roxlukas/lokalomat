# ADR 0059: A model that needs a newer engine updates it by itself

- Status: proposed
- Date: 2026-12-07

## Context

1. Plug and play (PRD §15) installs an engine when it is missing. An engine that is
   already installed was never updated by itself: the Engines view (Expert) only
   showed "update available".
2. Lokalomat 0.2.15 added Qwen4 35B-A3B (ADR 0058) and moved llama.cpp to v1.1.1
   (b12977), the first build that knows Qwen4. On a computer that had v0.9.0 (b12110),
   the model downloaded fine, but `llama-server` exited with
   `unknown pre-tokenizer type: 'qwen4'`. The local server answered 503
   (`engine_start_failed`) and the chat failed. A Basic user cannot fix that.
3. Updating the engine on every catalogue bump would stop loaded models and download
   ~250 MB at a moment the user did not choose. Only a model that cannot run on the
   old build justifies that.

## Decision

- The model catalogue gets `min_engine_version` per model (e.g. `"v1.1.1"` for Qwen4).
  Versions compare by number (`lokalsi_core::catalog::engine_version_at_least`);
  a part that is not a number counts as 0.
- `LoadRequest.min_engine_version` carries it to the engine service.
  `EngineService::engine_ready(min)` is false when the engine is missing or older.
  `ensure_installed_for(min)` then installs it, or updates it to the catalogue's
  version. It keeps the build the user has (CUDA, Vulkan, CPU) when that build still
  exists, under the same install lock as a first install. The decision slot shares
  the install (ADR 0024).
- Chat and the local server show "Preparing" while it runs, like a first install.
  `ensure_loaded` checks again, for paths that did not prepare the engine (preload,
  decisions).
- When the catalogue's engine is itself older than a model needs, the load fails
  with `EngineError::TooOld` and nothing is downloaded.
- Models without the field behave as before: an installed engine is used as it is.

## Consequences

- Qwen4 works on a computer that still has the old engine; the first answer waits
  for the engine download.
- The update stops every llama.cpp slot, as a manual update does.
- A new model architecture that needs a newer llama.cpp must set `min_engine_version`
  in the same change that bumps `catalog/engines/llama-cpp.json`.
