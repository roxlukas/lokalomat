// Types of the Rust report (`lokalomat-sonda-core`, ADR 0056) and the plain
// text the "Kopiuj wynik" button copies: hardware facts only, nothing personal.

export type Step = 'hardware' | 'memory' | 'processor' | 'graphics' | 'verdict';
export const STEPS: Step[] = ['hardware', 'memory', 'processor', 'graphics', 'verdict'];

export type Verdict = 'runs' | 'slow' | 'wont_run';
export type Overall = 'runs_well' | 'runs' | 'wont_run' | 'unsupported';
export type Mode = 'chat' | 'agents' | 'images' | 'transcription' | 'speech' | 'music';

export interface SpeedReport {
  speed: string;
  value: number;
  unit: 'tokens_per_second' | 'realtime' | 'seconds_per_image';
  device: string;
}

export interface ModeResult {
  mode: Mode;
  verdict: Verdict;
  reason: string;
  model?: string;
  variant?: string;
  speed?: SpeedReport;
}

export type Warning =
  | { kind: 'low_disk'; free_gb: number }
  | { kind: 'gpu_busy'; used_mb: number; total_mb: number; load_percent: number }
  | { kind: 'estimated' };

export interface GpuSummary {
  name: string;
  vram_mb: number;
  driver?: string | null;
  integrated: boolean;
  unified: boolean;
}

export interface Report {
  hardware: {
    os: string;
    os_version?: string | null;
    arch: string;
    cpu: string;
    physical_cores?: number | null;
    logical_cores: number;
    cpu_features: string[];
    ram_mb: number;
    gpus: GpuSummary[];
    disks: { kind: string; free_gb: number }[];
  };
  measured: {
    ram_bandwidth_gbs?: number | null;
    cpu_gflops?: number | null;
    cpu_threads: number;
    gpu?: { adapter: string; api: string; bandwidth_gbs?: number | null; fp32_tflops?: number | null } | null;
  };
  modes: ModeResult[];
  overall: Overall;
  warnings: Warning[];
  seconds: number;
}

type T = (key: string, params?: Record<string, string | number>) => string;

/** Does the app run here (the download button)? */
export function runsHere(overall: Overall): boolean {
  return overall === 'runs_well' || overall === 'runs';
}

/** Modes that won't run, for the second line under a positive overall verdict. */
export function missingModes(r: Report): Mode[] {
  return r.modes.filter((m) => m.verdict === 'wont_run').map((m) => m.mode);
}

export function verdictTone(v: Verdict): 'ok' | 'warn' | 'error' {
  return v === 'runs' ? 'ok' : v === 'slow' ? 'warn' : 'error';
}

export function overallTone(o: Overall): 'ok' | 'error' {
  return runsHere(o) ? 'ok' : 'error';
}

const gb = (mb: number) => (mb / 1024).toFixed(mb >= 10240 ? 0 : 1);
const num = (v: number) => (v >= 100 ? v.toFixed(0) : v >= 10 ? v.toFixed(1) : v.toFixed(2));

export function speedText(s: SpeedReport | undefined, t: T): string | null {
  if (!s || s.value <= 0) return null;
  return t(`unit.${s.unit}`, { value: num(s.value) });
}

export function warningText(w: Warning, t: T): string {
  return w.kind === 'low_disk' ? t('warning.low_disk', { free: w.free_gb }) : t(`warning.${w.kind}`);
}

export function systemText(r: Report): string {
  const h = r.hardware;
  return [h.os, h.os_version, h.arch].filter(Boolean).join(' ');
}

export function gpuText(g: GpuSummary, t: T): string {
  const extra = g.integrated ? `, ${t('details.integrated')}` : '';
  return `${g.name} (${gb(g.vram_mb)} GB${extra})`;
}

/** Facts and measurements as label/value rows for the details and the copy. */
export function detailRows(r: Report, t: T): { computer: [string, string][]; measured: [string, string][] } {
  const h = r.hardware;
  const cores = h.physical_cores ?? h.logical_cores;
  const m = r.measured;
  const none = t('details.none');
  const best = Math.max(0, ...h.disks.map((d) => d.free_gb));
  return {
    computer: [
      [t('details.system'), systemText(r)],
      [t('details.cpu'), `${h.cpu}, ${t('details.cores', { cores })}`],
      [t('details.ram'), `${gb(h.ram_mb)} GB`],
      [t('details.gpu'), h.gpus.length ? h.gpus.map((g) => gpuText(g, t)).join('; ') : none],
      [t('details.disk'), `${best} GB`],
    ],
    measured: [
      [t('details.ram_speed'), m.ram_bandwidth_gbs ? `${num(m.ram_bandwidth_gbs)} GB/s` : none],
      [t('details.cpu_speed'), m.cpu_gflops ? `${num(m.cpu_gflops)} GFLOPS` : none],
      [t('details.gpu_speed'), m.gpu?.bandwidth_gbs ? `${num(m.gpu.bandwidth_gbs)} GB/s` : none],
      [t('details.gpu_compute'), m.gpu?.fp32_tflops ? `${num(m.gpu.fp32_tflops)} TFLOPS` : none],
      [t('details.time'), t('unit.seconds', { value: r.seconds.toFixed(1) })],
    ],
  };
}

/** Plain-text report for the clipboard (ADR 0056 §6). */
export function reportText(r: Report, t: T, version: string): string {
  const lines = [`${t('app.title')} ${version}`, '', t(`overall.${r.overall}`)];
  const missing = missingModes(r);
  if (runsHere(r.overall) && missing.length) {
    lines.push(t('overall.missing', { modes: missing.map((m) => t(`mode.${m}`)).join(', ') }));
  }
  lines.push('');
  for (const m of r.modes) {
    const speed = speedText(m.speed, t);
    const model = m.model ? ` [${[m.model, m.variant].filter(Boolean).join(' ')}${speed ? `, ${speed}` : ''}]` : '';
    lines.push(`${t(`mode.${m.mode}`)}: ${t(`verdict.${m.verdict}`)} – ${t(`reason.${m.reason}`)}${model}`);
  }
  if (r.warnings.length) {
    lines.push('');
    for (const w of r.warnings) lines.push(`! ${warningText(w, t)}`);
  }
  const rows = detailRows(r, t);
  lines.push('', `${t('details.computer')}:`);
  for (const [k, v] of rows.computer) lines.push(`  ${k}: ${v}`);
  lines.push(`${t('details.measured')}:`);
  for (const [k, v] of rows.measured) lines.push(`  ${k}: ${v}`);
  return lines.join('\n');
}
