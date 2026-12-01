# ADR 0046: The phone's chat with the computer streams the answer

- Status: accepted (owner asked for it on 2026-11-25; restored on 2026-12-01)
- Date: 2026-11-25

> Written on 2026-11-25 as ADR 0039, but never reached `main`: its PR
> (roxlukas/lokalomat-archive#41) targeted the phone feature branch and merged there
> 12 seconds after that branch had gone into `main`, and the follow-up commit for points
> 6–8 never had a PR. The number 0039 went to the phone chat list meanwhile, so this
> decision is 0046. Restored on top of the chat list (ADR 0039): pieces go into the open
> chat, which is saved when the answer ends.

## Context

The chat on the phone's own model fills the bubble token by token (ADR 0038). The chat with
a paired computer did not: `POST /v1/chat/completions` was non-streaming, so the phone
showed a spinner until the whole answer was ready. Long answers felt stuck, and stop could
not show what had been written so far.

## Decision

1. **Wire.** `ChatRequest` gets `stream` (default `false`, not sent when `false`).
   - With `stream: true` the computer answers `200 text/event-stream` with OpenAI-style
     chunks (`choices[0].delta.content`), a last chunk that names the model, and
     `data: [DONE]` (`crates/api-gateway/src/sse.rs`).
   - A failure before the first piece is an ordinary JSON HTTP error, the same as in the
     non-streaming call. A failure later ends the stream with
     `data: {"error": "<code>", "detail": "…"}` and no `[DONE]`.
   - Without `stream` nothing changes.
2. **Computer.** `Backend::chat_stream` hands pieces to a sink. The default implementation
   sends the whole answer as one piece, so a backend that cannot stream still works.
   `ModesBackend` streams from llama.cpp (`ModeRunner::chat_stream`, `EngineService::complete_with`)
   and hides reasoning: the engine's separate reasoning field is dropped, and a leading
   `<think>…</think>` is cut by `ThinkFilter` (the same rule as `strip_think` for a whole answer).
3. **Stop.** The phone closes the connection. The gateway ties the answer task to the
   response: dropping it (before or after the first piece) cancels the model, as dropping the
   HTTP stream already does for llama.cpp (PRD §8.1).
4. **Phone.** `Connection::chat_stream` uses the same pinned TLS connection as every call and
   reads the body frame by frame (silence of 5 minutes ends it). The Tauri command `chat_stream`
   sends `token`, `done`, `cancelled` and `error` events through a `Channel`; `chat_cancel` stops it.
5. **Old computers.** A computer from before this ADR ignores `stream` and answers with JSON.
   The phone sees the content type, reads the whole body and shows it as one piece. No version
   check or second request is needed. A new computer with an old phone is the non-streaming path.
6. **Thinking.** When the model starts to reason (the engine's reasoning field, or a leading
   `<think>`), the stream sends one chunk with `"thinking": true` before the first piece. The
   reasoning itself is not sent. The phone shows "Model myśli…" until text arrives. Other OpenAI
   clients ignore the extra field.
7. **Answer limit.** A one-shot answer without its own limit (phone, pipelines) may use
   16 384 tokens instead of 4096 (still never more than the context window leaves). On
   2026-11-25 a 1.7B model spent all 4096 tokens thinking and the phone got nothing.
8. **Free edition.** `GET /v1/info` adds `free` (`true` when the computer has no Pro gateway
   extension). The phone greys out the tabs the free edition does not have: transcription,
   speech, images, songs and the gallery. Older computers do not send it, so nothing is greyed.
9. Logs name counts and codes only, never the text (CLAUDE.md).
10. **No usage logs to Google (added 2026-12-01).** ML Kit, which the QR scanner
    (`tauri-plugin-barcode-scanner`) uses, sends usage logs to
    `firebaselogging.googleapis.com` through Google's datatransport library. The app
    manifest removes datatransport's `cct` backend (`tools:node="remove"` on its
    `TransportBackendDiscovery` meta-data): the upload job then finds no backend and
    deletes the batch on the phone. Checked on a Pixel 8a: the scanner still pairs,
    a forced upload job logs "Unknown backend … deleting". Google Play's Data safety
    form therefore lists no diagnostics shared with Google.

## Consequences

- The first piece arrives after the model is loaded; before that the phone shows the status line.
- Mid-answer failures keep what was written; the phone shows the error under it.
- The OpenAI-compatible server (ADR 0025) is unchanged: it already proxied streams.
