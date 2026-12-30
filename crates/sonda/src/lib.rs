//! Lokalomat Sonda (ADR 0056): a short real test of this computer and a
//! verdict per mode. Downloads nothing, starts no engines and
//! never opens a network connection.
//!
//! [`run`] measures ([`measure`]) and then judges ([`assess`]); `assess` is a
//! pure function of the hardware profile and the measurements, so the verdicts
//! are tested with fake machines.

pub mod cpu;
pub mod gpu;
pub mod modes;
pub mod ram;

use std::time::{Duration, Instant};

use lokalsi_core::catalog::Catalog;
use lokalsi_hwprobe::{HardwareProfile, MemoryBudget, SpeedBasis};
use serde::{Deserialize, Serialize};

pub use gpu::GpuMeasure;
pub use modes::{Mode, ModeResult, Reason, Verdict};

/// Share of RAM a unified-memory GPU may use (the app's default, PRD).
const UNIFIED_PERCENT: u8 = 70;

// --- calibration (ADR 0056 §2) -----------------------------------------------
//
// The measurements replace the datasheet inputs of the app's speed model; the
// app then applies its own efficiency factors (ADR 0016). These constants turn
// what the shaders/loops reach into the datasheet-equivalent numbers.

/// Copy shader bandwidth / peak bandwidth (RTX 3090 on Vulkan: 818 of 936 GB/s).
const GPU_COPY_SHARE: f32 = 0.874;
/// FMA shader throughput / FP32 peak at boost clock as `hwprobe` computes it
/// (RTX 3090: 44.1 TFLOPS). Provisional: the GPU was busy during the first
/// run (12.7 TFLOPS at 92 % load); re-measure on an idle card (ADR 0056 table).
const GPU_FMA_SHARE: f32 = 0.85;
/// RAM triad on all cores → the "peak" the app multiplies by 0.6 for its CPU
/// cap: i5-11400F, DDR4-3200 dual channel measures 35.5 GB/s, llama.cpp
/// reaches 36 GB/s there (ADR 0016), so 35.5 × 1.69 × 0.6 ≈ 36.
const RAM_TRIAD_TO_PEAK: f32 = 1.69;
/// `matrixmultiply` f32 GFLOPS per core on the CPU the app's constants were
/// calibrated on (i5-11400F, AVX2+FMA kernel: 343 GFLOPS on 6 cores). Without
/// AVX2 a third of it.
const CPU_GEMM_PER_CORE: f32 = 57.0;
/// The measured CPU speed may move the app's constants only this far.
const CPU_RATIO_MIN: f32 = 0.5;
const CPU_RATIO_MAX: f32 = 1.25;

/// "Runs well" from this much dedicated VRAM (owner decision 5; cards report
/// a little under 8192 MB).
pub const RUNS_WELL_VRAM_MB: u64 = 7900;
/// GPU load by other programs that makes the GPU numbers unreliable.
pub const GPU_BUSY_LOAD_PERCENT: u32 = 30;
/// Free disk space models need, on at least one fixed drive.
pub const MIN_FREE_DISK_GB: u64 = 20;

/// Everything the test measured; `None` = that step failed or was skipped.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Measurements {
    pub ram_bandwidth_gbs: Option<f32>,
    pub cpu_gflops: Option<f32>,
    pub cpu_threads: usize,
    pub gpu: Option<GpuMeasure>,
    /// Free memory of the main graphics card before the test (NVIDIA only).
    #[serde(default)]
    pub gpu_free_mb: Option<u64>,
    /// GPU load by other programs before the test, in percent (NVIDIA only).
    #[serde(default)]
    pub gpu_load_percent: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Overall {
    /// A graphics card with 8 GB or more: every mode runs well.
    RunsWell,
    /// Chat runs, some modes may not.
    Runs,
    /// Chat does not run.
    WontRun,
    /// Operating system or processor the app does not support.
    Unsupported,
}

