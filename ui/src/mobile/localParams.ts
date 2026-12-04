/**
 * Inspector values of the model on the phone (ADR 0047): everything LiteRT-LM lets the app
 * change. `null` means Auto, the model file's own default. Kept in this phone's storage,
 * one set for every phone model.
 */
import { readLocal, writeLocal } from '../lib/storage';
import { RESPONSE_STYLES, STYLE_TEMPERATURE, type ParamSpec, type ResponseStyle } from '../lib/modelParams';

export type Thinking = 'on' | 'off';
export type Speculative = 'off' | 'on' | 'adaptive';
export type PhoneBackend = 'cpu' | 'gpu';

export interface PhoneParams {
  system_prompt: string | null;
  // Sampling (per answer).
  temperature: number | null;
  top_k: number | null;
  top_p: number | null;
  seed: number | null;
  // Penalties (per answer).
  repetition_penalty: number | null;
  presence_penalty: number | null;
  frequency_penalty: number | null;
  penalty_window: number | null;
  no_repeat_ngram: number | null;
  ngram_window: number | null;
  suppress_tokens: number[];
  // Answer.
  max_tokens: number | null;
  thinking: Thinking | null;
  thinking_budget: number | null;
  json_schema: string | null;
  chat_template: string | null;
  speculative: Speculative | null;
  speculative_lenience: number | null;
  /** The model may call `artifact_create` (ADR 0049). */
  artifacts: boolean;
  // Loading the model (a change reloads it).
  backend: PhoneBackend;
  threads: number | null;
  context_tokens: number | null;
}

export const AUTO_PHONE_PARAMS: PhoneParams = {
  system_prompt: null,
  temperature: null,
  top_k: null,
  top_p: null,
  seed: null,
  repetition_penalty: null,
  presence_penalty: null,
  frequency_penalty: null,
  penalty_window: null,
  no_repeat_ngram: null,
  ngram_window: null,
  suppress_tokens: [],
  max_tokens: null,
  thinking: null,
  thinking_budget: null,
  json_schema: null,
  chat_template: null,
  speculative: null,
  speculative_lenience: null,
  artifacts: true,
  // CPU: faster and lighter than the GPU on the phone we measured (ADR 0038).
  backend: 'cpu',
  threads: null,
  context_tokens: null,
};

/** Numeric values set with a slider (or a number field) and "Auto". */
export type PhoneParamKey =
  | 'temperature'
  | 'top_k'
  | 'top_p'
  | 'seed'
  | 'repetition_penalty'
  | 'presence_penalty'
  | 'frequency_penalty'
  | 'penalty_window'
  | 'no_repeat_ngram'
  | 'ngram_window'
  | 'max_tokens'
  | 'thinking_budget'
  | 'speculative_lenience'
  | 'threads'
  | 'context_tokens';

/** Ranges LiteRT-LM accepts (`Config.kt` of litertlm 0.20.0); `start` is shown when Auto goes off. */
export const PHONE_SPECS: Record<PhoneParamKey, ParamSpec> = {
  temperature: { min: 0, max: 2, step: 0.05, start: 0.8 },
  // LiteRT-LM needs top-k above 0.
  top_k: { min: 1, max: 200, step: 1, start: 40, integer: true },
  top_p: { min: 0, max: 1, step: 0.05, start: 0.95 },
  seed: { min: 0, max: 2_147_483_647, step: 1, start: 0, integer: true },
  // LiteRT-LM needs a repetition penalty of at least 1.
  repetition_penalty: { min: 1, max: 2, step: 0.05, start: 1.1 },
  presence_penalty: { min: -2, max: 2, step: 0.05, start: 0 },
  frequency_penalty: { min: -2, max: 2, step: 0.05, start: 0 },
  penalty_window: { min: 0, max: 4096, step: 16, start: 64, integer: true },
  no_repeat_ngram: { min: 0, max: 16, step: 1, start: 3, integer: true },
  ngram_window: { min: 0, max: 4096, step: 16, start: 256, integer: true },
  max_tokens: { min: 1, max: 32_768, step: 128, start: 1024, integer: true },
  thinking_budget: { min: 0, max: 32_768, step: 128, start: 1024, integer: true },
  speculative_lenience: { min: 0, max: 1, step: 0.05, start: 0.5 },
  threads: { min: 1, max: 16, step: 1, start: 4, integer: true },
  context_tokens: { min: 256, max: 131_072, step: 256, start: 4096, integer: true },
};

/** Changes to these values take effect only after the model is loaded again. */
export function engineKey(p: PhoneParams): string {
  return `${p.backend}/${p.threads ?? 'auto'}/${p.context_tokens ?? 'auto'}`;
}

/** Threads this phone offers; the top of the threads slider. */
export function phoneThreadsMax(): number {
  const n = typeof navigator === 'undefined' ? 0 : navigator.hardwareConcurrency;
  return Math.max(1, Math.min(PHONE_SPECS.threads.max, n || 8));
}

/** `p` with one value changed, clamped to its range and rounded to its step. */
export function withPhoneValue(p: PhoneParams, key: PhoneParamKey, value: number | null, max?: number): PhoneParams {
  if (value === null || !Number.isFinite(value)) return { ...p, [key]: null };
  const spec = PHONE_SPECS[key];
  const clamped = Math.min(max ?? spec.max, Math.max(spec.min, value));
  const rounded = spec.integer ? Math.round(clamped) : Math.round(clamped * 100) / 100;
  return { ...p, [key]: rounded };
}

