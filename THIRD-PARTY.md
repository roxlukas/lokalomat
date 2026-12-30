# Third-party software and models

Lubito AI Studio is MIT ([LICENSE](LICENSE)). It uses the work of others, under their own licences.

## Inside the installers

Rust crates and npm packages. The installers carry their licence texts in
`THIRD-PARTY-LICENSES.txt`, written by `node scripts/third-party.mjs`. Fonts: Inter and
JetBrains Mono (SIL Open Font License 1.1); Caviar Dreams by Lauren Thompson (free to use, also
commercially, but its font files may not be redistributed; the MIT licence does not cover them).

## Downloaded by the app when a mode needs it

These run as separate programs. They are not part of this repository or of the installers.

| Program | Licence |
|---|---|
| Droid | [Proprietary (Factory)](https://factory.ai/legal) |
| Goose | [Apache-2.0](https://github.com/aaif-goose/goose/blob/main/LICENSE) |
| llama.cpp | [MIT](https://github.com/ggml-org/llama.cpp/blob/master/LICENSE) |
| Grafana MCP | [Apache-2.0](https://github.com/grafana/mcp-grafana/blob/main/LICENSE) |
| Node.js | [MIT](https://github.com/nodejs/node/blob/main/LICENSE) |
| OpenCode | [MIT](https://github.com/anomalyco/opencode/blob/dev/LICENSE) |
| stable-diffusion.cpp | [MIT](https://github.com/leejet/stable-diffusion.cpp/blob/master/LICENSE) |
| uv | [MIT OR Apache-2.0](https://github.com/astral-sh/uv/blob/main/LICENSE-MIT) |
| whisper.cpp | [MIT](https://github.com/ggml-org/whisper.cpp/blob/master/LICENSE) |
| Piper (`piper-tts`, speech) | GPL-3.0; runs in its own process (`workers/python-tts`) |
| Chatterbox Multilingual (speech) | MIT |
| ACE-Step 1.5 (songs) | MIT |

## Models

The app shows the licence of a model before the download. "Commercial use" is a short summary;
the licence text decides.

| Licence | Commercial use | Models |
|---|---|---|
| [Apache-2.0](https://www.apache.org/licenses/LICENSE-2.0) | yes | Qwen3.5 4B, Bielik 4.5B v3.0 Instruct, Qwen3.5 9B, Qwen4 35B-A3B, Qwen3.6 35B-A3B and 30 more |
| [CreativeML Open RAIL-M](https://huggingface.co/spaces/CompVis/stable-diffusion-license) | with conditions | Stable Diffusion 1.5 |
| [CreativeML Open RAIL++-M](https://huggingface.co/stabilityai/stable-diffusion-xl-base-1.0/blob/main/LICENSE.md) | with conditions | Stable Diffusion XL 1.0, Stable Diffusion 2.1 |
| [FLUX [dev] Non-Commercial License](https://huggingface.co/black-forest-labs/FLUX.2-dev/blob/main/LICENSE.txt) | **no** | FLUX.2 [dev] |
| [FLUX Kommunity License v1.0](https://huggingface.co/black-forest-labs/flux-3-image-klein/blob/main/LICENSE.md) | with conditions | FLUX.3 Image [klein] |
| [FLUX Non-Commercial License](https://huggingface.co/black-forest-labs/FLUX.2-klein-9B/blob/main/LICENSE.md) | **no** | FLUX.2 [klein] 9B |
| [Gemma Terms of Use](https://ai.google.dev/gemma/terms) | with conditions | Gemma 3 27B, Gemma 3 12B, Gemma 3 1B, Gemma 2 2B |
| [LFM Open License 1.0](https://huggingface.co/LiquidAI/LFM3-1.7B-GGUF/blob/main/LICENSE) | with conditions | LFM3 1.7B, LFM2.5 1.2B Thinking |
| [MIT](https://huggingface.co/ornith-ai/Ornith-1.5-35B-A3B/blob/main/LICENSE) | yes | Ornith 1.5 35B-A3B, Whisper tiny, Whisper base, Whisper small, Whisper large-v3-turbo and 3 more |
| [MIT (model), CC0 (dataset)](https://huggingface.co/rhasspy/piper-voices/blob/main/pl/pl_PL/darkman/medium/MODEL_CARD) | yes | Piper – głos „darkman” (PL) |
| [Qwen Research License](https://huggingface.co/Qwen/Qwen-Image-2.1/blob/main/LICENSE) | **no** | Qwen Image 2.1 |
| [Stability AI Community License](https://huggingface.co/stabilityai/stable-diffusion-3.5-medium/blob/main/LICENSE.md) | with conditions | Stable Diffusion 3.5 Medium |
