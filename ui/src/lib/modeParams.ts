// Parameters of the media modes in the Inspector (ADR 0036): limits and
// pure helpers. The state itself is in `modeParams.svelte.ts`.
import type { Job } from './ipc';

/** Image steps accepted by stable-diffusion.cpp. */
export const IMAGE_STEPS = { min: 1, max: 150 } as const;
/** Image CFG scale. */
export const IMAGE_CFG = { min: 0, max: 30, step: 0.5 } as const;
/** Long sides (px) offered in Expert; Auto = the model's own (512 for SD 1.5, 768 for SD 2.1, else 1024). */
export const IMAGE_SIZES = [512, 640, 768, 896, 1024, 1280, 1536] as const;
/** Image seeds are 32-bit numbers (the desktop shell draws random ones in that range). */
export const IMAGE_SEED_MAX = 0xffff_ffff;
/** The song seed field of the music worker. */
export const MUSIC_SEED_MAX = 16_777_215;

/** A random seed for "the same image every time". */
export function randomSeed(max: number = IMAGE_SEED_MAX): number {
  return Math.floor(Math.random() * (max + 1));
}

/** Seed of the newest image job (the one actually used, also when it was random); null without one. */
export function lastImageSeed(list: readonly Job[]): number | null {
  let newest: Job | null = null;
  for (const j of list) {
    if (j.kind === 'image' && typeof j.params['seed'] === 'number' && (newest === null || j.id > newest.id)) newest = j;
  }
  const seed = newest?.params['seed'];
  return typeof seed === 'number' ? seed : null;
}

/** An integer field value within `[min, max]`; empty or invalid input means Auto (null). */
export function integerOrNull(value: unknown, min: number, max: number): number | null {
  if (value === null || value === undefined || value === '') return null;
  const n = Number(value);
  if (!Number.isFinite(n)) return null;
  return Math.min(max, Math.max(min, Math.round(n)));
}

/** A decimal field value rounded to `step` within `[min, max]`; empty or invalid input means Auto (null). */
export function stepOrNull(value: unknown, min: number, max: number, step: number): number | null {
  if (value === null || value === undefined || value === '') return null;
  const n = Number(value);
  if (!Number.isFinite(n)) return null;
  return Math.min(max, Math.max(min, Math.round(n / step) * step));
}

/** Whisper models that cannot translate (they only transcribe). */
const NO_TRANSLATION = new Set(['whisper-large-v3-turbo']);

/** Whether whisper.cpp can translate speech to English with this model. */
export function canTranslate(modelId: string | undefined): boolean {
  return modelId === undefined || !NO_TRANSLATION.has(modelId);
}

// --- stable-diffusion.cpp Expert options (ADR 0052) -----------------------------

/** Expert options of the image engine; a missing field = the engine's or the model's own choice. Mirrors `sdcpp::SdOptions`. */
export interface SdOptions {
  sampler?: string;
  scheduler?: string;
  guidance?: number;
  flowShift?: number;
  eta?: number;
  clipSkip?: number;
  slgScale?: number;
  circular?: boolean;
  hires?: boolean;
  hiresScale?: number;
  hiresSteps?: number;
  hiresStrength?: number;
  hiresUpscaler?: string;
  cacheMode?: string;
  cacheThreshold?: number;
  flashAttn?: 'on' | 'off';
  sageAttn?: boolean;
  offload?: boolean;
  vaeTiling?: boolean;
  vaeTileSize?: number;
  maxVramGb?: number;
  textEncoderOnCpu?: boolean;
  vaeOnCpu?: boolean;
  threads?: number;
}

/** Values `sd-cli` accepts (build master-1088); the Rust side drops anything else. */
export const SD_SAMPLERS = [
  'euler', 'euler_a', 'heun', 'dpm2', 'dpm++2s_a', 'dpm++2m', 'dpm++2mv2', 'ipndm', 'ipndm_v', 'lcm', 'ddim_trailing', 'tcd',
  'res_multistep', 'res_2s', 'er_sde', 'euler_cfg_pp', 'euler_a_cfg_pp', 'euler_ge', 'dpm++2m_sde', 'dpm++2m_sde_bt', 'lms',
] as const;
export const SD_SCHEDULERS = [
  'discrete', 'karras', 'exponential', 'ays', 'gits', 'sgm_uniform', 'simple', 'smoothstep', 'kl_optimal', 'lcm', 'bong_tangent', 'beta', 'flux', 'flux2',
] as const;
export const SD_HIRES_UPSCALERS = ['Latent', 'Latent (bicubic)', 'Lanczos', 'Nearest'] as const;

