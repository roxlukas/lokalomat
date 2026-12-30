# ADR 0067: MoE experts in RAM with a GPU cache

- Status: accepted
- Date: 2026-12-21

## Context

The catalog's mixture-of-experts models (tag `moe`: Qwen4 35B-A3B, Qwen3.6/3.5
35B-A3B, Gemma 4 26B-A4B, Inkling 2 Mini, Ornith 1.5, Qwen3 30B-A3B, GLM 4.7 Flash)
need 18–32 GB. On a smaller card llama.cpp moves whole layers to RAM (`-ngl` from the
Inspector, or `--fit` when the engine decides). Most of a MoE model is its experts,
and a token uses only a few of them, so keeping the experts in RAM and attention,
the shared layers and the KV cache on the card is much faster.

llama.cpp b13563 (engine v1.2.0) offers three ways:

- `-cmoe` / `-ot "\.ffn_(up|down|gate|gate_up)_(ch|)exps=CPU"`: all experts in RAM;
- `-ncmoe N`: the experts of the first N layers in RAM; N must be worked out per card;
- `--moe-cache-fit` (ggml-org/llama.cpp#34318, merged 2026-12-17): when the model does
  not fit the free VRAM (minus `--fit-target`, 1 GB by default), all experts go to RAM
  and a cache of the busy ones fills the free VRAM (`--moe-cache-mib`). It also picks
  `-ub`/`-b`, `--load-mode` and threads. A model that fits, a dense model or a
  machine without a GPU is left as it is.

Two catches, both checked on b13563:

- Any `-ot` rule counts as the user's placement: `--moe-cache-fit` then moves no
  experts, and `--fit` gives up altogether ("tensor_buft_overrides already set by
  user, abort"). Qwen4 always has the n-gram rule (`-ot per_layer_token_embd=CPU`,
  ADR 0058), so on Auto it loaded all 19 GB onto the card whatever its size.
- `--moe-cache-fit` is not in v1.1.1 (b12977): an unknown flag stops `llama-server`.

### Measurements

the main test PC (RTX 3090 24 GB, 64 GB RAM, Core i5-11400F, llama.cpp uses 6 threads), Qwen4 35B-A3B UD-IQ4_XS, n-gram
table in RAM, `-c 16384`, q8_0 KV, b13563. A smaller card is stood in for by
`--fit-target` (the margin that leaves that much VRAM) and by a matching `-ngl`/`-ncmoe`.
Prompt: the first 14 kB of `PRD.md` (4 655 tokens), then 256 tokens; a second short
prompt gives the same decode speeds within ±10%.

| VRAM of the model | placement | prompt t/s | decode t/s |
|---|---|---|---|
| 19.3 GB (whole) | all on the card | 1 672 | 106 |
| 6.4 GB | `-ngl 14` (today's Inspector way) | 319 | 12 |
| 6.1 GB | `-ncmoe 32` | 362 | 40 |
| 2.8 GB | all experts in RAM, no cache | 311 | 31 |
| 6.3 GB | experts in RAM + `--moe-cache-fit` (cache 1.8 GB) | 1 649 | 69 |
| 8.3 GB | experts in RAM + `--moe-cache-fit` (cache 3.8 GB) | 1 810 | 77 |
| 12.4 GB | experts in RAM + `--moe-cache-fit` (cache 7.9 GB) | 2 312 | 85 |

On an 8 GB card the cache gives about 6× the decode speed of `-ngl` and 5× the
prompt speed. It used 200–300 MB more than the margin allows, which the default
1 GB margin covers. With experts in RAM it picks `--load-mode dio`: the file is read
from the disk at every load (70 s on the main test PC's HDD instead of 10 s from the page cache).

## Decision

1. `LaunchExtras::moe` (`MoePlacement`, `crates/engines/src/llama.rs`):
   - `Fit` → `--moe-cache-fit`: llama.cpp decides itself from free VRAM;
   - `ExpertsInRam` → `-ot <llama.cpp's -cmoe pattern> --moe-cache-fit`: the app moves
     the experts, llama.cpp sizes the cache. llama.cpp appends every `-ot`, so this
     works next to the n-gram rule.
2. `service::moe_placement` picks it. Only when all hold:
   - the model has the catalog tag `moe` (`LoadRequest::moe`; dense models are unchanged);
   - GPU layers are on Auto in the Inspector (an `-ngl` the user set is kept as is);
   - the installed engine is at least v1.2.0 (`MOE_CACHE_FIT_MIN_ENGINE`); an older one
     gets no new flag.
   A model with an n-gram table gets `ExpertsInRam` when its weights and the smallest
   window do not fit the GPU budget (`service::weights_fit`, the same arithmetic as
   `ctx_plan_measured`, `LoadRequest::weights_fit_gpu`), otherwise nothing. Every
   other MoE model gets `Fit`.
3. The placement is logged at load (`MoE experts: llama.cpp sizes the GPU cache`);
   llama.cpp writes what it picked to `engine-llama-cpp.log` (`common_moe_cache_fit`).
   No new UI: Basic users get it by itself, Expert users still have `-ngl`.

## Consequences

- MoE models on cards smaller than the model become usable (about 70–85 tok/s
  instead of about 12 on the main test PC).
- The context window is still planned as if the whole model were on the card, so a
  small card keeps a small window although the experts free most of the VRAM. A plan
  that counts only the non-expert weights is a possible follow-up.
- `--moe-cache-cpu-share` is not set (llama.cpp's own advice: it depends on the
  machine). The GPU cache takes the free VRAM, so the scheduler's estimate of the
  model's VRAM stays the catalog's.
- The feature waits for engine v1.2.0 (b13563) in `catalog/engines/llama-cpp.json`.
  Setting `min_engine_version: "v1.2.0"` on the MoE models would update older engines
  on their next load (ADR 0059); not done here, the engine update itself offers it.
- `LoadRequest` has two new fields (`moe`, `weights_fit_gpu`): code that builds one
  (also in lokalomat-pro, if it does) must set them.
