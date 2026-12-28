/**
 * What the pills in the chat show (ADR 0071): each tool the model used and what the
 * app does before the model writes. Shared by the desktop and the phone.
 */
import type { ToolCallRecord } from './ipc';

export type ToolState = 'running' | 'done' | 'error';
/** Steps of a picture job before and while it is made. */
export type ToolStage = 'queued' | 'preparing' | 'loading_model' | 'running';

/** One tool the model used in an answer. */
export interface ToolUse {
  id: string;
  name: string;
  state: ToolState;
  /** The page's address, the picture's description or the name of the computer's tool. */
  detail?: string;
  stage?: ToolStage;
  /** 0–1 while a picture is made, when known. */
  progress?: number;
}

/** What the app does while no text comes. */
export type ChatPhase = 'queued' | 'preparing' | 'loading_model' | 'thinking' | 'reading' | 'waiting';

export const BUILTIN_TOOLS: ReadonlySet<string> = new Set(['artifact_create', 'artifact_edit', 'web_fetch', 'image_create']);
const STAGES: ReadonlySet<string> = new Set(['queued', 'preparing', 'loading_model', 'running']);

/** The part of the arguments worth showing; documents show as their own chip. */
export function toolDetail(name: string, args: string): string {
  if (!BUILTIN_TOOLS.has(name)) return name.replace('__', ' · ');
  const field = { web_fetch: 'url', image_create: 'prompt' }[name];
  if (!field) return '';
  try {
    const value = (JSON.parse(args || '{}') as Record<string, unknown> | null)?.[field];
    return typeof value === 'string' ? value.trim() : '';
  } catch {
    return '';
  }
}

export function toStage(status: string | null | undefined): ToolStage | undefined {
  return status && STAGES.has(status) ? (status as ToolStage) : undefined;
}

/** The desktop's stored call as a pill. */
export function fromRecord(call: ToolCallRecord): ToolUse {
  const state: ToolState = call.status === 'done' ? 'done' : call.status === 'pending' || call.status === 'running' ? 'running' : 'error';
  return {
    id: call.id,
    name: call.function_name,
    state,
    detail: toolDetail(call.function_name, call.arguments),
    stage: toStage(call.stage),
    progress: call.progress ?? undefined,
  };
}

function host(url: string): string {
  try {
    return new URL(/^[a-z]+:\/\//i.test(url) ? url : `https://${url}`).host;
  } catch {
    return url;
  }
}

/** The text key of a pill and its values. */
export function pillText(use: ToolUse): { key: string; params: Record<string, string | number> } {
  const known = BUILTIN_TOOLS.has(use.name);
  const base = `chat.tool.${known ? use.name : 'other'}`;
  if (use.name === 'image_create' && use.state === 'running') {
    if (use.stage && use.stage !== 'running') return { key: `${base}.${use.stage}`, params: {} };
    if (use.progress) return { key: `${base}.progress`, params: { percent: Math.min(100, Math.round(use.progress * 100)) } };
  }
  const detail = use.detail ?? '';
  const params: Record<string, string> = use.name === 'web_fetch' ? { host: host(detail) } : known ? {} : { name: detail };
  return { key: `${base}.${use.state}`, params };
}

/** The desktop's status pill: the message's own status, "thinking" until text comes. */
export function messagePhase(m: { status: string; content: string; tool_calls?: ToolCallRecord[] }): ChatPhase | null {
  if (m.status === 'queued' || m.status === 'preparing' || m.status === 'loading_model') return m.status;
  if (m.status !== 'running' || m.content) return null;
  // The tool's own pill says what happens.
  return m.tool_calls?.some((c) => c.status === 'pending' || c.status === 'running') ? null : 'thinking';
}
