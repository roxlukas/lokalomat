/**
 * Automations as node graphs (ADR 0057): types, sockets, checks and editing
 * helpers shared by the list (Basic) and the canvas (Expert). Mirrors the
 * crate `lokalsi_automations`; the backend validates again before a run.
 */
import type { DecisionGate, DecisionQuestion, JobStatus } from './ipc';
import { gateFits, questionIssue } from './decisions';

export type SocketType = 'text' | 'number' | 'image' | 'audio' | 'subtitles';
export type NodeKind =
  | 'input_text'
  | 'input_number'
  | 'input_image'
  | 'input_audio'
  | 'transcribe'
  | 'chat'
  | 'speak'
  | 'image'
  | 'decide'
  | 'join';

export interface ModelRef {
  model_id: string;
  variant_id: string;
}

export interface NodeParams {
  model?: ModelRef | null;
  prompt?: string | null;
  language?: string | null;
  voice_id?: number | null;
  aspect?: string | null;
  question?: DecisionQuestion | null;
  gate?: DecisionGate | null;
  after?: string[];
  text?: string | null;
  number?: number | null;
  min?: number | null;
  max?: number | null;
  step?: number | null;
  multiline?: boolean | null;
  temperature?: number | null;
  max_tokens?: number | null;
  top_p?: number | null;
  seed?: number | null;
  speech?: Record<string, number>;
  steps?: number | null;
  cfg?: number | null;
  negative_prompt?: string | null;
  separator?: string | null;
  wired?: string[];
  [key: string]: unknown;
}

export interface Pos {
  x: number;
  y: number;
}

export interface GraphNode {
  id: string;
  kind: NodeKind;
  label?: string | null;
  pos: Pos;
  params: NodeParams;
}

export interface SocketRef {
  node: string;
  socket: string;
}

export interface Wire {
  from: SocketRef;
  to: SocketRef;
}

export interface Graph {
  version: number;
  nodes: GraphNode[];
  wires: Wire[];
}

export interface Automation {
  id: number | null;
  name: string;
  template: string | null;
  graph: Graph;
}

export interface Issue {
  node: string | null;
  wire: number | null;
  code: string;
}

export interface InputValue {
  text?: string | null;
  number?: number | null;
  file?: string | null;
}

export interface NodeOutput {
  type: SocketType;
  text: string;
  number?: number | null;
  files: string[];
  gate_passed?: boolean | null;
}

export interface NodeRun {
  status: JobStatus;
  job_id: number | null;
  output: NodeOutput | null;
  error: string | null;
  duration_ms: number | null;
  skipped: boolean;
}

export interface AutomationRun {
  id: number;
  automation_id: number | null;
  name: string;
  status: JobStatus;
  definition: Automation;
  inputs: Record<string, InputValue>;
  nodes: Record<string, NodeRun>;
  error: string | null;
  created_at: number;
  finished_at: number | null;
}

export interface SocketSpec {
  name: string;
  type: SocketType;
  required: boolean;
}

export const MAX_NODES = 24;
export const MAX_PROMPT_CHARS = 8000;
export const MAX_VARIABLES = 4;
export const INPUT_VAR = '{{input}}';
/** Canvas grid of the auto-layout (as in Rust). */
export const COLUMN_WIDTH = 300;
export const ROW_HEIGHT = 200;

export const INPUT_KINDS: NodeKind[] = ['input_text', 'input_number', 'input_image', 'input_audio'];
export const OPERATION_KINDS: NodeKind[] = ['transcribe', 'chat', 'speak', 'image', 'decide', 'join'];
/** Inputs of a join node: the first two are required. */
export const JOIN_INPUTS = ['text1', 'text2', 'text3', 'text4'];
/** Kinds only Expert mode offers (ADR 0024). */
export const EXPERT_KINDS: NodeKind[] = ['decide'];
/** Expert number parameters that may become a number input. */
export const WIRABLE: Partial<Record<NodeKind, string[]>> = {
  image: ['seed'],
  chat: ['temperature'],
  speak: ['speed'],
};

