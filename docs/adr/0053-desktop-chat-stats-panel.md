# ADR 0053: Floating stats panel in the desktop chat

- Status: accepted (owner, 2026-12-03)
- Date: 2026-12-03

## Context

The phone chat has a stats panel for the last answer (ADR 0048): writing speed, time to
the first token, reading speed, tokens in → out, memory, the context bar and CPU or GPU.
The owner asked for the same floating panel on the desktop. The desktop chat already
showed tokens per second under an answer (Expert) and the context ring (ADR 0041).

## Decision

1. **The phone's `StatsPanel`, floating over the newest output.**
   - A chart button sits next to the web button in the composer. It shows or hides the panel.
   - The choice persists in `localStorage` as `lokalsi.chat-stats`.
   - The card sits above the command bar, on the right.
   - It works in Basic and Expert alike, like on the phone.
2. **Numbers come from the newest finished answer.** `chatStats.ts` turns the `Message`
   into the phone's `StatsView`.
   - Writing speed is the stored `tokens_per_second`.
   - Tokens in and out, and the context bar, come from `ContextUsage` (ADR 0041).
   - CPU or GPU follows the installed engine build.
   - The memory share is left empty. On the desktop the model's memory is mostly VRAM,
     and the phone's label says "RAM".
3. **New timings without a migration.** `llama-server` reports `timings.prompt_ms`,
   `prompt_per_second` and `predicted_ms`. They and the loaded model's memory estimate are
   added to `ContextUsage`, which is stored as JSON in `messages.context`:
   - `prompt_ms`, `prompt_tps` and `answer_ms`;
   - `memory_mb`.

   These fields are optional (`serde(default)`), so older answers read unchanged and show
   "—" for what they lack. The total time then falls back to `finished_at - created_at`.

## Consequences

- Answers saved before this change show only speed, tokens, context and the total time.
- The first-token time is the engine's prompt time. Loading the model is not included.
