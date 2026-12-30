import type { Report } from './report';

/** A laptop without a graphics card: chat runs, images and songs don't. */
export const SAMPLE_REPORT: Report = {
  hardware: {
    os: 'Windows',
    os_version: '11 (26100)',
    arch: 'x86_64',
    cpu: 'AMD Ryzen 5 7430U with Radeon Graphics',
    physical_cores: 6,
    logical_cores: 12,
    cpu_features: ['avx2'],
    ram_mb: 16384,
    gpus: [{ name: 'AMD Radeon Graphics', vram_mb: 512, driver: null, integrated: true, unified: false }],
    disks: [{ kind: 'ssd', free_gb: 180 }],
  },
  measured: { ram_bandwidth_gbs: 30.2, cpu_gflops: 310, cpu_threads: 6, gpu: null },
  modes: [
    { mode: 'chat', verdict: 'runs', reason: 'on_cpu', model: 'Qwen3.5 4B', variant: 'Q4_K_M', speed: { speed: 'usable', value: 9.8, unit: 'tokens_per_second', device: 'cpu' } },
    { mode: 'agents', verdict: 'slow', reason: 'slow_cpu', model: 'Qwen3.5 9B', variant: 'Q4_K_M', speed: { speed: 'slow', value: 4.6, unit: 'tokens_per_second', device: 'cpu' } },
    { mode: 'images', verdict: 'wont_run', reason: 'needs_gpu', model: 'Z-Image Turbo', variant: 'Q4_K' },
    { mode: 'transcription', verdict: 'runs', reason: 'on_cpu', model: 'Whisper large-v3-turbo', variant: 'q5_0', speed: { speed: 'usable', value: 2.1, unit: 'realtime', device: 'cpu' } },
    { mode: 'speech', verdict: 'runs', reason: 'on_cpu', model: 'Piper', variant: 'medium', speed: { speed: 'fast', value: 18, unit: 'realtime', device: 'cpu' } },
    { mode: 'music', verdict: 'wont_run', reason: 'needs_gpu', model: 'ACE-Step 1.5', variant: 'turbo' },
  ],
  overall: 'runs',
  warnings: [],
  seconds: 9.4,
};
