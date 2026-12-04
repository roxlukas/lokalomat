# ADR 0054: "Summarize with local AI" on Android and images in chat

- Status: accepted (owner, 2026-12-04)
- Date: 2026-12-04

## Context

The owner wants a quick "what is this?" from any Android app: an entry
**"Podsumuj w lokalnym AI"** (en: "Summarize with local AI") in the system share sheet.

- A shared link → the app reads the page and the model says in short what it is about.
- A shared text → a short summary.
- A shared image → a description of what is in it.

The image case needs images in chat, and the owner wants that everywhere: the desktop
(Free and Pro) and the phone. PRD §15 item 19 ("Zdjęcia w czacie") already asks for it,
with a `vision` feature in the catalog and the attach button hidden without such a model.

What we have today:

- **Phone model.** LiteRT-LM `0.20.0` (`crates/tauri-plugin-localllm`) runs Gemma 4 E2B /
  E4B `.litertlm` files from `litert-community` (`catalog/phone-models.json`).
  `EngineConfig` sets only the text backend; prompts are plain strings.
- **Phone chat with the computer** (ADR 0046) goes through the gateway
  (`crates/api-gateway`), whose `Turn.content` is a plain string.
- **Phone chats** live in `localStorage` (`lokalsi.mobile.chats`, ADR 0039), a few MB at most.
- **Desktop model.** Gemma 4 E2B / E4B / 12B GGUF from `unsloth` are in
  `catalog/models.json` with `features: ["chat", "tools"]`. The repos also ship
  `mmproj-*.gguf` vision projectors, but `crates/engines/src/service.rs` skips every
  `*mmproj*` file and `llama-server` starts without `--mmproj`.
- **Desktop chats** live in `app.db` (`messages`, ADR 0003 migrations).
- **`web_fetch`** on the phone (ADR 0050) already reads a page into plain text
  (`crates/phone-models/src/web.rs`), treated as data, not instructions.

## Decision

### 1. Share target on Android

1. **A second activity, `ShareActivity`, labelled "Podsumuj w lokalnym AI".**
   - It lives in the `localllm` plugin (its manifest is merged into the app), with
     intent filters `ACTION_SEND` for `text/plain` and `image/*`, and `ACTION_PROCESS_TEXT`.
   - Its own label (plugin `strings.xml`, Polish in `values-pl`), so the share sheet shows
     the action, not just "Lokalomat". It has no screen of its own.
   - It keeps the shared item in memory (`SharedInbox`), opens the app through its
     launcher entry (single task) and closes.
   - The page takes the item with a new `localllm` command `take_shared()` →
     `{ text?, image? }` when it starts and each time it comes back on screen; the page
     sorts the text into a link or a text (§1.2).
   - An image is read in `ShareActivity` itself, because the `Uri` permission does not
     outlive the share: decoded upright (Android 9+), its long edge cut to 2048 px, sent as
     a `data:` URI; the page scales it again like an attached image (§2.4).
2. **What counts as a link.** A `text/plain` share whose trimmed text is one `http(s)` URL,
   or a short text (≤ 300 chars) with exactly one URL (Chrome sends "title + URL"), is a
   link. Anything else is text.
3. **The three flows** (prompts in the UI language, short):
   - link → `web_fetch(url)` → "Say in 3–5 sentences what this page is about." + page text
     marked as untrusted data (same wrapper as the tool result in ADR 0050);
   - text → "Summarize this text in 3–5 sentences." + the text (cut to fit the context);
   - image → "Describe what is in this image." + the image.
4. **Which model answers** (owner, A): the phone's own
   model when one is downloaded, otherwise the paired computer, otherwise a short
   message with a button to download a model.
5. **Where the answer shows** (owner, B): a new chat on the
   phone, titled from the link / text / "Image", with the shared item as the first
   message. The user can ask follow-up questions right there. The first message keeps the
   whole prompt (request + page or text) for the model and a short `label` (the link, the
   start of the text) that the chat shows and names the chat with. An image needs a model
   that sees: the phone's own one, else the computer (`no_vision` from a computer whose
   model does not see). With no model anywhere, the list of phone models opens and the
   item waits until one is downloaded. The first question of a shared item goes without
   tools (owner, 2026-12-04: the summary shows in the chat, never as a document); follow-up
   questions in that chat get the usual tools.
