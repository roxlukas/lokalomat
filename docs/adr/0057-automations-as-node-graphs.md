# ADR 0057: Automations as node graphs (simplified ComfyUI)

- Status: accepted (owner, 2026-12-04: open questions 1–7 answered with the defaults)
- Date: 2026-12-04
- Edition: Pro only. The number comes from the shared sequence in the free repo's `CLAUDE.md`
  (0056 is Lokalomat Sonda, so the free file's "next free" becomes 0058).

## Context

Pro automations are linear pipelines today (PRD §8.2, view V7, M5):

- `lokalsi_core::pipelines` (free core) holds `Port` (text, audio, image, subtitles),
  `StepMode` (transcribe, chat, speak, image, decide), `Step` with `from`
  (`0` = pipeline input, `n` = step `n`), `validate`, four templates and the tables
  `pipelines` and `pipeline_runs` (free migration 7).
- `lokalsi_engines_media::pipeline::PipelineRunner` (Pro) runs the steps one after another.
  Media steps are jobs (queue, VRAM scheduler, Gallery). A closed decision gate skips
  the rest.
- `PipelinesView.svelte` (Pro UI) is a list of step cards with a "Bierze dane z" choice.

`Step.from` already allows a simple fan-out (one output read by several steps). It does not
allow fan-in, several run inputs, numbers, or a picture of the flow.

Owner decisions (2026-12-03):
- every operation is a node that returns text, an image or audio;
- nodes have typed inputs: text, number, image, audio;
- node parameters are split Basic / Expert, like the chat and image Inspector
  (free ADR 0044, Pro ADR 0052);
- branching is allowed from v1: a DAG, no loops;
- Basic mode keeps the step list, Expert mode shows a node canvas, and both edit the same graph.

## Decision

### 1. Graph format

An automation is stored as JSON (`AutomationGraph`, `version: 1`):

```json
{
  "version": 1,
  "nodes": [
    { "id": "in", "kind": "input_audio", "label": "Nagranie", "pos": { "x": 0, "y": 0 }, "params": {} },
    { "id": "n1", "kind": "transcribe", "pos": { "x": 280, "y": 0 }, "params": { "language": "auto" } },
    { "id": "n2", "kind": "chat", "pos": { "x": 560, "y": 0 },
      "params": { "prompt": "Streść:\n\n{{input}}" } }
  ],
  "wires": [
    { "from": { "node": "in", "socket": "audio" }, "to": { "node": "n1", "socket": "audio" } },
    { "from": { "node": "n1", "socket": "text" },  "to": { "node": "n2", "socket": "input" } }
  ]
}
```

- **Node:** `id` (short string, unique in the graph, never reused while editing), `kind`,
  optional `label` (shown instead of the kind name), `pos` (canvas position; the list
  ignores it), `params` (per kind, every field optional with `serde(default)`, unknown
  fields kept, like `SdOptions`).
- **Socket:** a named, typed port of a node kind. Types: `text`, `number`, `image`,
  `audio`, `subtitles`. `subtitles` stays because transcription returns timestamps and the
  Gallery uses them. Conversions a wire may do:
  - `subtitles → text` (as today);
  - `number → text` (written as a decimal, so a number can go into a prompt).

  Nothing else converts: no image or audio into text without a node that does it.
- **Wire:** `from` (node, output socket) → `to` (node, input socket).
  - One output may feed many inputs.
  - Each input takes at most one wire.
  - Each node kind has one output socket in v1. The format allows more.
- **Validation** (`validate(graph) -> Vec<Issue>`; `Issue { node, wire, code }`, codes
  translated under `pipelines.issues.*`):
  `no_name`, `no_nodes`, `too_many_nodes`, `duplicate_id`, `unknown_kind`,
  `unknown_socket`, `type_mismatch` (wire), `input_taken` (second wire into one input),
  `cycle` (every node on a loop), `missing_input` (required input without a wire),
  `unused_input` (an input node no wire reads), `no_result` (no node other than inputs),
  plus the per-node checks we have today: `prompt_too_long`, `no_question`,
  `bad_question`, `bad_gate`, `too_many_variables`.
  - The backend validates again before every run.
  - The UI mirrors the checks in TypeScript, as `pipelines.ts` does today.
- **Limits:**
  - `MAX_NODES = 24`, counting input nodes (today 12 steps plus one implicit input);
  - prompt length 8 000 characters, as today;
  - at most 4 extra prompt variables per chat node.
- **Parameters, Basic / Expert:** every parameter is marked `basic` or `expert` in the
  node catalogue (§2).
  - Basic shows the essentials: model, prompt, language, voice, aspect, question.
  - Expert adds the rest in collapsible sections that reuse the free `InspectorSection` and
    `ParamSlider`.
  - A value set in Expert stays in effect in Basic. Basic only hides it, as in the
    Inspector.
  - Some Expert number parameters can become a `number` input socket ("Weź z węzła"), so a
    number node can drive them, as "convert widget to input" does in ComfyUI. In v1:
    image `seed`, chat `temperature`, speak `speed`.

### 2. Node catalogue v1

| Kind | Inputs (type, required) | Output | Basic params | Expert params | Today |
|---|---|---|---|---|---|
| `input_text` | – | `text` | label, default text | multi-line on/off | pipeline input (text) |
| `input_number` | – | `number` | label, default | min, max, step | new |
| `input_image` | – | `image` | label | – | new |
| `input_audio` | – | `audio` | label | – | pipeline input (audio) |
| `transcribe` | `audio` (audio, req.) | `text` (subtitles) | model, language | – | `StepMode::Transcribe` |
| `chat` | `input` (text, req.); `{{name}}` variables (text, req.); `image` (image, opt.) | `text` | model, prompt | temperature, max tokens, top-p, seed (chat Inspector subset) | `StepMode::Chat` |
| `speak` | `text` (text, req.) | `audio` | model, voice, language | speed, exaggeration, cfg weight, temperature (as `SpeechOptions.settings`) | `StepMode::Speak` |
| `image` | `prompt` (text, req.) | `image` | model, aspect | seed, steps, CFG, negative prompt (`SdOptions` subset) | `StepMode::Image` |
| `decide` | `text` (text, req.) | `answer` (text) | question, gate | model, min. certainty of the gate | `StepMode::Decide` (Expert only, as today) |
| `join` | `text1`, `text2` (text, req.); `text3`, `text4` (text, opt.) | `text` | separator (empty line by default) | – | new, no model |

- **Chat variables.** Every `{{name}}` in a chat prompt other than `{{input}}` becomes one
  more text input socket. `name` is letters, digits and `_`, at most 4 per node. This is the
  fan-in: "summary of `{{input}}` in the topic `{{topic}}`".
  - A prompt without `{{input}}` gets the input appended, as `render_prompt` does today.
- **Chat image.** The optional `image` input is used only when the chosen model sees
  (ADR 0054). Otherwise the node fails with `no_vision`.
  - This is the only consumer of `input_image` in v1. It exists because the owner asked for
    image as an input type.
- **Decide gate.** When the gate closes, the nodes downstream of this decide node are
  skipped (`skipped: true`, status `cancelled`). Other branches go on, and the run ends
  `done`. Today a closed gate stops everything after it, which is the same for a chain.
- **Results.** A node whose output no wire reads is a result node. The run view, the MCP
  tool `run_pipeline` and the Gallery tag treat these as the automation's results. There is
  no separate "output" node in v1.
- **Join texts.** `join` puts its inputs together in order, with the separator between them. It needs no model and finishes at once.
- **Song mode.** `music` (ACE-Step, ADR 0022) comes in v1.1.

### 3. Runner

`AutomationRunner` replaces `PipelineRunner` in `crates/engines-media` (same job queue,
VRAM scheduler, events, cancel map):

1. **Validate, then check inputs.** Each input node gets its value from
   `RunInputs { values: { node_id: { text | number | file } } }`; a missing value falls
   back to the node's default. Missing data → `pipeline_missing_input` with the node id.
2. **Topological order.** Kahn's algorithm. Ties are broken by canvas position (top to
   bottom, then left to right), so the order is stable and matches what the user sees.
