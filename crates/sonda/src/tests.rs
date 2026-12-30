//! Verdicts on fake machines (ADR 0056 §3).

use super::*;
use lokalsi_hwprobe::{CpuInfo, DiskInfo, GpuInfo, GpuVendor};

fn disk(free_gb: u64) -> DiskInfo {
    DiskInfo {
        name: "label".into(),
        mount_point: "C:\\".into(),
        total_bytes: 500_000_000_000,
        available_bytes: free_gb * 1_000_000_000,
        removable: false,
        kind: "ssd".into(),
    }
}

fn cpu(brand: &str, cores: usize, features: &[&str]) -> CpuInfo {
    CpuInfo {
        brand: brand.into(),
        physical_cores: Some(cores),
        logical_cores: cores * 2,
        features: features.iter().map(|f| f.to_string()).collect(),
        ..Default::default()
    }
}

fn gpu(vendor: GpuVendor, name: &str, vram_mb: u64, integrated: bool) -> GpuInfo {
    GpuInfo {
        vendor,
        name: name.into(),
        vram_mb,
        integrated: Some(integrated),
        source: "os".into(),
        ..Default::default()
    }
}

fn pc(os_version: &str, cpu: CpuInfo, ram_gb: u64, gpus: Vec<GpuInfo>) -> HardwareProfile {
    HardwareProfile {
        os: "windows".into(),
        os_version: Some(os_version.into()),
        arch: "x86_64".into(),
        cpu,
        ram_mb: ram_gb * 1024,
        gpus,
        disks: vec![disk(200)],
        ..Default::default()
    }
}

fn measured(ram: f32, cpu: f32, gpu: Option<(f32, f32)>) -> Measurements {
    Measurements {
        ram_bandwidth_gbs: Some(ram),
        cpu_gflops: Some(cpu),
        cpu_threads: 4,
        gpu: gpu.map(|(bw, tf)| GpuMeasure {
            adapter: "test".into(),
            api: "vulkan".into(),
            bandwidth_gbs: Some(bw),
            fp32_tflops: Some(tf),
        }),
        gpu_free_mb: None,
        gpu_load_percent: None,
    }
}

fn verdict(r: &Report, mode: Mode) -> &ModeResult {
    r.modes.iter().find(|m| m.mode == mode).unwrap()
}

fn rtx3090() -> HardwareProfile {
    pc(
        "11 (26300)",
        cpu("Intel(R) Core(TM) i5-11400F", 6, &["avx2", "avx512f"]),
        64,
        vec![gpu(
            GpuVendor::Nvidia,
            "NVIDIA GeForce RTX 3090",
            24576,
            false,
        )],
    )
}

#[test]
fn rtx_3090_runs_well_and_everything_runs() {
    let r = assess(
        &rtx3090(),
        &measured(30.0, 360.0, Some((800.0, 30.0))),
        "windows-x64",
    );
    assert_eq!(r.overall, Overall::RunsWell);
    assert!(r.overall.runs());
    for m in &r.modes {
        assert_eq!(m.verdict, Verdict::Runs, "{:?}: {:?}", m.mode, m.reason);
        assert_eq!(m.reason, Reason::OnGpu, "{:?}", m.mode);
    }
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
}

#[test]
fn eight_gb_card_runs_well() {
    let p = pc(
        "10 (19045)",
        cpu("Intel(R) Core(TM) i7-9700", 8, &["avx2"]),
        16,
        vec![gpu(
            GpuVendor::Nvidia,
            "NVIDIA GeForce RTX 2070",
            8192,
            false,
        )],
    );
    let r = assess(
        &p,
        &measured(25.0, 400.0, Some((380.0, 6.5))),
        "windows-x64",
    );
    assert_eq!(r.overall, Overall::RunsWell);
    assert_eq!(verdict(&r, Mode::Chat).verdict, Verdict::Runs);
}

#[test]
fn eight_gb_card_whose_test_failed_is_not_a_clear_yes() {
    let p = pc(
        "11 (22631)",
        cpu("AMD Ryzen 5 5600", 6, &["avx2"]),
        32,
        vec![gpu(GpuVendor::Amd, "AMD Radeon RX 6600", 8176, false)],
    );
    let mut m = measured(30.0, 400.0, None);
    m.gpu = None;
    let r = assess(&p, &m, "windows-x64");
    assert_eq!(r.overall, Overall::Runs);
    assert!(r.warnings.contains(&Warning::Estimated));
}

#[test]
fn core2quad_with_integrated_graphics_does_not_run() {
    let p = pc(
        "10 (19045)",
        cpu("Intel(R) Core(TM)2 Quad CPU Q6600", 4, &[]),
        4,
        vec![gpu(GpuVendor::Intel, "Intel(R) G33/G31 Express", 256, true)],
    );
    let r = assess(&p, &measured(5.0, 12.0, None), "windows-x64");
    assert_eq!(r.overall, Overall::WontRun);
    assert!(!r.overall.runs());
    assert_eq!(verdict(&r, Mode::Chat).verdict, Verdict::WontRun);
    let images = verdict(&r, Mode::Images);
    assert_eq!(images.verdict, Verdict::WontRun);
    assert_eq!(images.reason, Reason::NeedsGpu);
    assert_eq!(verdict(&r, Mode::Music).verdict, Verdict::WontRun);
}

