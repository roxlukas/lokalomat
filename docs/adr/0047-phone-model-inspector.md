# ADR 0047: Inspector of the model on the phone (Basic / Expert)

- Status: accepted (owner asked for it on 2026-12-02)
- Date: 2026-12-02

## Context

The chat on the phone's own model (ADR 0038) used the model file's defaults: the
`localllm` plugin passed no sampling values, no system prompt and no load options to
LiteRT-LM. The computer lets the user set the chat model's values in the Inspector,
with a Basic and an Expert view (ADR 0036, 0044). The owner wants the same on the
phone: Basic like on the computer, and Expert with everything LiteRT-LM can change.

What LiteRT-LM 0.20.0 (`litertlm-android`, Kotlin API `Config.kt`, `Conversation.kt`,
`ModelInfo.kt`) lets an app change:

| Where | Values |
|---|---|
| `EngineConfig` (load) | backend CPU/GPU, CPU `threadCount`, `maxNumTokens` (context) |
| `ConversationConfig` | `systemInstruction`, `samplerConfig` (top-k, top-p, temperature, seed), `chatTemplate`, `enableResponseFormat`, `speculativeDecodingConfig` (mode, lenience) |
| `sendMessageAsync` (per answer) | repetition / presence / frequency penalty with a window, no-repeat n-gram with a window, suppressed token ids, `maxOutputToken`, `thinkingConfig` (on/off, budget), `responseFormat` (JSON schema) |
| `ModelInfo` (read) | default temperature / top-k / top-p, thinking support, speculative decoding support, max context |

## Decision

1. **Where.** Settings on the phone gets an **Inspector** section below "Models on the
   phone" (only where the phone can run a model). A Basic / Expert switch sits at its top;
   the choice is kept on the phone.
2. **Basic** = the computer's Basic: response style (precise / balanced / creative, the same
   temperatures as `STYLE_TEMPERATURE`) and the instructions for the model.
3. **Expert** = everything in the table above except tools, LoRA, vision/audio, extra
   template context and activation data type (not used by the phone chat). Every number has
   "Auto" (= the model file's default); the technical name and range are shown in small text
   under each value, as the phone has no hover tooltips.
4. **Scope.** One set of values for every model on the phone, in `localStorage`
   (`lokalsi.mobile.local.params`). The computer keeps values per model; the phone has only
   a few models and one is loaded at a time, so one set is simpler.
5. **Plugin.** `load` takes `threads` and `contextTokens` and answers with the model file's
   facts (`ModelInfo`); the page keeps them per model so Expert starts sliders at the model's
   own values and warns when the chosen model cannot think or guess words. `generate` takes
   `params`. A change of backend, threads or context loads the model again before the next
   answer.
6. **LiteRT-LM limits.** `SamplerConfig` needs top-k, top-p and temperature together: a value
   left on Auto comes from the model file, then from llama.cpp's usual default (40 / 0.95 / 0.8).
   Top-k must be ≥ 1 and the repetition penalty ≥ 1, so the sliders start there. Thinking and
   speculative decoding are passed only to a model that supports them.

## Consequences

- The chat with a paired computer is unchanged: the computer's own Inspector still applies.
- Desktop and phone share the Basic styles and their texts; the Expert values have their own
  keys (`mobile.inspector.*`) because LiteRT-LM's names and ranges differ from llama.cpp's.
- No min-p, mirostat or typical-p on the phone: LiteRT-LM has no such sampler.
