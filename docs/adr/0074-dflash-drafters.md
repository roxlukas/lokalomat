# ADR 0074: DFlash drafters that come with a model

- Status: accepted
- Date: 2026-12-28

## Context

The product owner measured 69 t/s for Muse Glimmer 1.5 30B in Ollama and about 45 t/s in
Lubito, on the same card with the same model file (same sha256). Ollama also loads the
model's DFlash2 drafter, a small model that guesses the next tokens while the large one
only checks them. Lubito had speculative decoding only as an Inspector choice (ADR 0044),
for a plain smaller model.

### Measurements

RTX 3090 24 GB, llama.cpp b13563 (engine v1.2.0), `-c 32768`, f16 KV, projector loaded,
700 tokens, temperature 1, one run per row:

| drafter | Polish text, t/s | Python code, t/s |
|---|---|---|
| none | 41 | 40 |
| DFlash2, 3 tokens (engine default) | 59 | 67 |
| DFlash2, 4 tokens | 68 | 82 |
| DFlash2, 6 tokens | 58 | 98 |
| DFlash2, 8 tokens | 52 | 90 |

The drafter took about 2.4 GB of GPU memory: a 1.8 GB file and about 620 MB of buffers.
More tokens at a time help code and hurt Polish text, where fewer guesses are right.

## Decision

1. **Catalog role `drafter`** (`ROLE_DRAFTER`). The file is downloaded with the model. It is
   optional like the vision projector: an installed model works without it, also while it
   downloads. The Models view offers "Pobierz przyspieszenie" where the graphics card has
   room for it. It is not part of `memory_estimate_mb`, so the
   model is recommended on the same computers as before.
2. **On by itself when it fits** (`service::plan_drafter`): next to the weights and the whole
   context window, the user's or the automatic one. Otherwise the model loads without it.
   Layers in RAM or a smaller window would cost more than the drafter gives. The automatic
   window is worked out from what is left. Never on a computer without a graphics card:
   there it was not measured.
3. **Launch**: `-md <file> --spec-draft-n-max 4`, without `--spec-type`: the file names its
   type and llama.cpp reads it. It needs engine v1.2.0 (`DRAFTER_MIN_ENGINE`); an older one
   loads the model without the drafter.
4. **A draft model chosen in the Inspector wins.** The empty choice there is now called
   "Automatycznie".
5. **The drafter never stops the model.** Before the start Lubito compares the need with the
   memory that is free on an NVIDIA card now, because llama.cpp fits the model without
   counting the drafter. When the engine still stops with the drafter (too little memory,
   damaged file), it starts once more without it.
6. **No reload only for the drafter**: the chat and the local server weigh it with different
   windows, so a loaded model stays as it is. A drafter downloaded later is the exception.
7. **Models of Ollama** (ADR 0069): the `image.draft` layer is used when it is DFlash.

## Consequences

- There is no switch that turns the drafter off.
- LM Studio's drafters are still left out.
- Speeds are checked on CUDA only, not on Metal or Vulkan. Free memory is read on NVIDIA
  cards only; elsewhere the second start is the only protection.
- The speed label in the Models view does not count the drafter in.
