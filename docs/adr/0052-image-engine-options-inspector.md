# ADR 0052: stable-diffusion.cpp options in the image Inspector

- Status: accepted (owner, 2026-12-03)
- Date: 2026-12-03
- Edition: Pro only. The number comes from the shared sequence in the free repo's `CLAUDE.md`.

## Context

ADR 0044 gave the chat Inspector the full set of `llama-server` options in collapsible
sections. The owner asked for the same in the image mode: first an analysis of what
stable-diffusion.cpp offers, then an Expert menu in the Inspector on the right.

`sd-cli` (build `master-1088-32d516c`) has more than 150 options. Until now Lokalomat
passed:
- the model files, prompt and negative prompt;
- size, seed and count;
- steps and CFG, with per-model defaults;
- a fixed sampler for some models;
- `--offload-to-cpu` with `--vae-tiling`, only when the VRAM scheduler said memory is tight.

## Decision

1. **Expert only, in five collapsible sections.** The sections reuse the free
   `InspectorSection` and `ParamSlider`. Basic keeps the single
   "repeat the same image" switch.

   | Section | Options |
   |---|---|
   | Image | size, seed, `--circular` |
   | Sampling | steps, CFG, `--sampling-method`, `--scheduler`, `--guidance`, `--flow-shift`, `--eta`, `--clip-skip`, `--slg-scale` |
   | Hires fix | `--hires`, `--hires-scale`, `--hires-steps`, `--hires-denoising-strength`, `--hires-upscaler` |
   | Speed | `--cache-mode` with `--cache-option threshold=`, `--flash-attn`, `--sage-attn` |
   | Memory | offload Auto/On/Off, VAE tiling Auto/On/Off with `--vae-tile-size`, `--max-vram`, `--backend te=cpu,vae=cpu`, `-t` |

   Hires fix, Speed and Memory start collapsed.

2. **Only what the model's family uses.** The UI groups models into families: SD, SDXL,
   SD3, Flux, Qwen-Image, Z-Image and other.
   - `--clip-skip` appears only for SD 1.x, 2.x and XL.
   - `--slg-scale` appears only for SD 3.5.
   - `--guidance` appears only for Flux.
   - `--flow-shift` appears only for flow models.
   - The cache modes are filtered: `ucache` for UNet models, the block caches for DiT models.
     `spectrum` is offered for both.
   - An unknown model shows everything.

3. **Auto changes nothing.** Every option is optional (`sdcpp::SdOptions`, `serde(default)`).
   An empty value keeps today's command line. Offloading and VAE tiling stay automatic
   unless Expert picks On or Off. VAE tiling still follows offloading when it is Auto.

4. **Allow-lists in Rust.** Sampler, scheduler, cache mode, hires upscaler and flash
   attention values must be on the lists from `sd-cli --help`. Numbers are clamped and
   non-finite numbers are dropped. A UI value can never become another flag.

5. **Remembered and reproducible.**
   - The options persist in `localStorage` (`lokalsi.image-sd`).
   - A job stores them in `params.sd` when any is set. "Reuse parameters" in the
     Gallery restores them, in Expert.
   - `outputs.offload` records the offloading that was actually used.

6. **Out of scope.** These need files or their own view:
   - img2img and inpainting;
   - ControlNet, LoRA, IP-Adapter and PhotoMaker;
   - reference-image editing (Kontext);
   - ESRGAN upscaling, ADetailer;
   - video;
   - live preview (`--preview tae`).

## Consequences

- The image API (`/v1/images/generations`), the MCP image tool and pipelines keep the
  engine defaults (`SdOptions::default()`).
- `imageDefaults()` in the UI mirrors `sdcpp::defaults_for`. It only sets the value a
  slider starts at when Auto is switched off. Keep the two in step when a model is added.
- A newer sd.cpp build can rename options. The flag test (`expert_options_become_flags`)
  pins what is passed. Check `sd-cli --help` when the engine is bumped.
