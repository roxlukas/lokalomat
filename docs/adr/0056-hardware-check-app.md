# ADR 0056: Lokalomat Sonda – a free hardware check before buying Pro

- Status: accepted (owner, 2026-12-04)
- Date: 2026-12-04
- Edition: Pro repository only (closed source, free download). The number comes from the
  shared sequence in the free repo's `CLAUDE.md` (next free there must become 0057).

## Context

Lokalomat Pro costs 239 PLN gross (194.31 PLN net; 199 PLN net when this ADR was written) with a 30-day refund. Somebody with a Core 2 Quad and
integrated graphics should learn before paying that images, music or a useful chat
will not run, instead of buying and asking for a refund.

The owner decided (2026-12-04):

- a separate small program with its own installer, not a mode of the Pro app;
- free download, closed binary built from this repository, never in the free repo;
- a short REAL test of the hardware: no model downloads, no engines started;
- a plain verdict per Pro mode: "pójdzie" / "pójdzie wolno" / "nie pójdzie", with one
  short reason;
- the shop page links to it later (the shop is out of scope here).

What exists today (free crates, vendored):

- `lokalsi-hwprobe::probe()` – CPU (name, cores, P/E split, AVX2/AVX-512/NEON), RAM,
  GPUs (NVML on NVIDIA, DXGI/sysfs/IOKit for the rest), disks, backends. On this PC
  (RTX 3090, i5-11400F) it prints `main_mb 24064`, `offload_mb 61319`,
  `gpu_bandwidth_gbs 421`, `gpu_tflops 66` (ADR 0016 efficiency × datasheet peak).
- `fit::budget` / `llm_fit` / `music_fit` – how much of a model fits (ADR 0014, 0021,
  0022).
- `speed::speed_basis` + `speed::estimate` – the roofline speed model with the
  Fast / Usable / Slow / TooSlow tiers of ADR 0016, calibrated on real machines.
- `lokalsi_core::speed::workload(model, variant)` – catalog entry → workload.

The weak spot for a buyer check: `speed_basis` takes GPU bandwidth and TFLOPS from the
datasheet table `catalog/hardware.json`, and guesses from the VRAM size when the GPU is
unknown (`estimated: true`). CPU numbers are per-core constants. A real measurement
replaces exactly these inputs.

## Decision

### 1. App shape

**Tauri 2 + Svelte 5**, new app **Lokalomat Sonda** in `apps/sonda` (crate `lokalomat-sonda`,
identifier `pl.aitransformation.lokalomat.sonda`; the name is the same in Polish and
English), logic in a new crate `crates/sonda` (`lokalomat-sonda-core`).

- Reuses the free UI tokens and bundled fonts through the `@free` alias (ADR 0010), the
  free `t()` setup with its own `locales/pl.json` / `en.json`, and the release tooling
  we already have (NSIS / `.deb` / AppImage, ADR 0029).
- One window, three screens: start ("Sprawdź komputer", what it does in one sentence),
  progress (one line per step, ~15 s), result (one row per mode).
- No updater, no tray, no settings, no licence, no network permission in the Tauri
  capabilities. The app never opens a socket.
