/**
 * The model on the phone itself (docs/plans/android-local-chat.md, ADR 0038):
 * the Kotlin plugin `localllm` runs it, the phone's Rust side manages the files.
 */
import { Channel, invoke } from '@tauri-apps/api/core';
import { inApp, type MobileError, type Turn } from './api';
import { imagesToSend, readImage } from './images';
import { plainTurns } from '../lib/artifacts/artifacts';
import type { ToolCall } from './chat';
import { runTool, toolSpecs, type ToolContext, type ToolName } from './tools';
import { AUTO_PHONE_PARAMS, toWire, type ModelFacts, type PhoneParams } from './localParams';

export interface PhoneModel {
  id: string;
  name: string;
  publisher: string;
  description_pl: string;
  description_en: string;
  params_b: number;
  languages: string[];
  license: { name: string; url: string };
  /** Bytes. */
  size: number;
  min_ram_mb: number;
  recommended: boolean;
  /** The reply starts with hidden reasoning in `<think>…</think>` (see `think.ts`). */
  thinks?: boolean;
  /** The model can read images (ADR 0054). */
  vision?: boolean;
  /** `low` = less memory than the model needs; null when the phone's RAM is unknown. */
  fit: 'ok' | 'low' | null;
  installed: boolean;
  /** Bytes of an interrupted download. */
  partial_bytes: number;
  downloading: boolean;
}

/** Texts of the download notification, in the app's language. */
export interface DownloadNotice {
  /** "Pobieranie Gemma 4 E2B" – the phone adds the percentage. */
  title: string;
  cancel: string;
  /** Name of the notification channel in the system settings. */
  channel: string;
}

export interface PhoneModels {
  ram_mb: number | null;
  models: PhoneModel[];
}

export interface Progress {
  downloaded: number;
  total: number;
}

/** What LiteRT-LM measured for one answer (`benchmark` in `LocalLlmPlugin.kt`). */
export interface Bench {
  prefillTokens: number;
  decodeTokens: number;
  prefillTps: number;
  decodeTps: number;
  ttftS: number;
  /** The context window of the loaded model. */
  maxTokens: number;
  /** Tokens of the whole chat so far. */
  contextTokens?: number;
}

/** Tools of one answer (ADR 0050): which ones, how to run them, what to tell the page. */
export interface AnswerTools {
  names: ToolName[];
  context: ToolContext;
  /** A tool started: its pill shows (ADR 0071). */
  onCall?: (call: ToolCall) => void;
  onResult?: (call: ToolCall, result: Record<string, unknown>) => void;
  /** Added after the system prompt, e.g. the text of the document to edit. */
  note?: string;
  /** More tool descriptions (the computer's MCP tools, ADR 0051); `context.other` runs them. */
  extraSpecs?: string[];
}

/**
 * The tools the model gets: the documents unless the Inspector turned them off, the web
 * only when the globe button is on, pictures only with the picture button (ADR 0071). With a JSON schema none: a forced format and a tool
 * call do not mix. None for the first question of a shared item either (ADR 0054): its
 * summary shows in the chat, never as a document.
 */
export function chooseTools(params: PhoneParams, web: boolean, shared = false, image = false): ToolName[] {
  if (shared || params.json_schema?.trim()) return [];
  const names: ToolName[] = [];
  if (params.artifacts !== false) names.push('artifact_create', 'artifact_edit');
  if (web) names.push('web_fetch');
  if (image) names.push('image_create');
  return names;
}

/** The `done` event: timings of one answer, the phone's memory and, where the runtime has it, `bench`. */
export interface AnswerStats {
  chunks: number;
  firstMs: number;
  totalMs: number;
  peakPssMb: number;
  memory?: { totalMb: number; availMb: number };
  backend?: string;
  bench?: Bench;
}

type GenerateEvent =
  | { token: string }
  | { thought: true }
  | { toolCall: ToolCall }
  | ({ done: true } & AnswerStats)
  | { cancelled: true }
  | { error: string };

/**
 * Most images the phone's model reads in one answer: each one takes a few hundred
 * tokens of a small context window and memory on the phone.
 */
export const PHONE_MAX_IMAGES = 4;

function fail(code: string, message: unknown): MobileError {
  return { code, message: String(message) };
}

function plugin<T = void>(command: string, args?: Record<string, unknown>): Promise<T> {
  return invoke<T>(`plugin:localllm|${command}`, args);
}

