/**
 * The tool pills of an answer on the phone (ADR 0071). They are kept with the answer, so
 * an old chat still shows what the model used.
 */
import type { Turn } from './api';
import { toStage, toolDetail, type ToolUse } from '../lib/toolUse';

/** Longest page address or picture description kept with the chat (localStorage is small). */
const MAX_DETAIL = 300;

export function startTool(turn: Turn, call: { id: string; name: string; arguments: string }): void {
  const detail = toolDetail(call.name, call.arguments).slice(0, MAX_DETAIL);
  const use: ToolUse = { id: call.id, name: call.name, state: 'running', ...(detail ? { detail } : {}) };
  turn.tools = [...(turn.tools ?? []), use];
}

/** The tool ended: an `error` in its result is what the model got too. */
export function endTool(turn: Turn, id: string, result: Record<string, unknown>): void {
  turn.tools = turn.tools?.map((u) =>
    u.id === id && u.state === 'running'
      ? { id, name: u.name, state: 'error' in result ? 'error' : 'done', ...(u.detail ? { detail: u.detail } : {}) }
      : u,
  );
}

/** The picture being made moved on (its job on the computer). */
export function pictureStep(turn: Turn, status: string, progress: number | null): void {
  turn.tools = turn.tools?.map((u) =>
    u.name === 'image_create' && u.state === 'running' ? { ...u, stage: toStage(status), progress: progress ?? undefined } : u,
  );
}

/** Nothing runs any more (stopped, failed, or the app was closed meanwhile). */
export function settleTools(turn: Turn): void {
  for (const u of turn.tools ?? []) if (u.state === 'running') endTool(turn, u.id, { error: 'stopped' });
}

/** The answer has something to show; an empty one is dropped. */
export function hasAnswer(turn: Turn | undefined): boolean {
  return !!turn && !!(turn.content || turn.tools?.length || turn.images?.length);
}