- Lighter options considered: a console program (cheapest, but a buyer won't run it), an
  `egui` single exe (no installer needed, ~5 MB, but a second UI stack and no shared
  tokens/fonts/texts). Tauri wins on consistency; the installer is ~7 MB on Windows.

### 2. What is measured and how

All steps run in the Rust backend, one after another, each with a time cap. Results
replace the datasheet/constant inputs of `SpeedBasis`; everything else (fit, tiers)
stays the app's own code.

| Step | How | Time |
|---|---|---|
| Hardware list | `lokalsi_hwprobe::probe()` (CPU, features, RAM, GPUs, disks, OS) | < 1 s |
| Free memory now | NVML `memory_info` on NVIDIA; DXGI `QueryVideoMemoryInfo` on Windows for AMD/Intel; Vulkan `VK_EXT_memory_budget` on Linux; Metal `recommendedMaxWorkingSetSize` on Apple | < 1 s |
| RAM bandwidth | Rust, all cores, read + copy over 2 × 256 MB buffers (STREAM-like triad), best of 3 | ≈ 2 s |
| CPU compute | f32 GEMM with the `gemm` crate (runtime AVX2 / AVX-512 / NEON dispatch, all cores), 1024² blocks, best of 3 | ≈ 3 s |
| GPU bandwidth | `wgpu` compute shader copying a 256 MB storage buffer, 20 passes, timestamp queries | ≈ 2 s per GPU |
| GPU compute | `wgpu` compute shader, long FMA chains on f32 (vec4), enough work groups to fill the GPU | ≈ 2 s per GPU |
| VRAM check | allocate `wgpu` buffers in 256 MB steps up to the budget the app would use, then free them | ≈ 1 s |

- `wgpu` covers all four vendors with one code path: Vulkan or DX12 on Windows (NVIDIA,
  AMD, Intel), Vulkan on Linux, Metal on macOS. No CUDA toolkit, no ROCm, no driver
  installs. Integrated GPUs are measured too but, as in the app, do not count as a GPU
  budget (`MIN_USEFUL_VRAM_MB`, ADR 0016); their number only feeds the reason text.
- **CPU only** (no GPU, or `wgpu` finds no adapter): the first four steps run, the
  verdicts use the CPU basis like the app does on such machines.
- Measured raw numbers are turned into the app's effective numbers with fixed
  calibration factors, so the existing ADR 0016 constants stay valid:
  `effective_bw = measured_bw / MEASURED_BW_SHARE × <vendor BW_EFF>` and
  `effective_tflops = measured_fp32 / MEASURED_FMA_SHARE × <vendor COMPUTE_EFF>`.
  `MEASURED_*_SHARE` (what the shader reaches of the datasheet peak) is calibrated on
  the RTX 3090 here, then checked on the RTX 2070 PC, the Ryzen APU (Ubuntu Server) and
  the NUC; results go to a table in this ADR. CPU: measured RAM bandwidth and
  GEMM GFLOPS replace `CPU_RAM_BW_CAP` and the per-core GFLOPS constants, with the same
  kind of share factor.
- When a measurement fails or times out, that input falls back to the app's own
  estimate (`speed_basis`), and the result says "oszacowane" in the details.
- **Total time**: about 10–15 s with one discrete GPU, under 25 s with two GPUs on a
  slow PC. Hard cap 30 s; the progress screen shows each step.
- The machine must stay usable: buffers are freed after each step, the GPU test runs
  short dispatches (no driver timeout, TDR on Windows is 2 s per dispatch).

### 3. Verdict per mode

Modes shown (Pro's Workshop and the most important extras):

| Mode (UI) | Catalog model the verdict uses | Kind |
|---|---|---|
| Czat | `qwen3.5-4b` Q4_K_M (a typical everyday model) | Llm |
| Asystent z narzędziami (agents, local server) | `qwen3.5-9b` Q4_K_M | Llm |
| Obrazy | `z-image-turbo` Q4_K | Image |
| Zamiana mowy na tekst | `whisper-large-v3-turbo` q5_0, fallback `whisper-small` | Stt |
| Czytanie na głos | `piper-pl-darkman` (basic) and `chatterbox-multilingual` (natural voice) | Tts / TtsAutoregressive |
| Piosenki | `ace-step-1.5` (lightest variant that fits) | Music |

The mapping of ADR 0016 tiers:

| Tier (`Speed`) | Verdict |
|---|---|
| Fast, Usable | **pójdzie** |
| Slow | **pójdzie wolno** |
| TooSlow, or fit WontRun | **nie pójdzie** |

- Fit uses `fit::budget` with the measured free memory where it is lower than the
  total (with a note "zamknij inne programy" when other apps hold much VRAM/RAM).
- The reason is one short sentence picked from a fixed list: "za mało pamięci",
  "potrzebna karta graficzna", "procesor bez AVX2", "za wolna pamięć", "karta za
  słaba", "system nieobsługiwany", "mało miejsca na dysku". Numbers (tok/s, seconds per
  image, × real time, GB) go to an expandable "Szczegóły" row.
- Hard rules on top of the speed model: unsupported platform (Windows on ARM, Intel
  Mac, 32-bit, Windows < 10, Linux without glibc 2.39) → all modes "nie pójdzie, system
  nieobsługiwany"; music without NVIDIA/Apple GPU uses the CPU numbers (PyTorch has no
  AMD/Intel path in our install, ADR 0022); free disk < 20 GB on every drive → warning
  line, not a red verdict.