export const local = {
  /** True where the plugin exists (the Android app); false in a browser or on a computer. */
  async available(): Promise<boolean> {
    if (!inApp) return false;
    try {
      await plugin('status');
      return true;
    } catch {
      return false;
    }
  },

  models: () => invoke<PhoneModels>('phone_models'),

  /**
   * Downloads a model. With `notice`, Android shows the progress in a notification and
   * keeps downloading while the phone is locked or the app is in the background (ADR 0048).
   */
  download(id: string, onProgress: (p: Progress) => void, notice?: DownloadNotice): Promise<void> {
    const channel = new Channel<Progress>();
    channel.onmessage = onProgress;
    return invoke('phone_model_download', { id, notice: notice ?? null, onProgress: channel });
  },
  /**
   * Android 13+: asks once whether the app may show notifications (the download progress).
   * A "no" or an error is fine: the download runs anyway.
   */
  async askNotifications(): Promise<void> {
    try {
      const state = await plugin<Record<string, string> | null>('check_permissions');
      if (state?.notifications === 'prompt' || state?.notifications === 'prompt-with-rationale') {
        await plugin('request_permissions', { permissions: ['notifications'] });
      }
    } catch {
      // No plugin (browser) or an old Android without the permission.
    }
  },
  cancelDownload: (id: string) => invoke<void>('phone_model_cancel', { id }),
  remove: (id: string) => invoke<void>('phone_model_delete', { id }),

  /**
   * Loads an installed model into memory (replaces the loaded one) with the Inspector's
   * backend, threads and context (ADR 0047); resolves with what the model file says about itself.
   */
  async load(id: string, params: PhoneParams, vision = false): Promise<ModelFacts> {
    const path = await invoke<string>('phone_model_path', { id });
    try {
      const r = await plugin<{ model?: ModelFacts }>('load', {
        path,
        backend: params.backend,
        threads: params.threads,
        contextTokens: params.context_tokens,
        vision,
      });
      return r?.model ?? { thinking: false, speculative: false };
    } catch (e) {
      throw fail('local_load_failed', e);
    }
  },

  /**
   * Answers `prompt` after the earlier turns in `history`; every piece of the answer
   * goes to `onToken`. A tool the model calls runs here and its result goes back to the
   * model (ADR 0050). Resolves with `cancelled` when `cancel()` stopped it. `images`
   * (stored names or `data:` URIs) go with the prompt; only the newest
   * `PHONE_MAX_IMAGES` of the whole chat reach the model (ADR 0054).
   */
  async generate(
    prompt: string,
    history: Turn[],
    onToken: (text: string) => void,
    onThinking: () => void = () => undefined,
    params: PhoneParams = AUTO_PHONE_PARAMS,
    tools?: AnswerTools,
    images: string[] = [],
  ): Promise<{ cancelled: boolean; stats?: AnswerStats }> {
    const turns = history.filter((h) => h.role === 'user' || h.role === 'assistant');
    const chosen = imagesToSend([...turns, { role: 'user', content: prompt, images }], PHONE_MAX_IMAGES);
    const read = (i: number) => Promise.all((chosen.get(i) ?? []).map(readImage));
    let past: (Turn & { images?: string[] })[];
    let promptImages: string[];
    try {
      past = await Promise.all(plainTurns(turns).map(async (t, i) => ({ role: t.role, content: t.content, images: await read(i) })));
      promptImages = await read(turns.length);
    } catch (e) {
      throw fail('image_missing', e);
    }
    return new Promise((resolve, reject) => {
      const channel = new Channel<GenerateEvent>();
      channel.onmessage = (m) => {
        if ('token' in m) onToken(m.token);
        else if ('thought' in m) onThinking();
        else if ('toolCall' in m) {
          const call = m.toolCall;
          tools?.onCall?.(call);
          const run = tools ? runTool(call.name, call.arguments, tools.context) : Promise.resolve({ error: 'no tools' });
          void run.then((result) => {
            tools?.onResult?.(call, result);
            return plugin('tool_result', { id: call.id, result: JSON.stringify(result) });
          }).catch(() => undefined);
        }
        else if ('done' in m) resolve({ cancelled: false, stats: m });
        else if ('cancelled' in m) resolve({ cancelled: true });
        // The runtime's own codes keep their meaning; anything else is a failed answer.
        else reject(fail(['no_vision', 'image_unsupported'].includes(m.error) ? m.error : 'local_failed', m.error));
      };
      const system = [params.system_prompt?.trim(), tools?.note?.trim()].filter(Boolean).join('\n\n') || null;
      const specs = [...toolSpecs(tools?.names ?? []), ...(tools?.extraSpecs ?? [])];
      plugin('generate', { prompt, images: promptImages, system, history: past, params: toWire(params), tools: specs, onEvent: channel }).catch((e) =>
        reject(fail('local_failed', e)),
      );
    });
  },
  cancel: () => plugin('cancel'),
  /** Opens the system print dialog for a page; "Zapisz jako PDF" there makes the file (ADR 0049). */
  printPdf: (title: string, html: string) => plugin('print_pdf', { title, html }),
  /** Runs a page with its scripts in the sealed player over the app; returns once it has closed (ADR 0073). */
  runArtifact: (title: string, html: string) =>
    plugin('run_artifact', { title, html }).catch((e) => {
      // Android rejects with an object: `{ code, message }`.
      const code = (e as { code?: unknown } | null)?.code;
      throw fail(code === 'artifact_old_android' ? code : 'artifact_run_failed', code ?? e);
    }),
  /** Frees the memory of the loaded model. */
  unload: () => plugin('unload'),
};

/** `2 588 147 712` bytes → "2.4 GB". */
export function gigabytes(bytes: number): string {
  return `${(bytes / 1024 ** 3).toFixed(1)} GB`;
}

export function percent(p: Progress | undefined): number {
  return p && p.total > 0 ? Math.min(100, Math.floor((p.downloaded / p.total) * 100)) : 0;
}
