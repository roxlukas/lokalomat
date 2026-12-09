# ADR 0063: KV cache size from the model file, renaming server keys

- Status: accepted
- Date: 2026-12-09

## Context

The server's context choice "Automatycznie (do 64 tys.)" loaded Qwen4 35B-A3B with a
16k window on a 24 GB card (RTX 3090), although agents need the larger window. The
automatic window (ADR 0021, ADR 0028) guesses the f16 KV cache as ~2% of the model's
memory estimate per 1 000 tokens. That guess was measured on dense models (Bielik 11B).
Hybrid models keep a cache only in their attention layers: Qwen4 35B-A3B has 11 of 41,
with 2 KV heads, so it needs ≈22 MB per 1k tokens instead of the guessed ≈470 MB. Small
dense models are the other way round: Qwen3 1.7B needs 112 MB, the guess was 34 MB.

The owner also asked to rename the server's access keys.

## Decision

1. **The KV cache is read from the GGUF file** (`lokalsi_core::gguf::kv_bytes_per_token`):
   attention layers × KV heads × (key + value length) × 2 bytes. Layers without attention
   are left out: `<arch>.attention.recurrent_layers`, else `<arch>.full_attention_interval`
   (every n-th layer has attention). Sliding-window layers are left out when the file
   has `attention.sliding_window_pattern`. Latent attention (`kv_lora_rank`) and a sliding
   window without a pattern give `None`: the old guess is used.
2. **The plan uses it** (`service::ctx_plan_measured`, `measured_kv_per_1k_mb`, cached
   per file) with a 20% margin for buffers that grow with the window. The weights are the
   catalog estimate minus its guessed 8k cache, as for the compact cache before. Chat,
   server, decisions and the desktop chat all use it, so a window that fits is offered
   everywhere and a small dense model no longer gets a window that does not fit.
3. **Keys can be renamed** in the Server view (pencil next to a key): `rename_api_key`,
   `ApiKeys::rename`; the key itself does not change, so programs keep working.

## Consequences

- Qwen4 35B-A3B on a 24 GB card: the server loads with 64k (f16) instead of 16k (q8_0).
- Small dense models may get a smaller automatic window than before; it is the one that
  fits.
- Models whose layout is not modelled behave as before.