3. **One node at a time.** The GPU is shared and media jobs already queue in the
   scheduler. Running branches in parallel would save little and makes memory
   unpredictable. A later version may run CPU-only nodes alongside GPU ones.
4. **Passing values.** Each finished node stores a `NodeOutput` (today's `StepOutput`:
   type, text, files, `gate_passed`). Before a node runs, its input sockets are filled from
   the outputs at the other end of their wires (with the `subtitles → text` and
   `number → text` conversions).
5. **Progress per node.** `AutomationRun.nodes: { node_id: NodeRun }`. `NodeRun` is
   today's `StepRun`: status, job id, output, error, duration, skipped. Every change is
   saved and published as `pipelines://run` (event name unchanged).
6. **Errors per node.** The failing node gets `failed` with its error. In v1 the whole run
   stops: nodes not started become `cancelled`, and the run is `failed` with
   `pipeline_step_failed: <node id>`. Predictable, and the same as today (open question 4).
7. **Cancellation.** One `CancellationToken` per run, as today. The running job is
   cancelled; queued nodes become `cancelled`.
8. **Logging.** `tracing` spans per run and per node: run id, node id, kind, elapsed time.
   Content only through `loggable_content`.

### 4. Storage and migration

The free schema is not touched. Pro gets its own small migration list:

