/** Shared state of the Expert canvas, read by every node on it (ADR 0057). */
import { getContext, setContext } from 'svelte';
import type { Graph, Issue, NodeRun } from '../automation';

export interface CanvasState {
  readonly graph: Graph;
  readonly issues: Issue[];
  /** Node states of the latest run shown next to the canvas, if any. */
  readonly run: Record<string, NodeRun> | null;
}

const KEY = Symbol('automation-canvas');

export function setCanvas(state: CanvasState): void {
  setContext(KEY, state);
}

export function getCanvas(): CanvasState {
  return getContext<CanvasState>(KEY);
}