6. **Selected-text menu (`ACTION_PROCESS_TEXT`)** (owner, C: yes). "Podsumuj w lokalnym
   AI" also shows in the menu after selecting text in any app; it reuses the text flow.
7. **Privacy.** Nothing leaves the phone except the page fetch for a link and, if chosen,
   the chat with the paired computer on the local network. The phone reads the page itself
   (`web_fetch`, same limits); sharing a link with this action is the request to read it,
   so there is no extra question. Shared contents are never logged
   (`loggable_content`); logs say only the kind and the length.

### 2. Images in chat (desktop and phone)

1. **Catalog.** A new feature `vision` on models that can see. A GGUF model with vision
   lists its projector as an extra file with `"role": "mmproj"` in each variant; sizes,
   sha256 and revisions only from `cargo run -p catalog-sync`. We take the **F16**
   projector (BF16 is not supported by all llama.cpp backends, F32 is twice as big).
   Gemma 4 E2B / E4B get `vision` once their projector is in the catalog; 12B after a
   test (§4).
   Phone entries get `"vision": true` only after the test in §4 passes.
2. **Desktop engine.** The engine service picks the `role: "mmproj"` file of the variant
   and starts `llama-server --mmproj <file>`. If the projector is missing (installed
   before this change), the model still loads as text-only and the UI offers a small
   download of the missing file. The memory estimate adds the projector's size.
3. **Sending images.**
   - Desktop: the chat sends OpenAI content parts
     `[{type:"text"}, {type:"image_url", image_url:{url:"data:image/…;base64,…"}}]` to
     `llama-server`. History keeps images of earlier turns (the model sees them again).
   - Gateway (phone ↔ computer): `Turn` gets an optional `images: Vec<String>` (base64
     data URIs) next to `content`; old clients send none, so nothing breaks. The
     computer checks every image (PNG / JPEG / WebP by its first bytes, only on `user`
     turns, ≤ 4 per turn, ≤ 16 per request), the chat route takes up to 24 MB, and a
     model without a loaded projector answers `no_vision`. `ModelOption.vision` tells
     the phone which of the computer's models see; the phone sends the newest 16
     images of the chat.
   - Phone model: LiteRT-LM `Contents.of(Content.ImageBytes(…), Content.Text(…))` on
     user turns. `"vision": true` in `phone-models.json` makes the phone load the model
     with `EngineConfig.visionBackend` GPU, then CPU; if neither starts, the model loads
     for text only, reports `vision: false` and the chat hides the image controls for
     it. The newest 4 images of the chat go to the model (small context, phone memory).
4. **Size.** The UI scales an image so its long edge is at most 1024 px and re-encodes it
   as JPEG (PNG kept for images with transparency) before it is attached. That keeps the
   request small and the model's image tokens bounded. Max 4 images per message.
5. **Storage.**
   - Desktop: files in `<app home>/chat-images/<sha256>.<ext>` (deduplicated), and a new
     migration appended to `MIGRATIONS`:
     `ALTER TABLE messages ADD COLUMN images TEXT NOT NULL DEFAULT '[]'` (JSON list of
     `{ file, mime, width, height }`). Deleting a chat deletes images no message uses.
   - Phone: files in the app's data dir `chat-images/<sha256>.<ext>`
     (`chat_image_save` / `chat_image_read`), the chat in `localStorage` keeps only the
     file names (never base64 – it would fill `localStorage`). Deleting a chat, or the
     oldest one dropping out of the list, deletes images no kept chat uses
     (`chat_images_prune`).
6. **UI.**
   - A "+" button in the chat composer (desktop and phone) opens the file / gallery
     picker; Ctrl+V of an image (desktop) attaches it too. Drag and drop comes later:
     Tauri hands dropped files to the app as paths (the window's drop handler, used by
     transcription), so it needs its own small command to read the file.
   - An image without text goes with "Opisz ten obraz." / "Describe this image.".
   - Thumbnails above the input with an "×" to remove; in the chat, the image shows in
     the user's message (click opens it larger).
   - Without a model that can see (no `vision`), the chat has no image controls at all,
     in Basic and Expert alike (owner, 2026-12-04): no "+" button, Ctrl+V of an image does
     nothing, waiting images are dropped when the user switches to such a model. A vision
     model whose projector is not downloaded shows the button disabled with "Download
     image support in the Models view."; the backend refuses images for a model that
     cannot see (`no_vision`).
   - Texts: "Dodaj obraz" / "Add image"; error "Ten model nie widzi obrazów. Wybierz
     Gemma 4." / "This model can't see images. Choose Gemma 4."