/** Slider ranges of the numeric options; `start` is what "Auto" off begins with. */
export const SD_SPECS = {
  guidance: { min: 0, max: 10, step: 0.1, start: 3.5 },
  flowShift: { min: 0, max: 12, step: 0.1, start: 3 },
  eta: { min: 0, max: 1, step: 0.05, start: 1 },
  clipSkip: { min: 1, max: 4, step: 1, start: 2, integer: true },
  slgScale: { min: 0, max: 5, step: 0.1, start: 2.5 },
  hiresScale: { min: 1, max: 3, step: 0.25, start: 2 },
  hiresSteps: { min: 1, max: 60, step: 1, start: 20, integer: true },
  hiresStrength: { min: 0, max: 1, step: 0.05, start: 0.7 },
  cacheThreshold: { min: 0, max: 1, step: 0.05, start: 0.2 },
  vaeTileSize: { min: 128, max: 1024, step: 64, start: 256, integer: true },
  maxVramGb: { min: 1, max: 48, step: 0.5, start: 8 },
  threads: { min: 1, max: 64, step: 1, start: 4, integer: true },
} as const;
export type SdNumber = keyof typeof SD_SPECS;

/** Model families whose options differ. */
export type ImageFamily = 'sd' | 'sdxl' | 'sd3' | 'flux' | 'qwen' | 'zimage' | 'other';

export function imageFamily(modelId: string | undefined): ImageFamily {
  if (!modelId) return 'other';
  if (modelId.startsWith('sdxl')) return 'sdxl';
  if (modelId.startsWith('sd3')) return 'sd3';
  if (modelId.startsWith('sd-')) return 'sd';
  if (modelId.startsWith('flux')) return 'flux';
  if (modelId.startsWith('qwen-image')) return 'qwen';
  if (modelId.startsWith('z-image')) return 'zimage';
  return 'other';
}

/** Which family-specific options make sense; an unknown model shows them all. */
export function sdSupports(family: ImageFamily) {
  const unet = family === 'sd' || family === 'sdxl';
  const other = family === 'other';
  return {
    clipSkip: unet || other,
    slg: family === 'sd3' || other,
    guidance: family === 'flux' || other,
    flowShift: !unet,
    /** UNet models use `ucache`, DiT models the block caches; `spectrum` works for both. */
    cacheModes: other
      ? ['easycache', 'ucache', 'dbcache', 'taylorseer', 'spectrum']
      : unet
        ? ['ucache', 'spectrum']
        : ['easycache', 'dbcache', 'taylorseer', 'spectrum'],
  };
}

/** Steps and CFG each model uses by default; mirrors `sdcpp::defaults_for` (shown when "Auto" is turned off). */
export function imageDefaults(modelId: string | undefined): { steps: number; cfg: number } {
  switch (modelId) {
    case 'z-image-turbo':
      return { steps: 8, cfg: 1 };
    case 'flux3-image-klein':
      return { steps: 16, cfg: 1 };
    case 'flux2-klein-4b':
    case 'flux2-klein-9b':
      return { steps: 4, cfg: 1 };
    case 'flux2-dev':
      return { steps: 28, cfg: 1 };
    case 'sd3.5-medium':
      return { steps: 28, cfg: 4.5 };
    case 'sdxl-base-1.0':
      return { steps: 30, cfg: 7 };
    case 'qwen-image-2.1':
      return { steps: 20, cfg: 6 };
    default:
      return { steps: 20, cfg: 7 };
  }
}

/** Fields where `false` is a choice (Off) and not the same as Auto. */
const TRI_STATE = new Set<string>(['offload', 'vaeTiling']);

/** The options without empty fields; `undefined` when nothing is set. */
export function cleanSd(sd: SdOptions): SdOptions | undefined {
  const out: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(sd)) {
    if (v === undefined || v === null || v === '' || (v === false && !TRI_STATE.has(k))) continue;
    out[k] = v;
  }
  return Object.keys(out).length > 0 ? (out as SdOptions) : undefined;
}
