# Lubito AI Studio (formerly Lokalomat AI Studio, Studio Lokalsi)

Local-first desktop AI studio (Tauri 2 + Rust + Svelte 5) for Windows, macOS and Linux (Ubuntu 24.04/26.04, ADR 0011). Requirements: `PRD.md` (incl. §15 additions).
Work milestone by milestone (PRD §13); don't start the next one until the current
one's acceptance criteria pass. Deviations from the PRD → short ADR in `docs/adr/`.

Additions beyond the PRD requested by the product owner:
- diagnostic logging with Normal / Verbose modes (ADR 0004) – every new module logs via `tracing`;
- local (stdio) and remote (HTTP) MCP servers with a configuration UI, reference server `mcp-grafana.exe` (milestone M2b, ADR 0012, crate `crates/mcp`);
- **plug and play like LM Studio**: engines are downloaded, installed and started automatically when a mode needs them – the user never has to visit the Engines view first (it stays for advanced use);
- **Basic / Expert mode** (ADR 0013): Basic (default) hides everything too hard for an average user; new advanced UI goes behind `settings.value.expert` or `expert: true` in `views.ts`;
- **short, plain-language UI texts**: one short sentence, everyday words, no technical detail in explanations (e.g. "Silniki uruchamiają modele sztucznej inteligencji na Twoim komputerze."). Technical details go to tooltips, logs or ADRs.
- **One edition** (ADR 0075): everything is in this MIT repository; there is no paid edition, licence key or edition switch any more. The media modes, MCP, agents and automations live in `apps/desktop/src-tauri/src/studio` and `crates/*-media`, behind `Extension` (desktop) and `GatewayExtension`/`ServerExtension` (gateway); the UI registers its views and modes in `ui/src/features.ts`.
- **Gentle company mentions** (ADR 0076): one line at the end of the first-run wizard, the "O nas" view and guide links where they answer the user's question (`ui/src/lib/guides.ts`, a switch in Settings). No banners, pop-ups, tracking or e-mail forms.

## Quality gate

Every change passes the quality gate before it reaches a pull request — details and
what to do when it fails: [docs/quality-gate.md](docs/quality-gate.md).

- Enable the git hook once per clone: `sh scripts/enable-hooks.sh` (`git config core.hooksPath` must print `.githooks`).
- Each commit runs `scripts/quality-gate.sh commit`; before a PR run `sh scripts/quality-gate.sh pr`.
- Never bypass it (`--no-verify`, disabling the hook, weakening checks). Changing the gate is a separate PR approved by the owner.
- `AGENTS.md`, `CLAUDE.md` and `GEMINI.md` must stay identical — change all three in the same commit.

## Commands

- `npm run tauri dev` – run the desktop app (starts Vite on :5173)
- `npm run dev:ui` – UI only in a browser (IPC falls back to localStorage + `ui/src/lib/mock.ts`)
- Android client (M5, ADR 0020): `apps/mobile`, UI entry `ui/mobile.html`. Build: set `JAVA_HOME` (Android Studio `jbr`), `ANDROID_HOME`, `NDK_HOME` (NDK 29), then in `apps/mobile`: `..\..
- Google Play bundle (ADR 0040): in `apps/mobile` with `LOKALOMAT_KEYSTORE_PROPERTIES=<key folder>/keystore.properties`: `npm run tauri android build -- --aab --target aarch64` (signed with the upload key; without the properties file it stays unsigned).
ode_modules\.bin	auri android build --debug --apk --target aarch64` (npm in PowerShell drops the flags).
- `cargo run --release -p lokalsi-engines --example kv_compact -- <dir> <model.gguf> <estimate MB>` – load a model with the plan for a small card (`BUDGET_MB`, default 7680 = 8 GB) and check the compact KV cache (ADR 0021).
- `cargo run --release -p lokalsi-engines --example gpu_offload -- <dir> <model.gguf> <estimate MB>` – GPU offload (`-ngl`) and the model's sampling defaults on real hardware: GPU memory grows with the layers, temperature 0 repeats (ADR 0036; `ENGINES`, `SEED_DB`, `BUDGET_MB`, `TOKENS`).
- `node scripts/release.mjs build` (on Windows and on Linux) then `node scripts/release.mjs publish <notes.md> <dirs>` – signed release builds and a draft GitHub release with `latest.json` for the updater (`TAURI_SIGNING_PRIVATE_KEY`, `_PASSWORD`; ADR 0029). Step by step, with the checks: [docs/releasing.md](docs/releasing.md).
- `cargo run -p catalog-sync` – fill sizes/sha256/revisions in `catalog/models.json` (HF API), sizes/sha256 of engine builds in `catalog/engines/*.json` (GitHub API digests) and check `benchmark` mappings (ADR 0008/0009); `-- --check` verifies offline
- `cargo test -p lokalsi-core --test hf_live -- --ignored` – live download + sha256 check against huggingface.co (~42 MB)
- `cargo run -p lokalsi-engines --example external_models -- <work dir> [model name …]` – list the models of Ollama and LM Studio on this computer and ask the named ones a question (ADR 0069).
- `cargo run -p lokalsi-hwprobe --example probe` – print the detected hardware profile and budget
- Test data dir: set `STUDIO_LOKALSI_HOME` to a scratch folder to get a fresh `settings.json`/`app.db`/first-run wizard.
- `npm run e2e` – Playwright tests of the UI with stand-in IPC; `npm run e2e:engines` – real engines (ADR 0031).
- `npm run sonda -- dev` – Lokalomat Sonda, the hardware check (ADR 0056, `apps/sonda`, `crates/sonda`); releases do not build it.
- `node scripts/third-party.mjs <file>` – licences of all bundled third-party code; the release build puts the file into the installers.
- `npm test` / `npm run check` – vitest / svelte-check (warnings fail)
- `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all`
- Clippy/tests of `studio-lokalsi` need `ui/dist`, those of `lokalomat-sonda` need `apps/sonda/ui/dist` (run `npm run build:ui` first).
- Verbose logs at startup: `--verbose` or `STUDIO_LOKALSI_LOG=verbose`. Logs: `%LOCALAPPDATA%\Studio Lokalsi\logs`.

