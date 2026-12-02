/**
 * The stats panel of the phone chat: what one answer of the on-phone model measured,
 * turned into the numbers the panel shows. Values the runtime did not report are null.
 */
import type { AnswerStats } from './local';

export interface StatsView {
  /** Writing speed, tokens per second. */
  decodeTps: number | null;
  /** Reading speed of the prompt, tokens per second. */
  prefillTps: number | null;
  /** Time to the first token, seconds. */
  firstS: number | null;
  /** Whole answer, seconds. */
  totalS: number;
  inTokens: number | null;
  outTokens: number | null;
  memoryGb: number | null;
  /** Share of the phone's RAM, 0–100. */
  memoryPct: number | null;
  contextUsed: number | null;
  contextMax: number | null;
  backend: 'cpu' | 'gpu' | null;
}

const positive = (n: number | undefined | null): number | null => (typeof n === 'number' && Number.isFinite(n) && n > 0 ? n : null);

/**
 * `contextMax` is the window asked for in the Inspector or read from the model file,
 * used when the runtime does not report its own.
 */
export function viewStats(s: AnswerStats, contextMax: number | null = null): StatsView {
  const b = s.bench;
  const writingMs = s.totalMs - s.firstMs;
  // Without the runtime's numbers one streamed piece counts as one token.
  const decodeTps = positive(b?.decodeTps) ?? (s.chunks > 1 && writingMs > 0 ? (s.chunks - 1) / (writingMs / 1000) : null);
  const inTokens = positive(b?.prefillTokens);
  const outTokens = positive(b?.decodeTokens) ?? positive(s.chunks);
  const total = positive(s.memory?.totalMb);
  const pss = positive(s.peakPssMb);
  return {
    decodeTps,
    prefillTps: positive(b?.prefillTps),
    firstS: positive(b?.ttftS) ?? (s.firstMs > 0 ? s.firstMs / 1000 : null),
    totalS: Math.max(0, s.totalMs) / 1000,
    inTokens,
    outTokens,
    memoryGb: pss === null ? null : pss / 1024,
    memoryPct: pss !== null && total !== null ? Math.min(100, Math.round((pss / total) * 100)) : null,
    contextUsed: positive(b?.contextTokens) ?? (inTokens !== null && outTokens !== null ? inTokens + outTokens : null),
    contextMax: positive(b?.maxTokens) ?? positive(contextMax),
    backend: s.backend === 'gpu' ? 'gpu' : s.backend === 'cpu' ? 'cpu' : null,
  };
}

/** `12.25` → "12,3" in Polish, "12.3" in English; whole numbers get no decimals. */
export function decimal(n: number, locale: string, digits = 1): string {
  return n.toLocaleString(locale, { maximumFractionDigits: digits, minimumFractionDigits: Number.isInteger(n) ? 0 : Math.min(digits, 1) });
}
