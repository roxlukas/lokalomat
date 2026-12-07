# ADR 0058: Models on the server like LM Studio, and the Qwen4 n-gram table

- Status: proposed
- Date: 2026-12-06

## Context

1. The Serwer view (ADR 0025) showed only finished requests. While an agent waited
   nobody could tell whether the model was loading, reading a long prompt or writing.
   LM Studio shows each loaded model with `LOADING`, `READY`, `PROMPT_PROCESSING`
   and `GENERATING`.
2. The product owner asked for Qwen4 35B-A3B in "IQ4_K_XS". That quant does not exist.
   The closest one is Unsloth's `UD-IQ4_XS`. Qwen4 has an n-gram embedding table
   (`per_layer_token_embd`, about 20.5 B values). Unsloth ships it as the second shard
   of a split GGUF (IQ4_NL, 11.5 GB). A token reads only a few rows of it. Tongyi Lab
   designed it to stay off the graphics card, either in RAM or read from the SSD.

## Decision

### Models on the server

- `EngineService::slot_view()` reports what a llama.cpp slot holds: the model being
  loaded (`loading`), or the loaded one.
- The local server tracks every proxied request: `waiting` (queue, engine, model load),
  then `prompt`, then `generating` with a token count.
  - Streamed answers: `SseCounter` counts SSE events that carry text, reasoning or tool
    calls. One `llama-server` event is one token. The last event's
    `timings.predicted_n` and `predicted_per_second` correct the count and speed.
  - Whole answers: `GET /slots` every 500 ms (`next_token.n_decoded` of the busy slot;
    on by default, `--no-slots` turns it off). A build without it gives no live count.
- `OpenAiServer::board()` joins both into cards (`server_board`). The view polls them
  every 500 ms while it is open. Status names are translated; the LM Studio name is in
  the tooltip. Speed is tokens after the first one, over the time since it.
- The last answer's tokens and speed stay on the card while the model is ready.
- No prompt or answer content is read or kept. Only event shapes are counted.

### N-gram table

- New file role `ngram` (`ROLE_NGRAM`). It is required: the model does not load without
  it. It is left out of `memory_estimate_mb` (`Variant::memory_size`, also used by
  `catalog-sync`) and out of the bytes read per token (`weights_size`).
- Both shards go into the variant folder under their own names. llama.cpp opens the
  second one next to the first.
- `LoadRequest::ngram_table` adds `-ot per_layer_token_embd=CPU` and `--lazy-mode`:
  - `off` (whole table in RAM) when at least 32 GB of RAM is free at load
    (`NGRAM_RAM_MIN_MB`, the owner's threshold);
  - `on` (rows read from the disk on demand, needs mmap) otherwise, or when free RAM
    cannot be read.
- While the same model stays loaded its placement stays too. A table read into RAM
  lowers free RAM, and measuring again would reload it onto the disk.

## Consequences

- `--lazy-mode` and Qwen4 (ggml-org/llama.cpp#33626) need a newer llama.cpp, so the
  engine moves from `b12110` (v0.9.0) to `b12977` (v1.1.1, the release that adds Qwen4).
  Its README still lists every flag we pass (`-md` is now an alias of
  `--spec-draft-model`), and `/slots` is on by default. The CUDA 13 builds move from
  13.4 to 13.5; the driver minimum stays 580. Installed engines show an update.
  Other models get no new flags.
- `LoadRequest` has a new field: code that builds one (also in lokalomat-pro) must set it.
- Not verified by running the model: the GPU was busy with a Qwen4 benchmark. Unit tests
  cover the flags, the token counter, the `/slots` parser and the cards.
