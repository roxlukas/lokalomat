# ADR 0049: Artifacts from the model on the phone

- Status: accepted (owner asked for it on 2026-12-03)
- Date: 2026-12-03

## Context

The chat on the phone (ADR 0038) only streams text. The owner wants a minimal step
towards agents: the model on the phone can make a document (an HTML page or a Markdown
document) that the user opens on the full screen and downloads, like artifacts in
Claude.

## Decision

1. **One tool, `artifact_create(title, type, content)`**, `type` is `html` or `md`.
   LiteRT-LM 0.20 has function calling: `ArtifactTool.kt` is an `OpenApiTool` given to
   `ConversationConfig(tools = …)`, and the runtime calls it itself
   (`automaticToolCalling`, default on) and feeds the result back to the model, which then
   finishes its answer. The tool does not write anything: it sends the event
   `{"artifact": {title, type, content}}` on the answer's channel and returns
   `{"status": "created"}`. Bad arguments (no title, other type, empty or over 200 000
   characters) return `{"error": …}` to the model. The log has the type and length only.
2. **The page asks for the tool** (`generate` gets `tools: ["artifact_create"]`). The
   Inspector has the switch "Dokumenty" (on by default, Basic and Expert). With a JSON
   schema the model gets no tools: a forced format and a tool call do not mix.
3. **Kept with the chat.** The answer (`Turn`) gets `artifacts: Artifact[]`, and its text
   a marker `⟦artifact:N⟧` where the document was made. The page shows a chip (document
   icon and title) there. The model and the computer get the answer as plain text, the
   marker replaced by `[MD: title]`; the chat list on the phone (localStorage) keeps the
   whole artifact.
4. **Viewer on the full screen** (`ArtifactViewer.svelte`), icons at the top: code /
   document (raw text or rendered), download, close.
   - Markdown is rendered with `markdown.ts` (DOMPurify) on a white page with margins,
     in both themes (tokens `--paper*`).
   - HTML is shown as the page it is, in `<iframe sandbox="" srcdoc>`: no scripts, no
     forms, its own opaque origin, no way to reach the app or Tauri IPC. This departs
     from "model output only through `markdown.ts`": the sandbox is the boundary instead.
     Scripts stay off; the app's CSP would block inline scripts in `srcdoc` anyway.
5. **Download** offers HTML, Markdown and PDF; the artifact's own format is marked
   "(oryginał)".
   - Markdown → HTML: the rendered (sanitised) Markdown in a page with the document styles.
   - HTML → Markdown: a small converter in `artifacts.ts` (headings, paragraphs, lists,
     links, code, tables; scripts and styles dropped). No new dependency.
   - Text files go through the system save dialog (`save_text`, same path as `save_file`).
   - PDF: the plugin command `print_pdf` lays the HTML out in a hidden WebView
     (JavaScript, file access and network off) and opens the system print dialog, where
     "Zapisz jako PDF" makes the file. Android has no API to write a PDF from HTML
     without that dialog short of internal classes.

## Consequences

- Small phone models may call the tool when it is not needed or not call it at all; the
  switch in the Inspector turns it off. The tool description adds about 150 tokens to
  every prompt while it is on.
- HTML artifacts that need JavaScript (charts, games) show without their scripts. ADR 0073
  adds a way to run them outside the app.
- Only the chat on the phone has the tool; the chat with the computer does not.
