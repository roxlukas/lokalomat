# ADR 0044: Full set of model parameters in the chat Inspector

- Status: accepted (owner, 2026-12-01)
- Date: 2026-12-01

## Context

ADR 0036 gave the chat Inspector four knobs: temperature, top-p, top-k and GPU
layers. The owner asked for at least what LM Studio's "Model Parameters" panel offers,
grouped the same way into collapsible sections: Preset, System Prompt, Reasoning,
Settings, Sampling, Structured Output, Speculative Decoding and Conversation Notes.
`llama-server` (b12110) supports all of them: through the request body or through
launch arguments.

## Decision

1. **Still defaults of the model variant** (`model_settings.params`, JSON). New fields
   default to Auto, so old rows read unchanged and no migration is needed for them.
   There are three kinds of values (`lokalsi_core::model_params`):
   - **Sampling.** These fill every chat and completion, like ADR 0036: `temperature`,
     `top_p`, `top_k`, `min_p`, `repeat_penalty`, `presence_penalty` and `max_tokens`
     ("Limit response length").
   - **Conversation.** These apply only to the desktop chat (`ChatParams::with_chat_defaults`),
     so pipelines, agents and the phone are not changed behind their back:
     - system prompt;
     - stop strings;
     - reasoning budget (`reasoning_budget_tokens`; empty means unrestricted);
     - structured output (JSON schema → `response_format` `json_schema`);
     - context overflow.
   - **Load.** These are `llama-server` arguments, and changing one reloads the model:
     - GPU layers (`-ngl`);
     - CPU threads (`-t`);
     - draft model with `--spec-type draft-simple` (`-md` alone turns drafting on only
       when the draft's GGUF names a type);
     - `--spec-draft-p-min` / `-n-min` / `-n-max`.

     `EngineService` compares them as `LaunchExtras`.
2. **System prompt.** It is sent as the first message when the conversation has none.
   The token count under the field is the estimate from ADR 0041 (`chars / 3.5`).
3. **Context overflow.** Choices:
   - **Stop at limit**: Auto, as before ("context full").
   - **Truncate middle**: keep the system prompt, the first turn and the current turn.
   - **Rolling window**: keep the system prompt and the current turn.

   When `llama-server` answers `exceed_context_size_error`, `trim_history` drops whole
   old turns, about a quarter of the droppable text at a time, and the request is sent
   again (at most 8 times). There is no tokenizer in the app, so the engine's error is
   the signal. Overflow while the answer is being generated is not handled:
   `--context-shift` stays off and the answer ends with `length`.
4. **Structured output turns the tools off** for that chat, because `llama-server`
   refuses a JSON schema together with tools.
5. **Presets** (`param_presets`, migration 12) are named copies of all the values and are
   shared by every model. Applying one copies its values into the model and remembers
   `preset_id`. The UI marks the preset as changed when the values differ. The preset
   menu offers: save changes, rename, delete.
6. **Draft models** offered for speculative decoding:
   - installed chat variants with the same vocabulary (`tokenizer.ggml.model` and the
     number of tokens, read by `gguf::tokenizer_signature`);
   - a smaller memory estimate than the main model, smallest first.

   The VRAM scheduler adds the draft file's size. LM Studio colours the accepted draft
   tokens one by one, but `llama-server` does not report which tokens were accepted. It
   only gives `timings.draft_n` / `draft_n_accepted` for the whole answer. These counts
   are stored on the message (`draft_n`, `draft_accepted`, migration 12). "Show
   accepted draft tokens" shows them under the answer as a share.
7. **Conversation notes** (`sessions.notes`, migration 12) are the user's own notes for a
   conversation and are never sent to the model.
8. **Layout.** Each group is a collapsible section (`InspectorSection.svelte`), and its
   open state is remembered.
   - Basic mode shows the response style (ADR 0036), the system prompt and the notes.
   - Expert mode shows every section in LM Studio's order: Preset, System prompt,
     Reasoning, Settings (temperature, response limit, context overflow, stop strings,
     CPU threads, GPU layers), Sampling, Structured output, Speculative decoding and
     Notes.

## Consequences

- A model with a system prompt or a schema behaves differently in the desktop chat than
  through the local server, which keeps the client's own request (ADR 0025), and the
  phone, which gets sampling only.
- Trimming hides old turns from the model without telling it. The ring (ADR 0041) shows
  the shorter prompt after the answer.
- Pro's own Inspector sections (image, audio) can reuse `InspectorSection.svelte` after
  the next vendor bump.