7. **Untrusted data.** The image is user data; the answer is model output and goes
   through `markdown.ts` as always. Images are never logged; logs carry count, size and
   mime only.

### 3. Audio

Out of scope. Both engines document audio for Gemma 4 E2B / E4B (llama.cpp
`docs/multimodal.md`, `input_audio` content part; LiteRT-LM `audioBackend`,
`Content.AudioBytes`), but it is not tested here and needs its own UI (recording,
files). Its own ADR if the owner wants it; this design leaves room for it (content parts,
an `attachments`-like list).

### 4. Checks before we promise anything

What is already verified (docs and release notes, 2026-12-04):

- LiteRT-LM Kotlin: `EngineConfig(visionBackend = …, audioBackend = …)`,
  `Content.ImageBytes` / `Content.ImageFile` inside `Contents.of(…)`. Gemma 4 vision +
  audio on GPU since v0.19.1; we ship `0.20.0`. The model card says the vision and audio
  models inside the `.litertlm` file "are loaded on demand". A GPU backend needs
  `<uses-native-library android:name="libOpenCL.so" android:required="false"/>`.
- llama.cpp: `--mmproj`, images as `image_url` with a `data:image/…;base64,` URI; Gemma 4
  E2B / E4B listed with vision (and audio). `unsloth/gemma-4-E2B-it-GGUF`, `-E4B-` and
  `-12b-` each ship `mmproj-F16.gguf` (plus BF16, F32).

Still to test:

- Phone: load our `gemma-4-E2B-it.litertlm` (the CPU file) with `visionBackend` GPU and
  with CPU, describe one test image (debug build). Docs show vision only on GPU. If CPU
  fails, phones use GPU for vision; if our file has no encoder, the catalog switches to
  the `-gpu.litertlm` file or the phone image case goes to the computer, and this ADR is
  updated.
- Desktop: Gemma 4 12B vision is not in llama.cpp's list (only E2B, E4B, 26B, 31B), so
  12B gets `vision` only after a test.
- Desktop: `llama-server --mmproj mmproj-F16.gguf` with Gemma 4 E2B on the RTX 3090 and
  on CPU only.

### 5. Testing and delivery

- The Pixel 8a is not available now: phone builds go to the owner through the Play
  internal testing track (AAB in `E:\Nextcloud\Lokalomat-Play`), adb tests when the owner
  connects the phone.
- Small PRs against `main`:
  1. this ADR;
  2. catalog `mmproj` + `vision`, engine `--mmproj` (desktop backend);
  3. desktop chat: "+" / Ctrl+V / drag and drop, migration, display;
  4. gateway `images` + phone chat with the computer;
  5. phone model vision (LiteRT-LM) + phone "+" button;
  6. Android share target (+ `PROCESS_TEXT` if accepted).
- Every PC change also goes to Pro by a vendor bump, after the owner's go.

## Owner's answers (2026-12-04)

- **A.** The phone's own model first; the paired computer when the phone has no model.
- **B.** The answer opens as a new chat.
- **C.** Yes, also the selected-text menu (`ACTION_PROCESS_TEXT`).

## Consequences

- One migration, one new catalog role and feature, one optional field in the gateway.
- Gemma 4 downloads on the desktop grow by the F16 projector: about 1 GB (E2B 986 MB,
  E4B 990 MB, 26B / 31B 1.2 GB, from `catalog-sync`). The memory estimates grow by the same
  amount, because the projector sits next to the model in memory.
- A Gemma 4 installed before this change stays usable as text-only (the projector is an
  optional file, `ModelFile::is_optional`); the Models view offers "Download image support".
- Vision makes the first answer slower (the image is encoded first); the stats panel
  (ADR 0053) shows it in the prompt time.