- Table `pro_schema (id INTEGER PRIMARY KEY CHECK (id = 1), version INTEGER NOT NULL)`.
  Entries are append-only, like the free list, and never edited after a release.
  `lokalsi_automations::migrate(&Db)` runs at Pro start, after the free migrations.
- **Pro migration 1:**
  - creates `automations (id, name, template, graph, created_at, updated_at)`;
  - creates `automation_runs (id, automation_id, name, status, definition, inputs, nodes,
    error, created_at, finished_at)`;
  - in Rust, in the same transaction, converts every row of `pipelines` and
    `pipeline_runs`, keeping their ids. The ids that MCP clients and run history use stay
    valid.
- The old tables stay as they are, read-only. An older Pro after a downgrade still sees the
  old chains. Nothing new is written there.

**Linear → graph** (`from_pipeline(&Pipeline) -> AutomationGraph`, also used for the
built-in templates, which stay in the free `templates()`):

1. If any step reads the pipeline input, add one input node `in`.
   - `input_audio` when `input_port` is audio;
   - otherwise `input_text`.
2. Step `i` (1-based) becomes node `s{i}`, with its params copied.
3. `source(i) = 0` becomes a wire from `in`. `source(i) = n` becomes a wire from `s{n}`.
   - The socket names come from the catalogue.
   - Today's validation already makes these wires type-correct.
4. A closed gate in a chain skipped everything after it. In the graph it skips only the
   nodes downstream of the decide node.
   - For the four templates and for chains where every step reads the one before, that is
     the same.
   - A chain where a later step reads `0` would now run that branch. The migration keeps
     today's behaviour: it marks such steps so they stay skipped (see the note below).
5. Positions come from the auto-layout: the column is the longest path from an input, and
   the row is the order within the column.

Note on step 4: rather than a hidden control wire, v1 marks such a node
`params.after = ["<decide id>", …]` (run only if those gates passed; a list, because a
chain may have several gates). The list shows it as
"Tylko gdy decyzja przepuści". This field exists only for migrated chains and is editable
in Expert. Simpler alternative: accept the behaviour change (open question 5).

A run's `definition` is the graph as it was when the run started, as today.

### 5. UI

One store (`automations.svelte.ts`) holds the graph being edited. Both views read and write
that graph; switching views loses nothing.

**Basic: the list.**
- Input nodes come first, as fields: text box, number, file pick.
- Then the other nodes as cards in topological order, as today.
- Each input socket of a card has a "Bierze z" choice. It lists the earlier nodes whose
  output fits the socket's type.
  - This is today's `from`, per socket.
  - Fan-out: several cards pick the same source.
  - Fan-in: a chat card with variables shows one choice per variable.
- When an output feeds more than one node, the card shows "Wynik idzie do: 2 kroki".
- "Dodaj krok" appends a node wired to the last node with a fitting output, as today.
- Moving a card up or down is allowed only while every source stays above it. Otherwise
  the arrow is disabled, with a short reason.
- So the list can show and edit any DAG, not only a chain. It just does not draw it.
- Number sockets made from parameters and the Expert parameters stay hidden in Basic.

**Expert: the canvas** (the list is still one click away: switch "Lista / Schemat").
- Nodes are cards placed on a pannable, zoomable surface:
  - drag the background to pan;
  - the wheel zooms around the cursor, 25–200 %;
  - "Dopasuj" fits the view.
- Sockets are coloured dots by type. The colours are design tokens, one per type, shared
  with the list's type labels.
- Drag from an output to an input to make a wire.
  - Fitting inputs light up and the others fade.
  - Dropping on a taken input replaces its wire.
  - Click a wire and press Delete to remove it.
- Add a node from the toolbar ("Dodaj węzeł", grouped as Wejścia / Działania) or with a
  right-click on the surface. Select a node and press Delete to remove it.
- The selected node's parameters show in the right panel, with Basic / Expert sections,
  like the Inspector.
- During a run each node shows its state (waiting, working with job progress, done,
  failed, skipped) and a preview of its result: the start of the text, a picture
  thumbnail or a play button.
- Problems from `validate` show on the node or wire they belong to, in red, with the text
  in the panel.

