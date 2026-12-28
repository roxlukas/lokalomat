# ADR 0072: The Serwer view shows answers for the phone and the chat

- Status: proposed
- Date: 2026-12-28

## Context

"Modele na serwerze" (ADR 0058) showed "Gotowy" while a model was writing an answer
for a paired phone. The list of requests in flight lived inside the local server
(port 47822). The phone comes through the gateway (port 47821) and runs in the app's
modes, so it never got on that list. The chat on this computer had the same gap.

## Decision

- The list moves to `lokalsi_engines::activity::Activity`. The chat engine's
  `EngineService` owns one; the decision slot, the local server
  (`ServerBackend::activity`) and the gateway (`ModesBackend`) share it.
- A phone's chat and decisions are tracked like a program's request: `waiting`, then
  `prompt` once the job status is `running`, then `generating` with a token count. The
  engine's own count and speed replace it at the end.
- The guard (`Tracked`) moves into the task that runs the model. The request leaves the
  list when that task ends: finished, stopped, phone gone, or failed.
- While the model writes a tool call it sends no text, so the engine client reports an
  empty fragment. The card says "Pisze" then too.
- The chat on this computer is tracked per question to the model, like an agent's
  requests. While a tool runs or waits for consent the card says "Gotowy", because the
  model does nothing then.
- `BoardModel::client` tells the view whom the answer is for: a program, the chat ("dla
  czatu na tym komputerze") or a phone: "dla telefonu: <name>", with
  the name from the list of paired phones. No other data of the phone is shown, and no
  content is read or kept.
- `Backend::chat_for` / `chat_stream_for` carry the device id. They have defaults, so
  other implementations of `Backend` (also in lokalomat-pro) stay as they are.

## Consequences

- The cards are shown only while the local server is on, as before.
- Decisions made on this computer and Pro's automations are not on the list yet. They can
  use the same one.