/** The Basic style these values match; `null` when they were set by hand in Expert. */
export function phoneStyleOf(p: PhoneParams): ResponseStyle | null {
  const sampling: (keyof PhoneParams)[] = [
    'top_k',
    'top_p',
    'seed',
    'repetition_penalty',
    'presence_penalty',
    'frequency_penalty',
    'no_repeat_ngram',
  ];
  if (sampling.some((k) => p[k] !== null)) return null;
  return RESPONSE_STYLES.find((s) => STYLE_TEMPERATURE[s] === p.temperature) ?? null;
}

/** Values for a Basic style: the temperature, other sampling values back to Auto; the rest stays. */
export function withPhoneStyle(p: PhoneParams, style: ResponseStyle): PhoneParams {
  return {
    ...p,
    temperature: STYLE_TEMPERATURE[style],
    top_k: null,
    top_p: null,
    seed: null,
    repetition_penalty: null,
    presence_penalty: null,
    frequency_penalty: null,
    penalty_window: null,
    no_repeat_ngram: null,
    ngram_window: null,
  };
}

/** Token ids from text like "12, 345 6"; anything that is not a whole number ≥ 0 is dropped. */
export function parseTokenIds(text: string): number[] {
  const ids = text
    .split(/[\s,;]+/)
    .filter(Boolean)
    .map(Number)
    .filter((n) => Number.isInteger(n) && n >= 0 && n <= 2_147_483_647);
  return [...new Set(ids)].slice(0, 256);
}

/** True when the text is a JSON object (a schema); empty text counts as no schema. */
export function isSchema(text: string): boolean {
  try {
    const v: unknown = JSON.parse(text);
    return typeof v === 'object' && v !== null && !Array.isArray(v);
  } catch {
    return false;
  }
}

/** Wire shape of `GenerateParams` in `LocalLlmPlugin.kt`. */
export interface WireParams {
  temperature: number | null;
  topK: number | null;
  topP: number | null;
  seed: number | null;
  maxOutputTokens: number | null;
  repetitionPenalty: number | null;
  presencePenalty: number | null;
  frequencyPenalty: number | null;
  penaltyWindow: number | null;
  noRepeatNgram: number | null;
  ngramWindow: number | null;
  suppressTokens: number[] | null;
  thinking: Thinking | null;
  thinkingBudget: number | null;
  jsonSchema: string | null;
  speculative: Speculative | null;
  speculativeLenience: number | null;
  chatTemplate: string | null;
}

export function toWire(p: PhoneParams): WireParams {
  return {
    temperature: p.temperature,
    topK: p.top_k,
    topP: p.top_p,
    seed: p.seed,
    maxOutputTokens: p.max_tokens,
    repetitionPenalty: p.repetition_penalty,
    presencePenalty: p.presence_penalty,
    frequencyPenalty: p.frequency_penalty,
    penaltyWindow: p.penalty_window,
    noRepeatNgram: p.no_repeat_ngram,
    ngramWindow: p.ngram_window,
    suppressTokens: p.suppress_tokens.length ? p.suppress_tokens : null,
    thinking: p.thinking,
    thinkingBudget: p.thinking === 'off' ? null : p.thinking_budget,
    jsonSchema: p.json_schema?.trim() ? p.json_schema : null,
    speculative: p.speculative,
    speculativeLenience: p.speculative_lenience,
    chatTemplate: p.chat_template?.trim() ? p.chat_template : null,
  };
}

/** What a loaded model file says about itself (`load` in `LocalLlmPlugin.kt`). */
export interface ModelFacts {
  temperature?: number;
  topK?: number;
  topP?: number;
  thinking: boolean;
  speculative: boolean;
  maxContext?: number;
  /** The image part loaded (ADR 0054); false when it failed and the model reads text only. */
  vision?: boolean;
}

const PARAMS_KEY = 'lokalsi.mobile.local.params';
const EXPERT_KEY = 'lokalsi.mobile.inspector.expert';
const FACTS_KEY = 'lokalsi.mobile.local.facts';

/** Saved values merged over Auto, so a value added later starts on Auto. */
export function readPhoneParams(): PhoneParams {
  const saved = readLocal<Partial<PhoneParams>>(PARAMS_KEY, {});
  return { ...AUTO_PHONE_PARAMS, ...(saved && typeof saved === 'object' ? saved : {}) };
}

export function writePhoneParams(p: PhoneParams): void {
  writeLocal(PARAMS_KEY, p);
}

export function readExpert(): boolean {
  return readLocal<boolean>(EXPERT_KEY, false) === true;
}

export function writeExpert(on: boolean): void {
  writeLocal(EXPERT_KEY, on);
}

/** Facts of every model loaded so far, by phone model id. */
export function readFacts(): Record<string, ModelFacts> {
  return readLocal<Record<string, ModelFacts>>(FACTS_KEY, {});
}

export function rememberFacts(id: string, facts: ModelFacts): void {
  writeLocal(FACTS_KEY, { ...readFacts(), [id]: facts });
}