impl Overall {
    /// Does the app run here at all (the download button)?
    pub fn runs(self) -> bool {
        matches!(self, Overall::RunsWell | Overall::Runs)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Warning {
    /// No fixed drive has `MIN_FREE_DISK_GB` free.
    LowDisk { free_gb: u64 },
    /// Other programs use the graphics card now: the result may be lower
    /// than it really is.
    GpuBusy {
        used_mb: u64,
        total_mb: u64,
        load_percent: u32,
    },
    /// A measurement failed; the app's own estimate was used instead.
    Estimated,
}

/// Hardware facts shown and copied: nothing personal (ADR 0056 §6) – no
/// computer or user name, no disk labels or paths, no serial numbers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HardwareSummary {
    pub os: String,
    pub os_version: Option<String>,
    pub arch: String,
    pub cpu: String,
    pub physical_cores: Option<usize>,
    pub logical_cores: usize,
    pub cpu_features: Vec<String>,
    pub ram_mb: u64,
    pub gpus: Vec<GpuSummary>,
    pub disks: Vec<DiskSummary>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GpuSummary {
    pub name: String,
    pub vram_mb: u64,
    pub driver: Option<String>,
    pub integrated: bool,
    pub unified: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiskSummary {
    /// `ssd`, `hdd` or `unknown`.
    pub kind: String,
    pub free_gb: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub hardware: HardwareSummary,
    pub measured: Measurements,
    /// Effective throughput the verdicts used.
    pub basis: Option<SpeedBasis>,
    pub budget_mb: u64,
    pub modes: Vec<ModeResult>,
    pub overall: Overall,
    pub warnings: Vec<Warning>,
    /// How long the test took.
    pub seconds: f32,
}

/// Steps reported while [`run`] works.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Hardware,
    Memory,
    Processor,
    Graphics,
    Verdict,
}

/// The whole test: probe, measure, judge. Blocking, about 10–15 s; call it
/// off the UI thread. `on_step` is called before each step.
pub fn run(on_step: &dyn Fn(Step)) -> Report {
    let started = Instant::now();
    on_step(Step::Hardware);
    let profile = lokalsi_hwprobe::probe();
    let measured = measure(&profile, on_step);
    on_step(Step::Verdict);
    let mut report = assess(&profile, &measured, &lokalsi_core::library::platform_key());
    report.seconds = started.elapsed().as_secs_f32();
    tracing::info!(
        seconds = report.seconds,
        overall = ?report.overall,
        "sonda: done"
    );
    for m in &report.modes {
        tracing::info!(mode = ?m.mode, verdict = ?m.verdict, reason = ?m.reason, model = ?m.model, "sonda: mode");
    }
    report
}

/// Threads for the CPU tests: the physical cores (all of them work together
/// in llama.cpp and whisper.cpp).
fn cpu_threads(profile: &HardwareProfile) -> usize {
    profile
        .cpu
        .physical_cores
        .unwrap_or((profile.cpu.logical_cores / 2).max(1))
        .max(1)
}

/// Runs the micro-benchmarks (ADR 0056 §2).
pub fn measure(profile: &HardwareProfile, on_step: &dyn Fn(Step)) -> Measurements {
    let threads = cpu_threads(profile);
    on_step(Step::Memory);
    let ram_bandwidth_gbs = ram::measure(threads, profile.ram_mb, Duration::from_secs(3));
    tracing::info!(gbs = ?ram_bandwidth_gbs, threads, "sonda: RAM bandwidth");
    on_step(Step::Processor);
    let cpu_gflops = cpu::measure(threads, Duration::from_secs(3));
    tracing::info!(gflops = ?cpu_gflops, threads, "sonda: CPU GEMM");
    on_step(Step::Graphics);
    let (gpu, gpu_free_mb, gpu_load_percent) = match profile.primary_gpu() {
        Some(g) => {
            // Read before our own shaders load the card.
            let (free, load) = (g.vendor == lokalsi_hwprobe::GpuVendor::Nvidia)
                .then(|| gpu::nvidia_state(&g.name))
                .flatten()
                .unwrap_or((None, None));
            tracing::info!(free_mb = ?free, load_percent = ?load, "sonda: GPU before the test");
            let m = gpu::measure(g, Duration::from_secs(4));
            tracing::info!(measure = ?m, "sonda: GPU");
            (m, free, load)
        }
        None => {
            tracing::info!("sonda: no usable graphics card, CPU only");
            (None, None, None)
        }
    };
    Measurements {
        ram_bandwidth_gbs,
        cpu_gflops,
        cpu_threads: threads,
        gpu,
        gpu_free_mb,
        gpu_load_percent,
    }
}

/// The profile with measured numbers in place of datasheet ones.
pub fn apply(profile: &HardwareProfile, m: &Measurements) -> HardwareProfile {
    let mut p = profile.clone();
    if let Some(bw) = m.ram_bandwidth_gbs {
        p.memory_bandwidth_gbs = Some(bw * RAM_TRIAD_TO_PEAK);
    }
    if let Some(gm) = &m.gpu {
        let primary = profile.primary_gpu().map(|g| g.name.clone());
        if let Some(g) = p
            .gpus
            .iter_mut()
            .find(|g| Some(&g.name) == primary.as_ref())
        {
            if let Some(bw) = gm.bandwidth_gbs {
                g.memory_bandwidth_gbs = Some(bw / GPU_COPY_SHARE);
            }
            if let Some(t) = gm.fp32_tflops {
                g.fp32_tflops = Some(t / GPU_FMA_SHARE);
            }
        }
    }
    p
}

/// How far the measured CPU speed moves the app's per-core constants.
fn cpu_ratio(profile: &HardwareProfile, m: &Measurements) -> f32 {
    let Some(gflops) = m.cpu_gflops else {
        return 1.0;
    };
    let simd = ["avx2", "neon", "avx512f"]
        .iter()
        .any(|f| profile.cpu.has(f));
    let per_core = if simd {
        CPU_GEMM_PER_CORE
    } else {
        CPU_GEMM_PER_CORE / 3.0
    };
    let expected = per_core * profile.cpu.effective_cores();
    (gflops / expected.max(1.0)).clamp(CPU_RATIO_MIN, CPU_RATIO_MAX)
}

fn measured_budget(profile: &HardwareProfile, ratio: f32) -> MemoryBudget {
    let mut b = lokalsi_hwprobe::budget(profile, UNIFIED_PERCENT);
    if let Some(s) = b.speed.as_mut() {
        s.cpu_tflops *= ratio;
        s.cpu_stt_tflops *= ratio;
        s.estimated = false;
    }
    b
}

/// Platforms the app ships for (ADR 0011, 0029).
pub fn platform_supported(profile: &HardwareProfile, platform: &str) -> bool {
    match platform {
        "windows-x64" => profile
            .os_version
            .as_deref()
            .and_then(|v| v.split(|c: char| !c.is_ascii_digit()).next())
            .and_then(|n| n.parse::<u32>().ok())
            .is_none_or(|major| major >= 10),
        "linux-x64" | "macos-arm64" => true,
        _ => false,
    }
}

/// Verdicts for `profile` with the measurements `m` (pure, no I/O).
pub fn assess(profile: &HardwareProfile, m: &Measurements, platform: &str) -> Report {
    let catalog = Catalog::embedded().expect("embedded catalog parses");
    let measured = apply(profile, m);
    let ratio = cpu_ratio(profile, m);
    let main = measured_budget(&measured, ratio);
    let music = if modes::music_uses_gpu(profile) {
        main.clone()
    } else {
        let mut cpu_only = measured.clone();
        cpu_only.gpus.clear();
        measured_budget(&cpu_only, ratio)
    };
    let supported = platform_supported(profile, platform);
    let results = modes::evaluate(
        &catalog,
        &measured,
        &modes::Budgets {
            main: &main,
            music: &music,
        },
        platform,
        supported,
    );
    let chat = results
        .iter()
        .find(|r| r.mode == Mode::Chat)
        .map(|r| r.verdict)
        .unwrap_or(Verdict::WontRun);
    let primary = profile.primary_gpu();
    let gpu_tested = m
        .gpu
        .as_ref()
        .is_some_and(|g| g.bandwidth_gbs.is_some() && g.fp32_tflops.is_some());
    let big_card =
        primary.is_some_and(|g| !g.unified && !g.is_integrated() && g.vram_mb >= RUNS_WELL_VRAM_MB);
    let overall = if !supported {
        Overall::Unsupported
    } else if big_card && gpu_tested {
        Overall::RunsWell
    } else if chat != Verdict::WontRun {
        Overall::Runs
    } else {
        Overall::WontRun
    };

    let mut warnings = Vec::new();
    let best_free = profile
        .disks
        .iter()
        .filter(|d| !d.removable)
        .map(|d| d.available_bytes / 1_000_000_000)
        .max()
        .unwrap_or(0);
    if best_free < MIN_FREE_DISK_GB {
        warnings.push(Warning::LowDisk { free_gb: best_free });
    }
    if let Some(g) = primary {
        let used = m
            .gpu_free_mb
            .map_or(0, |free| g.vram_mb.saturating_sub(free));
        let load = m.gpu_load_percent.unwrap_or(0);
        if used > g.vram_mb / 2 || load >= GPU_BUSY_LOAD_PERCENT {
            warnings.push(Warning::GpuBusy {
                used_mb: used,
                total_mb: g.vram_mb,
                load_percent: load,
            });
        }
    }
    let gpu_missing = primary.is_some() && !gpu_tested;
    if m.ram_bandwidth_gbs.is_none() || m.cpu_gflops.is_none() || gpu_missing {
        warnings.push(Warning::Estimated);
    }

    Report {
        hardware: summary(profile),
        measured: m.clone(),
        basis: main.speed.clone(),
        budget_mb: main.main_mb,
        modes: results,
        overall,
        warnings,
        seconds: 0.0,
    }
}

pub fn summary(p: &HardwareProfile) -> HardwareSummary {
    HardwareSummary {
        os: p.os.clone(),
        os_version: p.os_version.clone(),
        arch: p.arch.clone(),
        cpu: p.cpu.brand.trim().to_string(),
        physical_cores: p.cpu.physical_cores,
        logical_cores: p.cpu.logical_cores,
        cpu_features: p.cpu.features.clone(),
        ram_mb: p.ram_mb,
        gpus: p
            .gpus
            .iter()
            .map(|g| GpuSummary {
                name: g.name.clone(),
                vram_mb: g.vram_mb,
                driver: g.driver.clone(),
                integrated: g.is_integrated(),
                unified: g.unified,
            })
            .collect(),
        disks: p
            .disks
            .iter()
            .filter(|d| !d.removable)
            .map(|d| DiskSummary {
                kind: d.kind.clone(),
                free_gb: d.available_bytes / 1_000_000_000,
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests;