/** Catalogue modality of the model a node uses. */
export const KIND_MODALITY: Partial<Record<NodeKind, 'stt' | 'llm' | 'tts' | 'image' | 'decision'>> = {
  transcribe: 'stt',
  chat: 'llm',
  speak: 'tts',
  image: 'image',
  decide: 'decision',
};

export function isInput(kind: NodeKind): boolean {
  return INPUT_KINDS.includes(kind);
}

/** A wire may carry `from` into an input of type `into`: same type, or subtitles/number into text. */
export function feeds(from: SocketType, into: SocketType): boolean {
  return from === into || (into === 'text' && (from === 'subtitles' || from === 'number'));
}

const OUTPUTS: Record<NodeKind, SocketSpec> = {
  input_text: { name: 'text', type: 'text', required: false },
  input_number: { name: 'number', type: 'number', required: false },
  input_image: { name: 'image', type: 'image', required: false },
  input_audio: { name: 'audio', type: 'audio', required: false },
  transcribe: { name: 'text', type: 'subtitles', required: false },
  chat: { name: 'text', type: 'text', required: false },
  speak: { name: 'audio', type: 'audio', required: false },
  image: { name: 'image', type: 'image', required: false },
  decide: { name: 'answer', type: 'text', required: false },
  join: { name: 'text', type: 'text', required: false },
};

export function outputSocket(kind: NodeKind): SocketSpec | null {
  return OUTPUTS[kind] ?? null;
}

/** The `{{name}}` variables of a prompt other than `{{input}}`, in order, once each. */
export function promptVariables(prompt: string): string[] {
  const out: string[] = [];
  for (const m of prompt.matchAll(/\{\{([A-Za-z0-9_]{1,32})\}\}/g)) {
    const name = m[1]!;
    if (name !== 'input' && !out.includes(name)) out.push(name);
  }
  return out;
}

/** Input sockets of a node: fixed per kind, plus chat variables and wired parameters. */
export function inputSockets(node: GraphNode): SocketSpec[] {
  const s = (name: string, type: SocketType, required: boolean): SocketSpec => ({ name, type, required });
  let out: SocketSpec[];
  switch (node.kind) {
    case 'transcribe':
      out = [s('audio', 'audio', true)];
      break;
    case 'chat':
      out = [
        s('input', 'text', true),
        ...promptVariables(node.params.prompt ?? '').map((v) => s(v, 'text', true)),
        s('image', 'image', false),
      ];
      break;
    case 'speak':
    case 'decide':
      out = [s('text', 'text', true)];
      break;
    case 'image':
      out = [s('prompt', 'text', true)];
      break;
    case 'join':
      out = JOIN_INPUTS.map((n, i) => s(n, 'text', i < 2));
      break;
    default:
      out = [];
  }
  for (const p of node.params.wired ?? []) {
    if ((WIRABLE[node.kind] ?? []).includes(p) && !out.some((x) => x.name === p)) out.push(s(p, 'number', true));
  }
  return out;
}

export function nodeById(g: Graph, id: string): GraphNode | undefined {
  return g.nodes.find((n) => n.id === id);
}

export function wireInto(g: Graph, node: string, socket: string): Wire | undefined {
  return g.wires.find((w) => w.to.node === node && w.to.socket === socket);
}

/** Nodes whose output no wire reads: the automation's results. */
export function results(g: Graph): GraphNode[] {
  return g.nodes.filter((n) => !isInput(n.kind) && !g.wires.some((w) => w.from.node === n.id));
}

/** Nodes reading `id`'s output. */
export function consumers(g: Graph, id: string): GraphNode[] {
  const ids = new Set(g.wires.filter((w) => w.from.node === id).map((w) => w.to.node));
  return g.nodes.filter((n) => ids.has(n.id));
}