- An overall line at the top: with a discrete GPU of 8 GB or more always "Kup śmiało"
  (owner decision 5); otherwise "Lokalomat Pro pójdzie na tym komputerze" when chat runs,
  "pójdzie, ale bez obrazów i piosenek" etc. when some modes fail, "Nie kupuj Pro na ten
  komputer" when chat does not run.

**Staying in sync with the catalog.** The app embeds `vendor/lokalomat/catalog/
models.json` and `hardware.json` at build time (`include_str!`), the same files the Pro
release of the same commit ships, and uses the free `fit` / `speed` code, not a copy.
The reference model ids live in one table in `crates/sonda/src/modes.rs`; a unit test
fails when an id or variant disappears from the catalog, so a catalog change breaks the
build instead of drifting. The checker is released together with every Pro release
(same version number), so a new calibration or a new model in the app reaches the check.

### 4. Platforms

- Windows 10/11 x64 and Linux x64 (Ubuntu 24.04/26.04, ADR 0011) first; built with
  `scripts/release-pro.mjs` extended by a `sonda` target on this PC and on the NUC.
- macOS arm64: the code paths (Metal via `wgpu`, NEON via `gemm`, Apple unified memory
  budget) are written and unit-tested, the build waits for a Mac or CI like the Pro app
  (ADR 0029). Until then the shop says "macOS wkrótce".

### 5. Installer and signing

- Windows: NSIS installer (`Lokalomat-Sonda_<version>_x64-setup.exe`), per-user
  install, no admin rights. Also a portable `.exe` zip
  for people who don't want to install anything.
- Linux: `.deb` and AppImage.
- Signing: no Authenticode yet, same as the Pro app (ADR 0029 §5); SmartScreen may warn.
  The files' sha256 sums are published on the download page. No updater, so no updater
  key is involved.
- Files go to the shop folder next to the Pro installers.

### 6. Logging and privacy

- `tracing`, Normal / Verbose like the app (ADR 0004), log file in
  `%LOCALAPPDATA%\Lokalomat Sonda\logs` (Linux `~/.local/share/...`), kept 7 days.
- Logged: OS name and version, CPU model, core counts and features, RAM size, GPU
  names, VRAM, driver version, each measured number, each verdict and reason.
- Never logged or shown in the copyable report: computer name, user name, paths with
  the user name, disk labels and serial numbers, MAC/IP addresses, GPU/board serials.
  Disks appear only as "SSD/HDD, free GB".
- Nothing leaves the PC (no network). A "Kopiuj wynik" button copies the same
  plain-text report the screen shows to the clipboard (owner: clipboard only, no file,
  no sending); the buyer pastes it into an e-mail to support.

## Delivery (small PRs against `main`)

1. This ADR.
2. `crates/sonda`: measurements (RAM/CPU/`wgpu` GPU), calibration, verdict table,
   unit tests with fake profiles (RTX 3090, RTX 2070, Core 2 Quad + iGPU, Ryzen APU,
   Apple M2) and the catalog sync test; example `cargo run -p lokalomat-sonda-core
   --example sonda` printing the report.
3. `apps/sonda`: Tauri shell + Svelte UI (start / progress / result), texts pl/en,
   vitest + svelte-check.
