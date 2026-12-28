# ADR 0070: Answers that run out of room, chat window from the reserved memory

- Status: proposed
- Date: 2026-12-28

## Context

The owner asked Muse Glimmer 1.5 30B from the phone for an HTML Tetris. After 162 s the
phone showed only "Coś poszło nie tak. Spróbuj jeszcze raz."

- The engine log: 1046 prompt tokens and 7146 generated ones filled the 8192-token window.
- The app log: one completion, finished without an error, and no second request, so the
  phone's tool loop was not involved.
- The same request replayed twice against the same model and engine build: all 7145
  tokens were reasoning, no text and no tool call, `finish_reason: "length"`.

The computer turned that into `no_result`, a code the phone does not know, so it showed the
generic message. Two related faults: an answer cut in the middle of its text ended as if it
were complete, and a tool call cut in half was run with broken arguments.

The window was 8192 although the app had worked out that 32k fits the RTX 3090: without
tools the automatic window was always 8192, and the phone's path never counted its tools.

## Decision

1. **`answer_cut`.** When the engine stops with `length` (window or answer limit full), the
   phone's stream sends the text and then the error `answer_cut`. The phone keeps the text
   and shows a short message. Tool calls of such an answer are not run.
2. **Desktop chat.** Same rule: the message stays `done` with its text, `error` is
   `answer_cut`, and the chat shows the same sentence under it. It stays in the history, so
   the user can ask the model to go on.
3. **One-shot answers** (`ModeRunner::chat`: pipelines, automations) do not change: a cut
   text is still returned, an empty one is `no_result`.
4. **Automatic chat window.** The catalog's memory estimate sets aside a guessed 8k cache.
   When the cache measured from the model file (ADR 0063) is smaller, the chat takes the
   largest window that fits in that same memory, up to 32k and never above what the
   memory budget allows. Muse Glimmer 1.5 (sliding window in 3 of 4 layers) gets 32k;
   measured on an RTX 3090 it takes about 300 MB more than 8k. A window set in the settings
   still wins.
5. **Keep-alive.** The gateway sends an SSE comment every 15 s while there is nothing to
   send. A tool call goes out only when it is whole: in the replay with 32k (15 077 tokens,
   347 s, a complete document) the phone would hear nothing for 195 s, and it gives up after
   300 s. Phones from before this change skip the comment.
6. "completion finished" in the log names the `finish_reason`.
7. **Answer limit of the phone's stream** (added after a test on a Pixel 8a, 2026-12-28).
   The stream used the limit of one-shot answers, 16 384 tokens plus the length of the
   question, so the Tetris was cut at 16 464 tokens in a half-empty window of 32k. The
   stream now ends only with the window, like the desktop chat; the user sees it being
   written and can stop it. One-shot answers (pipelines, automations, old phones) keep
   their limit, and a limit set in the Inspector still wins.

## Consequences

- No model takes more memory than the scheduler already counts for it, so models that stay
  loaded together still do.
- Dense models, whose real cache is as large as the guess, keep 8k in the chat. Giving
  them more would take memory from other loaded models: a separate decision.
- A phone app from before this change shows its generic message for `answer_cut`, but
  keeps the text.
- An answer limit set in the Inspector also gives the message when it cuts an answer.
