# ADR 0071: Status and tool pills in the chat, pictures made by the chat model

- Status: accepted
- Date: 2026-12-28
- Extends: ADR 0046 (streamed phone chat), 0050 and 0051 (chat tools), 0054 (images in chat)

(0069 is reserved by a parallel branch.)

## Context

The owner asked for three things in the chat of the computer and of the phone:

1. pills that say what the app is doing: loading the engine, loading the model, thinking;
2. a pill for every tool the model uses;
3. a tool that makes pictures with the image mode, switched on and off like the web (globe).

Until now "loading the engine" and "loading the model" were one status, the phone heard
nothing from the computer before the first word, and the phone's tools left no trace in
the chat.

## Decision

### Pills

- One look for both apps (`ToolPill`, `StatusPill`, logic in `ui/src/lib/toolUse.ts`).
- **Status.** `preparing` = the engine is installed, updated or started, until its server
  answers. `loading_model` = the server answers and reads the model (`/health` says 503).
  "Thinking" = the model works but no text came yet. The pill goes away with the first text.
- **Tools.** Each call has a pill: running, done, failed. The page address or the picture's
  description is its tooltip. The desktop shows them from the stored tool calls. The phone
  stores them with the answer (`Turn.tools`); a pill still "running" in a reopened chat
  becomes "failed".
- MCP tools keep the Pro cards on the desktop (arguments, consent); on the phone they get a
  pill.
- **Phone with the computer.** The stream gets a `status` chunk. The phone asks for it with
  `"status": true`; older phones and other clients see no difference. An older computer
  sends no status: the pill says "Komputer pracuje…". Until the first text the phone waits
  as long as for a job, because an engine download is silent.
- **Model on the phone.** LiteRT-LM loads the engine and the model in one step, so there is
  only "loading the model".

### `image_create`

- Arguments: `prompt` and `aspect`. Default image model and its default settings. At most 4
  pictures in one answer.
- Off by default. The picture button sits next to the globe and is remembered on its own.
- The image mode is part of Pro (ADR 0035), so this repository has only the seam:
  `ImageMaker` in `crates/engines/src/images.rs`, set with `EngineService::set_image_maker`.
  Without a maker, or without an installed image model, the button is hidden and the model
  gets no such tool. The free edition shows no hint about it.
- A failure is an `error` for the model and a red pill. The model gets the code, never the
  details. Prompts are not logged.

### GPU memory

- A chat answer holds the "turn" of the engine, and the scheduler does not unload a model
  whose turn is taken. So the chat **gives the turn back** before the picture is made. The
  image job then goes through the usual queue and scheduler: the chat model is unloaded
  only when both do not fit.
- Afterwards the chat takes the turn again and loads the chat model back if it is gone.
- The pills show it in order: "Obraz: ładowanie silnika…", "Obraz: ładowanie modelu…",
  "Tworzę obraz… 40%", then "Ładowanie silnika…", "Ładowanie modelu…", "Model myśli…".
- On a small card one picture therefore costs two extra model loads. We accept that: the
  other choice is running out of memory.
- Another chat may take the turn while the picture is made. The first one then waits.
- Phone with the computer: each round of the tool loop is a separate request, so nothing is
  held between them.

### Where the picture is

- The original is an ordinary image job: it is in the Gallery with its settings.
- The chat keeps its own copy with the answer, next to images users attach
  (`chat-images`, `messages.images`). Deleting one leaves the other.
- The phone keeps a smaller JPEG (at most 1024 px), under the answer.
- Later turns give the model `[IMG: description]`, not the picture: most engines take images
  only from the user, and it costs context.

### The phone's own model

- The phone cannot make pictures itself. The tool uses the paired computer when that one
  makes pictures (`image` in `/v1/info`), as the MCP tools do.
- With no such computer the button is hidden and the model has no tool. If the computer
  goes away during the job, the tool gives up after about 25 s and the model says so.
- Stopping the answer cancels the job on the computer.
- The plugin waits up to 15 minutes for a tool (was 90 s); stopping still ends it at once.

## Consequences

- Pro needs a submodule bump and a small adapter from its image mode to `ImageMaker`; until
  then the desktop chat has no picture button. The phone needs no change in Pro: it uses
  the existing `/v1/jobs/image`.
- A client that asks for `status` gets a failure after the first status inside the stream,
  not as an HTTP error.