function edges(g: Graph): [number, number][] {
  const index = new Map(g.nodes.map((n, i) => [n.id, i]));
  const out: [number, number][] = [];
  for (const w of g.wires) {
    const a = index.get(w.from.node);
    const b = index.get(w.to.node);
    if (a !== undefined && b !== undefined) out.push([a, b]);
  }
  g.nodes.forEach((n, i) => {
    for (const a of n.params.after ?? []) {
      const j = index.get(a);
      if (j !== undefined) out.push([j, i]);
    }
  });
  return out;
}

/**
 * Node indices in run order (ties: top to bottom, left to right, list order).
 * `loop` holds the nodes that sit on a loop.
 */
export function order(g: Graph): { sorted: number[]; loop: number[] } {
  const n = g.nodes.length;
  const e = edges(g);
  const indegree = new Array<number>(n).fill(0);
  for (const [, to] of e) indegree[to]!++;
  const taken = new Array<boolean>(n).fill(false);
  const sorted: number[] = [];
  const before = (a: number, b: number) => {
    const pa = g.nodes[a]!.pos;
    const pb = g.nodes[b]!.pos;
    return pa.y !== pb.y ? pa.y < pb.y : pa.x !== pb.x ? pa.x < pb.x : a < b;
  };
  for (;;) {
    let next = -1;
    for (let i = 0; i < n; i++) {
      if (!taken[i] && indegree[i] === 0 && (next < 0 || before(i, next))) next = i;
    }
    if (next < 0) break;
    taken[next] = true;
    sorted.push(next);
    for (const [from, to] of e) if (from === next) indegree[to]!--;
  }
  const loop: number[] = [];
  for (let start = 0; start < n; start++) {
    if (taken[start]) continue;
    const seen = new Set<number>();
    const stack = [start];
    let found = false;
    while (stack.length && !found) {
      const v = stack.pop()!;
      for (const [from, to] of e) {
        if (from !== v || taken[to]) continue;
        if (to === start) found = true;
        else if (!seen.has(to)) {
          seen.add(to);
          stack.push(to);
        }
      }
    }
    if (found) loop.push(start);
  }
  return { sorted, loop };
}

/** The nodes in run order (nodes on a loop last, in list order). */
export function ordered(g: Graph): GraphNode[] {
  const { sorted } = order(g);
  const rest = g.nodes.filter((_, i) => !sorted.includes(i));
  return [...sorted.map((i) => g.nodes[i]!), ...rest];
}

/** True when `target` can be reached from `from` along wires and `after` links. */
export function reaches(g: Graph, from: string, target: string): boolean {
  const seen = new Set<string>();
  const stack = [from];
  while (stack.length) {
    const v = stack.pop()!;
    if (v === target) return true;
    if (seen.has(v)) continue;
    seen.add(v);
    for (const w of g.wires) if (w.from.node === v) stack.push(w.to.node);
    for (const n of g.nodes) if ((n.params.after ?? []).includes(v)) stack.push(n.id);
  }
  return false;
}