#[test]
fn old_cpu_without_avx2_says_so() {
    // Enough RAM for the chat model, but SSE only.
    let p = pc(
        "10 (19045)",
        cpu("Intel(R) Core(TM)2 Quad CPU Q9650", 4, &[]),
        16,
        vec![],
    );
    let r = assess(&p, &measured(6.0, 12.0, None), "windows-x64");
    let chat = verdict(&r, Mode::Chat);
    assert_ne!(chat.verdict, Verdict::Runs);
    if chat.verdict == Verdict::WontRun {
        assert_eq!(chat.reason, Reason::NoAvx2);
    }
}

#[test]
fn ryzen_apu_runs_chat_but_not_images() {
    let mut p = pc(
        "24.04",
        cpu("AMD Ryzen 5 7430U with Radeon Graphics", 6, &["avx2"]),
        16,
        vec![gpu(GpuVendor::Amd, "AMD Radeon Graphics", 512, true)],
    );
    p.os = "linux".into();
    let r = assess(&p, &measured(30.0, 300.0, None), "linux-x64");
    assert_eq!(r.overall, Overall::Runs);
    assert_eq!(verdict(&r, Mode::Chat).verdict, Verdict::Runs);
    assert_eq!(verdict(&r, Mode::Chat).reason, Reason::OnCpu);
    assert_eq!(verdict(&r, Mode::Images).verdict, Verdict::WontRun);
    assert_eq!(verdict(&r, Mode::Images).reason, Reason::NeedsGpu);
    assert_ne!(verdict(&r, Mode::Speech).verdict, Verdict::WontRun);
}

#[test]
fn apple_m2_runs_without_the_clear_line() {
    let mut p = pc(
        "15.1",
        cpu("Apple M2", 8, &["neon"]),
        16,
        vec![GpuInfo {
            vendor: GpuVendor::Apple,
            name: "Apple M2".into(),
            vram_mb: 16384,
            unified: true,
            source: "os".into(),
            memory_bandwidth_gbs: Some(100.0),
            fp32_tflops: Some(3.6),
            ..Default::default()
        }],
    );
    p.os = "macos".into();
    p.arch = "aarch64".into();
    let r = assess(&p, &measured(60.0, 400.0, Some((85.0, 3.0))), "macos-arm64");
    assert_eq!(r.overall, Overall::Runs);
    assert_eq!(verdict(&r, Mode::Chat).verdict, Verdict::Runs);
}

#[test]
fn windows_on_arm_is_unsupported() {
    let r = assess(&rtx3090(), &measured(30.0, 360.0, None), "windows-arm64");
    assert_eq!(r.overall, Overall::Unsupported);
    assert!(!r.overall.runs());
    assert!(r.modes.iter().all(|m| m.reason == Reason::Unsupported));
}

#[test]
fn windows_8_is_unsupported() {
    let mut p = rtx3090();
    p.os_version = Some("8.1 (9600)".into());
    assert!(!platform_supported(&p, "windows-x64"));
    p.os_version = Some("10 (19045)".into());
    assert!(platform_supported(&p, "windows-x64"));
}

#[test]
fn music_on_amd_uses_the_cpu() {
    let p = pc(
        "11 (22631)",
        cpu("AMD Ryzen 7 7700", 8, &["avx2", "avx512f"]),
        32,
        vec![gpu(GpuVendor::Amd, "AMD Radeon RX 7900 XTX", 24560, false)],
    );
    let r = assess(
        &p,
        &measured(50.0, 600.0, Some((800.0, 50.0))),
        "windows-x64",
    );
    assert_eq!(r.overall, Overall::RunsWell);
    assert_eq!(verdict(&r, Mode::Images).reason, Reason::OnGpu);
    let music = verdict(&r, Mode::Music);
    assert_ne!(music.reason, Reason::OnGpu);
}

#[test]
fn warnings_for_busy_gpu_and_full_disk() {
    let mut p = rtx3090();
    p.disks = vec![disk(5)];
    let mut m = measured(30.0, 360.0, Some((800.0, 30.0)));
    m.gpu_free_mb = Some(4000);
    let r = assess(&p, &m, "windows-x64");
    assert!(r.warnings.contains(&Warning::LowDisk { free_gb: 5 }));
    assert!(
        r.warnings
            .iter()
            .any(|w| matches!(w, Warning::GpuBusy { .. }))
    );
    // A busy card does not change the verdict (it is judged on its full size).
    assert_eq!(r.overall, Overall::RunsWell);
}

#[test]
fn summary_has_no_disk_labels_or_paths() {
    let r = assess(&rtx3090(), &measured(30.0, 360.0, None), "windows-x64");
    let json = serde_json::to_string(&r).unwrap();
    assert!(!json.contains("label"));
    assert!(!json.contains("C:\\\\"));
}

#[test]
fn cpu_ratio_is_clamped() {
    let p = rtx3090();
    let fast = cpu_ratio(&p, &measured(30.0, 100_000.0, None));
    let slow = cpu_ratio(&p, &measured(30.0, 1.0, None));
    assert_eq!(fast, CPU_RATIO_MAX);
    assert_eq!(slow, CPU_RATIO_MIN);
}

#[test]
fn gpu_load_by_other_programs_warns() {
    let mut m = measured(30.0, 360.0, Some((800.0, 13.0)));
    m.gpu_load_percent = Some(92);
    let r = assess(&rtx3090(), &m, "windows-x64");
    assert!(r.warnings.iter().any(|w| matches!(
        w,
        Warning::GpuBusy {
            load_percent: 92,
            ..
        }
    )));
}