4. Release: `release-pro.mjs sonda`, installer on this PC, run on the RTX 3090 with the
   timing and the report in the PR; calibration table filled from the lab machines
   (separate session for the lab runs).

## Owner decisions (2026-12-04)

1. Name: **Lokalomat Sonda**.
2. Result: a "Kopiuj wynik" button copies the report to the clipboard; no file, no
   sending from the app.
3. A "Kup Pro" button linking to the shop (`PRO_URL`) appears only when chat runs
   ("pójdzie" or "pójdzie wolno"); otherwise the line "Nie kupuj Pro na ten komputer".
4. The verdict uses a typical model per mode (table in §3), not the smallest model that
   runs at all.
5. **Clear "KUP" for 8 GB of VRAM and more.** A discrete GPU with at least 8 GB of
   dedicated memory (≥ 7900 MB as reported, cards show slightly less than 8192), that
   passed the GPU test, on a supported system, always gets the top line
   "Kup śmiało – Lokalomat Pro pójdzie na tym komputerze" and the "Kup Pro" button,
   whatever the single modes say. The mode rows stay honest below it (e.g. songs
   "pójdzie wolno" on 8 GB). Below 8 GB the overall line follows chat as in §3.

## Implementation notes (PR 2, `crates/sonda`)

Changes against the plan above, decided while building:

- **Verdicts use the card's full memory, not what is free now.** Free memory is read
  (NVML) only for a warning: on the owner's PC Ollama held 21–23 GB of the 24 GB, and a
  verdict from free memory would have said "nie pójdzie" on an RTX 3090. Instead a
  `gpu_busy` warning ("zamknij inne programy i sprawdź jeszcze raz") appears when other
  programs hold over half of the memory or load the GPU at 30 % or more (NVML, read
  before our shaders run).
- **No VRAM allocation step.** On Windows the driver moves buffers to system RAM when
  VRAM is full, so an allocation that succeeds proves nothing. Free memory on AMD/Intel
  (DXGI, `VK_EXT_memory_budget`) is left for later; NVIDIA covers most buyers.
- **CPU compute** is measured with one single-threaded `matrixmultiply` SGEMM per
  physical core at the same time (AVX2+FMA, SSE2 or NEON kernels at run time). The
  ratio to what the app's constants expect moves the app's CPU numbers by 0.5–1.25×,
  so the AVX-512 / AVX2 / plain classes of ADR 0016 stay as they are.
- **RAM** counts four transfers per triad element (two reads, write-allocate, write).
- **Tie between candidates**: the earlier reference wins, so "Czytanie na głos" shows
  the natural voice (Chatterbox) when it runs, Piper only when Chatterbox does not.
- Whole test on the RTX 3090 PC: **2.4–3.1 s** (the time budget of 30 s is far away).

Calibration so far (this PC, i5-11400F, DDR4-3200, RTX 3090, Windows 11):

| Measurement | Result | Constant |
|---|---|---|
| RAM triad, 6 threads | 35.5–36.0 GB/s | `RAM_TRIAD_TO_PEAK` 1.69 (→ 36 GB/s, the llama.cpp figure of ADR 0016) |
| SGEMM, 6 threads | 343–354 GFLOPS | `CPU_GEMM_PER_CORE` 57 |
| GPU copy, Vulkan | 818 GB/s (card at 92 % load by Ollama, 1st run) | `GPU_COPY_SHARE` 0.874 of 936 GB/s |
| GPU FMA, Vulkan | 12.7–13.6 TFLOPS at 90 % load | `GPU_FMA_SHARE` 0.85 **provisional**: re-measure on an idle card |

Still to measure: the RTX 3090 idle, the RTX 2070 PC, the Ryzen APU (Ubuntu Server) and the
NUC, in a separate lab session.

## Consequences

- One more binary per release; its version follows Pro.
- The measured basis may later replace the datasheet table in the Pro app's own wizard
  too (separate decision).
- `wgpu` and `gemm` are new dependencies, only in the checker.
