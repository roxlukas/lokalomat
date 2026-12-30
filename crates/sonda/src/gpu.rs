//! GPU micro-benchmarks through `wgpu` (ADR 0056 §2): one code path for
//! NVIDIA, AMD, Intel and Apple on Vulkan, DX12 or Metal. Two short compute
//! shaders: a buffer copy (memory bandwidth) and long FMA chains (FP32
//! throughput). Every dispatch stays far below the Windows driver timeout.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use wgpu::util::DeviceExt;

/// What the shaders measured on one adapter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GpuMeasure {
    /// Adapter name as the driver reports it.
    pub adapter: String,
    /// `vulkan`, `dx12` or `metal`.
    pub api: String,
    pub bandwidth_gbs: Option<f32>,
    pub fp32_tflops: Option<f32>,
}

const COPY_SHADER: &str = r#"
@group(0) @binding(0) var<storage, read> src: array<vec4<f32>>;
@group(0) @binding(1) var<storage, read_write> dst: array<vec4<f32>>;

@compute @workgroup_size(256)
fn main(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
    let i = gid.x + gid.y * groups.x * 256u;
    if (i < arrayLength(&src)) {
        dst[i] = src[i];
    }
}
"#;

/// Iterations of the FMA loop; each does 8 chains × 4 lanes × 2 FLOPs.
const FMA_ITERS: u32 = 256;
const FMA_FLOPS_PER_ITER: f64 = 8.0 * 4.0 * 2.0;
const FMA_GROUPS: u32 = 4096;

const FMA_SHADER: &str = r#"
@group(0) @binding(0) var<storage, read_write> out: array<vec4<f32>>;

@compute @workgroup_size(256)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let s = f32(gid.x) * 1e-9;
    var a = vec4<f32>(s, s + 0.1, s + 0.2, s + 0.3);
    var b = a + 0.01; var c = a + 0.02; var d = a + 0.03;
    var e = a + 0.04; var f = a + 0.05; var g = a + 0.06; var h = a + 0.07;
    let m = vec4<f32>(0.99991);
    let k = vec4<f32>(0.00007);
    for (var i = 0u; i < ITERSu; i = i + 1u) {
        a = fma(a, m, k); b = fma(b, m, k); c = fma(c, m, k); d = fma(d, m, k);
        e = fma(e, m, k); f = fma(f, m, k); g = fma(g, m, k); h = fma(h, m, k);
    }
    out[gid.x] = a + b + c + d + e + f + g + h;
}
"#;

/// PCI vendor ids as `wgpu` reports them.
fn vendor_id(vendor: lokalsi_hwprobe::GpuVendor) -> Option<u32> {
    use lokalsi_hwprobe::GpuVendor::*;
    match vendor {
        Nvidia => Some(0x10de),
        Amd => Some(0x1002),
        Intel => Some(0x8086),
        Apple => Some(0x106b),
        Other => None,
    }
}

fn api_name(backend: wgpu::Backend) -> &'static str {
    match backend {
        wgpu::Backend::Vulkan => "vulkan",
        wgpu::Backend::Dx12 => "dx12",
        wgpu::Backend::Metal => "metal",
        _ => "other",
    }
}

/// Picks the adapter of `gpu`: same vendor, name match preferred, Vulkan
/// before DX12 (the engines use CUDA or Vulkan), never a software renderer.
fn pick_adapter(
    adapters: Vec<wgpu::Adapter>,
    gpu: &lokalsi_hwprobe::GpuInfo,
) -> Option<wgpu::Adapter> {
    let want_vendor = vendor_id(gpu.vendor);
    let want_name = gpu.name.to_ascii_lowercase();
    adapters
        .into_iter()
        .filter(|a| {
            let info = a.get_info();
            !matches!(
                info.device_type,
                wgpu::DeviceType::Cpu | wgpu::DeviceType::Other
            ) && want_vendor.is_none_or(|v| info.vendor == v)
        })
        .max_by_key(|a| {
            let info = a.get_info();
            let name = info.name.to_ascii_lowercase();
            let name_match = name.contains(&want_name) || want_name.contains(&name);
            let api = match info.backend {
                wgpu::Backend::Vulkan | wgpu::Backend::Metal => 2,
                wgpu::Backend::Dx12 => 1,
                _ => 0,
            };
            (name_match as u8, api)
        })
}