export function validate(name: string, g: Graph): Issue[] {
  const issues: Issue[] = [];
  const node = (id: string, code: string) => issues.push({ node: id, wire: null, code });
  const wire = (i: number, code: string) => issues.push({ node: null, wire: i, code });
  if (!name.trim()) issues.push({ node: null, wire: null, code: 'no_name' });
  if (g.nodes.length === 0) {
    issues.push({ node: null, wire: null, code: 'no_nodes' });
    return issues;
  }
  if (g.nodes.length > MAX_NODES) issues.push({ node: null, wire: null, code: 'too_many_nodes' });
  if (g.nodes.every((n) => isInput(n.kind))) issues.push({ node: null, wire: null, code: 'no_result' });

  const seen = new Set<string>();
  for (const n of g.nodes) {
    if (!n.id.trim() || seen.has(n.id)) node(n.id, 'duplicate_id');
    seen.add(n.id);
    if (!(n.kind in OUTPUTS)) node(n.id, 'unknown_kind');
  }

  const taken = new Set<string>();
  g.wires.forEach((w, i) => {
    const fromNode = nodeById(g, w.from.node);
    const from = fromNode ? outputSocket(fromNode.kind) : null;
    const toNode = nodeById(g, w.to.node);
    const to = toNode ? inputSockets(toNode).find((s) => s.name === w.to.socket) : undefined;
    if (!from || from.name !== w.from.socket || !to) {
      wire(i, 'unknown_socket');
      return;
    }
    if (!feeds(from.type, to.type)) wire(i, 'type_mismatch');
    const key = `${w.to.node}\u0000${w.to.socket}`;
    if (taken.has(key)) wire(i, 'input_taken');
    taken.add(key);
  });

  for (const i of order(g).loop) node(g.nodes[i]!.id, 'cycle');

  for (const n of g.nodes) {
    const p = n.params;
    if (isInput(n.kind)) {
      if (!g.wires.some((w) => w.from.node === n.id)) node(n.id, 'unused_input');
      if (p.min != null && p.max != null && p.min > p.max) node(n.id, 'bad_range');
      continue;
    }
    if (inputSockets(n).some((s) => s.required && !wireInto(g, n.id, s.name))) node(n.id, 'missing_input');
    if (p.prompt != null) {
      if (p.prompt.length > MAX_PROMPT_CHARS) node(n.id, 'prompt_too_long');
      if (n.kind === 'chat' && promptVariables(p.prompt).length > MAX_VARIABLES) node(n.id, 'too_many_variables');
    }
    if (n.kind === 'decide') {
      if (!p.question) node(n.id, 'no_question');
      else if (questionIssue(p.question)) node(n.id, 'bad_question');
      else if (p.gate && !gateFits(p.gate, p.question)) node(n.id, 'bad_gate');
    }
    const badAfter = (p.after ?? []).some((a) => {
      const d = nodeById(g, a);
      return a === n.id || !d || d.kind !== 'decide' || !d.params.gate;
    });
    if (badAfter) node(n.id, 'bad_after');
  }
  return issues;
}

/** Issue codes of one node. */
export function nodeIssues(issues: Issue[], id: string): string[] {
  return issues.filter((i) => i.node === id).map((i) => i.code);
}

/** Issue codes of the wires into one node's inputs. */
export function wireIssuesInto(g: Graph, issues: Issue[], id: string): { socket: string; code: string }[] {
  return issues
    .filter((i) => i.wire !== null && g.wires[i.wire]?.to.node === id)
    .map((i) => ({ socket: g.wires[i.wire!]!.to.socket, code: i.code }));
}

/** True when the graph needs Expert mode (Basic hides such templates). */
export function needsExpert(g: Graph): boolean {
  return g.nodes.some((n) => EXPERT_KINDS.includes(n.kind) || (n.params.wired ?? []).length > 0);
}

/** Default parameters of a new node. */
export function defaultParams(kind: NodeKind): NodeParams {
  switch (kind) {
    case 'chat':
      return { prompt: INPUT_VAR };
    case 'transcribe':
      return { language: 'auto' };
    case 'speak':
      return { language: 'pl' };
    case 'image':
      return { aspect: '1:1' };
    case 'decide':
      return { question: { id: 'q1', instructions: '', type: 'yes_no' }, gate: null };
    case 'input_text':
      return { text: '' };
    case 'input_number':
      return { number: 0 };
    default:
      return {};
  }
}

/** A node id not used yet (`n1`, `n2`, …). */
export function freshId(g: Graph, prefix = 'n'): string {
  for (let i = 1; ; i++) {
    const id = `${prefix}${i}`;
    if (!g.nodes.some((n) => n.id === id)) return id;
  }
}

/** A deep copy safe to edit (templates stay unchanged). */
export function copyAutomation(a: Automation): Automation {
  return JSON.parse(JSON.stringify(a)) as Automation;
}