## Conventions

- Code identifiers, file names, commits: English. UI strings only via `t()` with keys in both `ui/locales/pl.json` and `en.json` (a test enforces parity).
- Logic in `crates/*`, `apps/desktop/src-tauri` stays a thin IPC layer.
- Never invent sha256 sums, file sizes or model URLs – fetch from the Hugging Face API or leave a TODO.
- Never log prompt/result contents directly: use `logging::loggable_content`; secrets go through `redact`.
- Model output is untrusted: render it only through `ui/src/lib/markdown.ts` (DOMPurify) and open links in the system browser. Scripts of an artifact run only in the player (`crates/artifact-player`, `ArtifactPlayActivity.kt`, ADR 0073), never in the app's webview.
- Pin TypeScript to 6.x until svelte-check supports 7 (ADR 0001).
- Visual design follows aitransformation.pl (ADR 0010): colours, radii and fonts only via tokens in `ui/src/styles/tokens.css`; fonts are bundled, never loaded from a CDN.
- New DB schema → append a migration to `MIGRATIONS` in `crates/core/src/db.rs`; never edit released entries (ADR 0003).
- M1+ commands return `CmdError { code, message }`; the UI translates `code` via `errors.*` (`ui/src/lib/feedback.ts`).
- Product name (ADR 0060, replaces ADR 0019's): "Lubito AI Studio", short "Lubito" in UI texts. Technical ids (`lokalsi-*`, `lokalomat*`, app home `Studio Lokalsi`, keyring services, `lokalomat://pair`) keep the old names.
- Next free ADR number: 0078 (0077 VoxCPM2, a second voice cloning model; 0076 gentle company mentions: signature, "O nas", guides; 0075 one free edition, the bridge from Pro; 0074 DFlash drafters that come with a model, on when they fit; 0073 artifacts with a program run in a sealed player process, "Uruchom"; 0072 answers for the phone and the chat on the Serwer view; 0071 status and tool pills in the chat, image_create; 0070 answers that run out of room, chat window from the reserved memory; 0069 models of Ollama and LM Studio used where they are, read-only; 0068 reserved; 0067 MoE experts in RAM with a GPU cache, --moe-cache-fit; 0066 Linux arm64 and the DGX Spark: llama.cpp arm64 builds, unified NVIDIA memory; 0065 seasonal effects on the message box; 0064 Workshop modes in the main menu, Search view, voice library in the voice mode; 0063 KV cache size from the model file, renaming server keys; 0062 chats and other lists in the main sidebar, ViewDef.rail; 0061 tablet layout of the Android app and "this device"; 0060 product name Lubito AI Studio; 0059 a model that needs a newer engine updates it by itself; 0058 models on the server like LM Studio, Qwen4 n-gram table in RAM or on the disk; 0057 automations as node graphs; 0056 Sonda, the hardware check; 0055 phone edge to edge, insets from Android; 0054 share to local AI on Android and images in chat; 0053 floating chat stats on the desktop; 0052 from the former Pro repository; 0051 same tools on the computer and the phone, MCP proxy; 0050 phone tool loop, artifact_edit and web_fetch; 0049 artifacts from the model on the phone, artifact_create; 0048 phone model download keeps going in the background, foreground service; 0047 Inspector of the model on the phone, Basic / Expert; 0046 phone chat with the computer streams, Pro tabs greyed on a free computer – restored ex-0039; 0045 Android package name; 0044 full model parameters in the chat Inspector, like LM Studio; 0043 Visual C++ runtime for engines on Windows; 0042 context choice Max and the server's own window; 0041 context window ring under the chat input; 0040 Google Play release: upload key, AAB, "Zgłoś"; 0039 phone chat list and red/yellow UI; 0038 chat on the phone itself; 0037 phone parity part 2 – gateway settings; 0036 model parameters and send key; 0035 free/Pro editions; 0023 used by the media converters branch; 0027 by phone parity; 0028 by M5c agents part 3).