/// Measures `gpu`; `None` when no matching adapter or device can be opened.
pub fn measure(gpu: &lokalsi_hwprobe::GpuInfo, budget: Duration) -> Option<GpuMeasure> {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = wgpu::Backends::PRIMARY;
    let instance = wgpu::Instance::new(desc);
    let adapters = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::PRIMARY));
    let adapter = pick_adapter(adapters, gpu)?;
    let info = adapter.get_info();
    tracing::info!(adapter = %info.name, api = api_name(info.backend), "sonda: GPU adapter");
    let limits = adapter.limits();
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("sonda"),
        required_limits: limits.clone(),
        ..Default::default()
    }))
    .map_err(|e| tracing::warn!(error = %e, "sonda: no GPU device"))
    .ok()?;
    let half = budget / 2;
    let bandwidth_gbs = copy_bandwidth(&device, &queue, &limits, half);
    let fp32_tflops = fma_throughput(&device, &queue, half);
    Some(GpuMeasure {
        adapter: info.name,
        api: api_name(info.backend).into(),
        bandwidth_gbs,
        fp32_tflops,
    })
}

/// Runs `encode` `reps` times in one submission and returns the wall time.
fn timed(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    reps: u32,
    encode: &dyn Fn(&mut wgpu::ComputePass),
) -> Duration {
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        for _ in 0..reps {
            encode(&mut pass);
        }
    }
    let started = Instant::now();
    queue.submit([encoder.finish()]);
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    started.elapsed()
}

/// Repeats the work until about `budget` is spent; returns the best rate of
/// `work_per_rep / seconds per rep`.
fn best_rate(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    budget: Duration,
    work_per_rep: f64,
    encode: &dyn Fn(&mut wgpu::ComputePass),
) -> Option<f64> {
    // Warm-up: compiles the pipeline, wakes the clocks.
    let first = timed(device, queue, 2, encode).as_secs_f64() / 2.0;
    // Aim for about 100 ms per submission, at most 400 dispatches.
    let reps = ((0.1 / first.max(1e-6)) as u32).clamp(2, 400);
    let started = Instant::now();
    let mut best: Option<f64> = None;
    for round in 0..8 {
        let secs = timed(device, queue, reps, encode).as_secs_f64();
        if secs > 0.0 {
            let rate = work_per_rep * reps as f64 / secs;
            best = Some(best.map_or(rate, |b: f64| b.max(rate)));
        }
        if round >= 1 && started.elapsed() > budget {
            break;
        }
    }
    best
}

fn copy_bandwidth(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    limits: &wgpu::Limits,
    budget: Duration,
) -> Option<f32> {
    let bytes = (128u64 << 20)
        .min(limits.max_storage_buffer_binding_size)
        .min(limits.max_buffer_size)
        / 16
        * 16;
    let elements = (bytes / 16) as u32;
    let src = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("sonda-src"),
        contents: &vec![0u8; bytes as usize],
        usage: wgpu::BufferUsages::STORAGE,
    });
    let dst = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sonda-dst"),
        size: bytes,
        usage: wgpu::BufferUsages::STORAGE,
        mapped_at_creation: false,
    });
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sonda-copy"),
        source: wgpu::ShaderSource::Wgsl(COPY_SHADER.into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("sonda-copy"),
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: src.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: dst.as_entire_binding(),
            },
        ],
    });
    let groups = elements.div_ceil(256);
    let max = limits.max_compute_workgroups_per_dimension.max(1);
    let (gx, gy) = if groups <= max {
        (groups, 1)
    } else {
        (max, groups.div_ceil(max))
    };
    let encode = |pass: &mut wgpu::ComputePass| {
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(gx, gy, 1);
    };
    // One read and one write per element.
    let rate = best_rate(device, queue, budget, 2.0 * bytes as f64, &encode)?;
    Some((rate / 1e9) as f32)
}

fn fma_throughput(device: &wgpu::Device, queue: &wgpu::Queue, budget: Duration) -> Option<f32> {
    let invocations = u64::from(FMA_GROUPS) * 256;
    let out = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("sonda-fma"),
        size: invocations * 16,
        usage: wgpu::BufferUsages::STORAGE,
        mapped_at_creation: false,
    });
    let source = FMA_SHADER.replace("ITERS", &FMA_ITERS.to_string());
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sonda-fma"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("sonda-fma"),
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: out.as_entire_binding(),
        }],
    });
    let encode = |pass: &mut wgpu::ComputePass| {
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(FMA_GROUPS, 1, 1);
    };
    let flops = invocations as f64 * f64::from(FMA_ITERS) * FMA_FLOPS_PER_ITER;
    let rate = best_rate(device, queue, budget, flops, &encode)?;
    Some((rate / 1e12) as f32)
}

/// What other programs do with an NVIDIA card right now (NVML), matched by
/// name: free memory in MB and the GPU load in percent.
pub fn nvidia_state(name: &str) -> Option<(Option<u64>, Option<u32>)> {
    let nvml = nvml_wrapper::Nvml::init().ok()?;
    let count = nvml.device_count().ok()?;
    (0..count).find_map(|i| {
        let device = nvml.device_by_index(i).ok()?;
        if !device.name().ok()?.eq_ignore_ascii_case(name) {
            return None;
        }
        let free = device.memory_info().ok().map(|m| m.free >> 20);
        let load = device.utilization_rates().ok().map(|u| u.gpu);
        Some((free, load))
    })
}
