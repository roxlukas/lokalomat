// Chat model parameters in the Inspector (ADR 0036, 0044). `null` means Auto:
// the engine's or model's own default.
import { AUTO_MODEL_PARAMS, type ModelParams, type ParamPreset } from './ipc';

/** Numeric values set with a slider and a number field. */
export type ParamKey =
  | 'temperature'
  | 'top_p'
  | 'top_k'
  | 'min_p'
  | 'repeat_penalty'
  | 'presence_penalty'
  | 'cpu_threads'
  | 'draft_p_min'
  | 'draft_min'
  | 'draft_max';

/** `gpu_layers` meaning every layer on the GPU (`GPU_LAYERS_ALL` in `lokalsi_core::model_params`). */
export const GPU_LAYERS_ALL = 999;

/** The Basic choice: one control instead of three numbers. */
export type ResponseStyle = 'precise' | 'balanced' | 'creative';

export const RESPONSE_STYLES: readonly ResponseStyle[] = ['precise', 'balanced', 'creative'];

/** Temperature of each style; balanced keeps Auto. */
export const STYLE_TEMPERATURE: Record<ResponseStyle, number | null> = {
  precise: 0.2,
  balanced: null,
  creative: 1.0,
};

export interface ParamSpec {
  min: number;
  max: number;
  step: number;
  /** Value shown when the user switches Auto off (llama.cpp's own default). */
  start: number;
  /** Whole numbers only. */
  integer?: boolean;
}

/** Threads a computer offers; the top of the CPU threads slider. */
export function cpuThreadsMax(): number {
  const n = typeof navigator === 'undefined' ? 0 : navigator.hardwareConcurrency;
  return Math.max(1, Math.min(512, n || 8));
}

export const PARAM_SPECS: Record<ParamKey, ParamSpec> = {
  temperature: { min: 0, max: 2, step: 0.05, start: 0.8 },
  top_p: { min: 0, max: 1, step: 0.05, start: 0.95 },
  top_k: { min: 0, max: 200, step: 1, start: 40, integer: true },
  min_p: { min: 0, max: 1, step: 0.01, start: 0.05 },
  repeat_penalty: { min: 0, max: 2, step: 0.05, start: 1.1 },
  presence_penalty: { min: -2, max: 2, step: 0.05, start: 0 },
  cpu_threads: { min: 1, max: 512, step: 1, start: 4, integer: true },
  draft_p_min: { min: 0, max: 1, step: 0.05, start: 0.75 },
  draft_min: { min: 0, max: 64, step: 1, start: 0, integer: true },
  draft_max: { min: 1, max: 64, step: 1, start: 16, integer: true },
};

/** Answer length limits offered when "Limit response length" is switched on. */
export const MAX_TOKENS_START = 2048;
export const MAX_TOKENS_MAX = 1_048_576;
/** Reasoning budget offered when it is switched on. */
export const REASONING_BUDGET_START = 1024;
export const REASONING_BUDGET_MAX = 1_048_576;
export const STOP_MAX = 16;
export const STOP_LEN_MAX = 200;

/** The Basic style these values match; `null` when they were set by hand in Expert. */
export function styleOf(p: ModelParams): ResponseStyle | null {
  if (p.top_p !== null || p.top_k !== null || p.min_p !== null || p.repeat_penalty !== null || p.presence_penalty !== null) {
    return null;
  }
  return RESPONSE_STYLES.find((s) => STYLE_TEMPERATURE[s] === p.temperature) ?? null;
}

/** Values for a Basic style: the temperature, the other sampling values back to Auto; the rest stays. */
export function withStyle(p: ModelParams, style: ResponseStyle): ModelParams {
  return {
    ...p,
    temperature: STYLE_TEMPERATURE[style],
    top_p: null,
    top_k: null,
    min_p: null,
    repeat_penalty: null,
    presence_penalty: null,
  };
}

/** `p` with one value changed, clamped to its range and rounded to its step. */
export function withValue(p: ModelParams, key: ParamKey, value: number | null): ModelParams {
  if (value === null || !Number.isFinite(value)) return { ...p, [key]: null };
  const spec = PARAM_SPECS[key];
  const max = key === 'cpu_threads' ? cpuThreadsMax() : spec.max;
  const clamped = Math.min(max, Math.max(spec.min, value));
  const rounded = spec.integer ? Math.round(clamped) : Math.round(clamped * 100) / 100;
  const next = { ...p, [key]: rounded };
  // A draft range must stay ordered: the other end follows.
  if (key === 'draft_min' && next.draft_max !== null && rounded > next.draft_max) next.draft_max = Math.max(1, rounded);
  if (key === 'draft_max' && next.draft_min !== null && rounded < next.draft_min) next.draft_min = rounded;
  return next;
}

/** A whole number from a text field within `[min, max]`; `null` when it is not one. */
export function parseCount(text: string, min: number, max: number): number | null {
  const n = Number(text.trim());
  if (!Number.isFinite(n) || text.trim() === '') return null;
  return Math.min(max, Math.max(min, Math.round(n)));
}

export function isAuto(p: ModelParams): boolean {
  return sameValues(p, AUTO_MODEL_PARAMS) && p.preset_id === null;
}

/** True when both hold the same values (the preset they came from is ignored). */
export function sameValues(a: ModelParams, b: ModelParams): boolean {
  return JSON.stringify(normalize(a)) === JSON.stringify(normalize(b));
}

function normalize(p: ModelParams): ModelParams {
  const out: Record<string, unknown> = {};
  for (const key of Object.keys(AUTO_MODEL_PARAMS) as (keyof ModelParams)[]) {
    out[key] = key === 'preset_id' ? null : (p[key] ?? AUTO_MODEL_PARAMS[key]);
  }
  return out as unknown as ModelParams;
}

/** The model's values after choosing `preset`. */
export function fromPreset(preset: ParamPreset): ModelParams {
  return { ...AUTO_MODEL_PARAMS, ...preset.params, preset_id: preset.id };
}

/** Adds a stop string; trimmed duplicates and empty strings are ignored. */
export function withStop(p: ModelParams, text: string): ModelParams {
  const s = text.slice(0, STOP_LEN_MAX);
  if (!s.trim() || p.stop.includes(s) || p.stop.length >= STOP_MAX) return p;
  return { ...p, stop: [...p.stop, s] };
}

/**
 * The JSON schema in `text`: an object, or `null` for empty text.
 * Throws when the text is not a JSON object.
 */
export function parseSchema(text: string): Record<string, unknown> | null {
  if (!text.trim()) return null;
  const v: unknown = JSON.parse(text);
  if (typeof v !== 'object' || v === null || Array.isArray(v)) throw new Error('not an object');
  return v as Record<string, unknown>;
}

/** Slider position for `gpu_layers` on a model with `total` layers (all = `total`). */
export function gpuSliderValue(gpuLayers: number | null, total: number): number {
  return gpuLayers === null ? total : Math.min(gpuLayers, total);
}

/** `gpu_layers` for a slider position: the top means all layers, including the output layer. */
export function gpuFromSlider(value: number, total: number): number {
  const v = Math.max(0, Math.round(value));
  return v >= total ? GPU_LAYERS_ALL : v;
}