/** Sets (or clears, `from` = null) the wire into `to`'s `socket`. */
export function connect(g: Graph, from: string | null, to: string, socket: string): Graph {
  const wires = g.wires.filter((w) => !(w.to.node === to && w.to.socket === socket));
  const src = from ? nodeById(g, from) : undefined;
  const out = src ? outputSocket(src.kind) : null;
  if (src && out) wires.push({ from: { node: src.id, socket: out.name }, to: { node: to, socket } });
  return { ...g, wires };
}

/** Nodes that may feed `node`'s `socket`: fitting type, and no loop. */
export function sourceOptions(g: Graph, node: GraphNode, socket: SocketSpec): GraphNode[] {
  return ordered(g).filter((n) => {
    const out = outputSocket(n.kind);
    return n.id !== node.id && out && feeds(out.type, socket.type) && !reaches(g, node.id, n.id);
  });
}

/** Drops wires whose ends no longer exist or no longer fit (after a kind or prompt change). */
export function pruneWires(g: Graph): Graph {
  const wires = g.wires.filter((w) => {
    const a = nodeById(g, w.from.node);
    const b = nodeById(g, w.to.node);
    if (!a || !b) return false;
    const out = outputSocket(a.kind);
    const into = inputSockets(b).find((s) => s.name === w.to.socket);
    return !!out && out.name === w.from.socket && !!into && feeds(out.type, into.type);
  });
  return wires.length === g.wires.length ? g : { ...g, wires };
}

/**
 * Adds a node (Basic "Dodaj krok"): placed right of the last node, its first
 * input wired to the last node whose output fits, else to an input node that
 * fits, else to a new input node of the right type.
 */
export function addNode(g: Graph, kind: NodeKind): { graph: Graph; id: string } {
  const id = freshId(g);
  const list = ordered(g);
  const last = list[list.length - 1];
  const node: GraphNode = {
    id,
    kind,
    label: null,
    pos: last ? { x: last.pos.x + COLUMN_WIDTH, y: last.pos.y } : { x: isInput(kind) ? 0 : COLUMN_WIDTH, y: 0 },
    params: defaultParams(kind),
  };
  let graph: Graph = { ...g, nodes: [...g.nodes, node] };
  const first = inputSockets(node)[0];
  if (!first) return { graph, id };
  const fits = (n: GraphNode) => {
    const out = outputSocket(n.kind);
    return !!out && feeds(out.type, first.type);
  };
  const source = [...list].reverse().find((n) => !isInput(n.kind) && fits(n)) ?? list.find((n) => isInput(n.kind) && fits(n));
  if (source) return { graph: connect(graph, source.id, id, first.name), id };
  const inputKind: NodeKind = first.type === 'audio' ? 'input_audio' : first.type === 'image' ? 'input_image' : first.type === 'number' ? 'input_number' : 'input_text';
  const inId = freshId(graph, 'in');
  const inputNode: GraphNode = {
    id: inId,
    kind: inputKind,
    label: null,
    pos: { x: node.pos.x - COLUMN_WIDTH, y: node.pos.y + ROW_HEIGHT },
    params: defaultParams(inputKind),
  };
  graph = { ...graph, nodes: [...graph.nodes, inputNode] };
  return { graph: connect(graph, inId, id, first.name), id };
}

/** The nearest place at or below `pos` where a new node does not cover another one. */
export function freeSpot(g: Graph, pos: Pos): Pos {
  const at = { x: Math.round(pos.x), y: Math.round(pos.y) };
  const taken = (p: Pos) => g.nodes.some((n) => Math.abs(n.pos.x - p.x) < 220 && Math.abs(n.pos.y - p.y) < 160);
  for (let i = 0; i < MAX_NODES && taken(at); i++) at.y += 160;
  return at;
}