**Library: `@xyflow/svelte`** (Svelte Flow, MIT, Svelte 5). It gives pan and zoom, handles,
edges, selection and keyboard handling. It is styled only through our tokens (its CSS
variables are set from ours). Writing this by hand is about 1 500 lines we would have to
keep (open question 2).

All texts go through `t()` in pl and en, as short plain sentences. Node kinds, sockets and
issues live in the Pro locales.

### 6. Free core vs Pro

Nothing new goes into the free repository.
- **Pro crate `crates/automations` (`lokalsi-automations`), no engines:** graph types,
  catalogue, validation, `from_pipeline`, auto-layout, Pro migrations and storage.
  - It reuses from the free core, unchanged: `StepMode`'s modalities, `ModelRef`,
    `decisions::{Question, Gate, validate}`, `render_prompt`, `templates()`,
    `RunStatus`, `Db`.
- **`crates/engines-media`:** `AutomationRunner`. `pipeline.rs` is removed once the
  runner lands.
- **`crates/api-gateway-pro`:** the MCP tools read `automations`.
  - `list_pipelines` reports each input node (label, type).
  - `run_pipeline` keeps `input` / `file` for automations with one input and adds
    `inputs: { label: value }` for several. It returns the results of the result nodes.
- **Pro UI:** `lib/automation.ts` holds the types, checks and list order.
  - `PipelinesView.svelte` keeps the list and the run box. The canvas is
    `AutomationCanvas` with `CanvasNode`, and its right panel reuses the list's `NodeCard`.
- The free `pipelines` module and the free TS types become legacy: the source of the
  migration and of the templates. Moving them out of the free repo is a separate, later
  change through the free archive repo, if the owner wants it.

### 7. Delivery (small PRs)

1. This ADR.
2. `crates/automations`: types, catalogue, validation, `from_pipeline`, layout, Pro
   migrations and storage, with tests (all templates convert and validate; a branching
   chain; cycles; type errors; migration on a DB with old rows, run twice).
3. `AutomationRunner` + IPC + MCP, with tests: topological order, fan-out, fan-in,
   gate skipping a branch, a failure stopping the run, cancellation.
4. Basic list on the graph, with TS checks and vitest. The UI keeps working as today for
   chains.
5. Expert canvas, Playwright tests against mocks.

## Consequences

- Saved chains become graphs on the first Pro start of the new version. The old tables stay
  for a downgrade, but changes made after the upgrade do not go back.
- Templates still live in the free `templates()`. Adding a branching template needs either a
  Pro template list or a free change; v1 adds Pro-only templates in `crates/automations`.
- The `pipelines://run` event now carries `nodes` keyed by node id instead of `steps` by
  index. The phone does not use it (checked: only the Pro desktop UI listens).
- A new UI dependency (`@xyflow/svelte`) if open question 2 is answered yes.
- The legacy free `pipelines` types stay in the free core until a separate cleanup.

## Owner decisions (2026-12-04)

All seven open questions were answered with the defaults:

1. The view is renamed to "Automatyzacje" / "Automations". IPC and MCP names (`run_pipeline`) stay.
2. The canvas uses `@xyflow/svelte`.
3. "Join texts" is a v1 node. Song (ACE-Step) comes in v1.1.
4. A failing node stops the whole run.
5. Migrated chains keep "a closed gate skips everything after it" through `params.after`.
6. The limits are 24 nodes and 4 extra prompt variables per chat node.
7. The chat node has an optional image input in v1.

## Open questions (answered above)


1. **Name.** Keep "Łańcuchy" (Pipelines) in the UI, or rename the view to "Automatyzacje"
   now that it is not a chain? Default: rename to "Automatyzacje", keep the internal IPC and
   MCP names (`run_pipeline`) so MCP clients keep working.
2. **Canvas library.** Use `@xyflow/svelte` (MIT, about 60 kB gzip) or write the canvas
   ourselves? Default: `@xyflow/svelte`.
3. **More nodes in v1?** Song (ACE-Step) and "join texts" (no model) are cheap to add.
   Default: "join texts" in v1, song in v1.1.
4. **A failing node:** stop the whole run (default, as today) or let the independent
   branches finish?
5. **Migrated chains with a gate and a later step reading the start input:** keep today's
   "skip everything after the gate" with the `after` field (default), or accept that such
   a branch now runs?
6. **Limits.** 24 nodes, 4 extra prompt variables per chat node. Enough?
7. **Chat with an image input in v1** (needs a vision model, ADR 0054). Default: yes,
   because otherwise the image input node has no use.
