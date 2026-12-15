# ADR 0066: Linux arm64 and the DGX Spark

- Status: accepted
- Date: 2026-12-15

## Context

ADR 0011 lists Windows, macOS and Linux on x86-64. The owner wants Lubito on the
NVIDIA DGX Spark (GB10 Grace Blackwell, arm64, DGX OS on Ubuntu 24.04, 128 GB of memory
shared by the CPU and the GPU). A test build on a Raspberry Pi 4B (Ubuntu 22.04, 4 GB
RAM, 12 GB swap, desktop off) showed the app itself builds for arm64 without changes
(about 44 minutes, `.deb` and AppImage), but on arm64 it would find no chat engine and
mark every model as not supported here.

## Decision

1. **Engine builds** (`catalog/engines/llama-cpp.json`): llama.cpp's own Ubuntu arm64
   builds for the platform `linux-arm64`: `linux-arm64-cuda13` (CUDA 13.5 + cudart,
   driver 580 or newer, the Spark), `linux-arm64-vulkan` and `linux-arm64-cpu`. The
   usual order applies: CUDA → Vulkan → CPU. Upstream builds them on Ubuntu 24.04:
   they need glibc 2.38 (and GLIBCXX_3.4.32), so they carry `min_glibc: "2.38"` and
   an Ubuntu 22.04 host gets no engine instead of one that cannot start.
2. **Models** (`catalog/models.json`): every variant that runs on `linux-x64` also
   lists `linux-arm64`; the GGUF files are the same.
3. **Unified NVIDIA memory** (`crates/hwprobe/src/gpu.rs`): GB10 (and Jetson) report
   no memory size of their own (NVML error, `[N/A]` in `nvidia-smi`). An NVIDIA GPU
   with 0 MB is treated like Apple Silicon: `unified`, memory = system RAM, budget =
   RAM × the unified share (default 70%). `catalog/hardware.json` knows GB10:
   48 SM, 6144 cores, 273 GB/s.
4. **Builds**: released from 0.3.4 on, built natively on a Raspberry Pi 4B with Ubuntu
   24.04 arm64 (no container needed: the host already has the oldest supported glibc).
   `release.mjs` names the updater entry `linux-aarch64` (file `platforms-linux-arm64.json`),
   so installed arm64 copies update like the x64 ones. Steps in the release skill
   (`.claude/skills/build-and-deploy`, §4).

## Consequences

- whisper.cpp, stable-diffusion.cpp, mcp-grafana and the agent programs still have
  no `linux-arm64` builds: those modes stay unavailable on arm64 for now.
- Checked on the Raspberry Pi (Ubuntu 22.04, virtual display): the app starts, the
  wizard reads the hardware (Cortex-A72, CPU only), models download and are verified,
  `linux-arm64-cpu` downloads and installs, but `llama-server` stops at once with
  "GLIBC_2.38 not found" – the reason for `min_glibc` above. After upgrading the Pi
  to Ubuntu 24.04 (glibc 2.39) and a clean build, the whole chat works: LFM2.5 1.2B
  Q4_K_M answered at 2.2 tokens/s (CPU only; the app had promised "fast", the CPU
  speed estimate is too high for a Cortex-A72). The update check failed
  because `latest.json` had no `linux-aarch64` entry (fixed by decision 4).
- Not yet checked on a real DGX Spark: the CUDA build, NVML on GB10, speed estimates
  and a whole chat.