/** Adds an unwired node at a canvas position, moved down past nodes it would cover (Expert canvas). */
export function placeNode(g: Graph, kind: NodeKind, pos: Pos): { graph: Graph; id: string } {
  const id = freshId(g, isInput(kind) ? 'in' : 'n');
  const node: GraphNode = { id, kind, label: null, pos: freeSpot(g, pos), params: defaultParams(kind) };
  return { graph: { ...g, nodes: [...g.nodes, node] }, id };
}

/** Moves nodes (canvas drag); positions are whole numbers. */
export function moveNodes(g: Graph, moved: { id: string; pos: Pos }[]): Graph {
  const at = new Map(moved.map((m) => [m.id, m.pos]));
  if (!g.nodes.some((n) => at.has(n.id))) return g;
  return {
    ...g,
    nodes: g.nodes.map((n) => {
      const p = at.get(n.id);
      return p ? { ...n, pos: { x: Math.round(p.x), y: Math.round(p.y) } } : n;
    }),
  };
}

/** True when a wire from `from`'s output into `to`'s `socket` fits and makes no loop (canvas drag). */
export function canConnect(g: Graph, from: string, to: string, socket: string): boolean {
  const a = nodeById(g, from);
  const b = nodeById(g, to);
  if (!a || !b || a.id === b.id) return false;
  const out = outputSocket(a.kind);
  const into = inputSockets(b).find((s) => s.name === socket);
  return !!out && !!into && feeds(out.type, into.type) && !reaches(g, b.id, a.id);
}

/** Drops `node`'s wait for the gate `gate` (an `after` link). */
export function dropAfter(g: Graph, node: string, gate: string): Graph {
  return {
    ...g,
    nodes: g.nodes.map((n) => (n.id === node ? { ...n, params: { ...n.params, after: (n.params.after ?? []).filter((a) => a !== gate) } } : n)),
  };
}

/** Removes a node with its wires and the `after` links to it. */
export function removeNode(g: Graph, id: string): Graph {
  return {
    ...g,
    nodes: g.nodes
      .filter((n) => n.id !== id)
      .map((n) => ((n.params.after ?? []).includes(id) ? { ...n, params: { ...n.params, after: n.params.after!.filter((a) => a !== id) } } : n)),
    wires: g.wires.filter((w) => w.from.node !== id && w.to.node !== id),
  };
}

/** Changes a node's kind: fresh parameters, wires that no longer fit are dropped. */
export function setKind(g: Graph, id: string, kind: NodeKind): Graph {
  const nodes = g.nodes.map((n) => (n.id === id ? { ...n, kind, params: { ...defaultParams(kind), after: n.params.after } } : n));
  return pruneWires({ ...g, nodes });
}

/** Changes a node's parameters; prompt variables may add or drop inputs. */
export function patchParams(g: Graph, id: string, values: Partial<NodeParams>): Graph {
  const nodes = g.nodes.map((n) => (n.id === id ? { ...n, params: { ...n.params, ...values } } : n));
  return pruneWires({ ...g, nodes });
}

/** Places nodes on a grid (column = longest path from a node without sources). */
export function layout(g: Graph): Graph {
  const { sorted } = order(g);
  const index = new Map(g.nodes.map((n, i) => [n.id, i]));
  const column = new Array<number>(g.nodes.length).fill(0);
  for (const i of sorted) {
    const n = g.nodes[i]!;
    const sources = [
      ...g.wires.filter((w) => w.to.node === n.id).map((w) => index.get(w.from.node)),
      ...(n.params.after ?? []).map((a) => index.get(a)),
    ].filter((x): x is number => x !== undefined);
    column[i] = sources.length ? Math.max(...sources.map((s) => column[s]! + 1)) : 0;
  }
  const rows: number[] = [];
  const nodes = g.nodes.map((n) => ({ ...n }));
  for (const i of sorted) {
    const c = column[i]!;
    rows[c] = rows[c] ?? 0;
    nodes[i]!.pos = { x: c * COLUMN_WIDTH, y: rows[c]! * ROW_HEIGHT };
    rows[c]!++;
  }
  return { ...g, nodes };
}
