<script lang="ts">
  import { untrack } from 'svelte';
  import Plus from '@lucide/svelte/icons/plus';
  import {
    Background,
    Controls,
    SvelteFlow,
    type Connection,
    type Edge,
    type Node,
    type Viewport,
  } from '@xyflow/svelte';
  import '@xyflow/svelte/dist/base.css';
  import { t } from '../i18n/index.svelte';
  import {
    INPUT_KINDS,
    MAX_NODES,
    OPERATION_KINDS,
    canConnect,
    connect,
    dropAfter,
    moveNodes,
    nodeById,
    outputSocket,
    placeNode,
    removeNode,
    type Graph,
    type GraphNode,
    type Issue,
    type NodeKind,
    type NodeRun,
    type Pos,
  } from '../automation';
  import { kindName } from '../automationText';
  import CanvasNode from './CanvasNode.svelte';
  import { setCanvas } from './canvasContext';

  /** The Expert canvas: the same graph as the list, drawn as nodes and wires (ADR 0057). */
  let {
    graph,
    issues,
    run,
    selected = $bindable(null),
    onchange,
  }: {
    graph: Graph;
    issues: Issue[];
    run: Record<string, NodeRun> | null;
    selected?: string | null;
    onchange: (g: Graph) => void;
  } = $props();

  type FlowNode = Node<{ node: GraphNode }, 'auto'>;

  const nodeTypes = { auto: CanvasNode };
  const kinds: NodeKind[] = [...OPERATION_KINDS, ...INPUT_KINDS];
  const MENU_WIDTH = 200;
  /** One row per kind plus the padding; the menu scrolls when the canvas is lower. */
  const MENU_HEIGHT = kinds.length * 30 + 12;

  setCanvas({
    get graph() {
      return graph;
    },
    get issues() {
      return issues;
    },
    get run() {
      return run;
    },
  });

  let nodes = $state.raw<FlowNode[]>([]);
  let edges = $state.raw<Edge[]>([]);
  let viewport = $state<Viewport>({ x: 40, y: 40, zoom: 1 });
  let box = $state<HTMLDivElement>();
  let addKind = $state<NodeKind>('chat');
  let menu = $state<{ x: number; y: number; at: Pos } | null>(null);

  let full = $derived(graph.nodes.length >= MAX_NODES);

  // The graph is the source of truth: nodes and wires are rebuilt from it; a node
  // object is kept while its graph node is unchanged, so the canvas keeps its sizes.
  $effect(() => {
    const g = graph;
    const pick = selected;
    untrack(() => {
      const prev = new Map(nodes.map((n) => [n.id, n]));
      nodes = g.nodes.map((n) => {
        const p = prev.get(n.id);
        const isSel = n.id === pick;
        if (p && p.data.node === n && Boolean(p.selected) === isSel) return p;
        return { ...(p ?? {}), id: n.id, type: 'auto', position: { ...n.pos }, data: { node: n }, selected: isSel };
      });
    });
  });

  $effect(() => {
    const g = graph;
    const bad = new Set(issues.filter((i) => i.wire !== null).map((i) => i.wire));
    const wires: Edge[] = g.wires.map((w, i) => {
      const from = nodeById(g, w.from.node);
      const type = from ? outputSocket(from.kind)?.type : undefined;
      return {
        id: `w:${w.to.node}:${w.to.socket}`,
        source: w.from.node,
        sourceHandle: w.from.socket,
        target: w.to.node,
        targetHandle: w.to.socket,
        class: `wire t-${type ?? 'text'}${bad.has(i) ? ' bad' : ''}`,
      };
    });
    const gates: Edge[] = g.nodes.flatMap((n) =>
      (n.params.after ?? []).map((gate) => ({
        id: `a:${n.id}:${gate}`,
        source: gate,
        target: n.id,
        class: 'wire gate',
        label: t('automations.gateLink'),
      })),
    );
    edges = [...wires, ...gates];
  });

  function isValidConnection(c: Connection | Edge): boolean {
    return !!c.targetHandle && canConnect(graph, c.source, c.target, c.targetHandle);
  }

  function onconnect(c: Connection) {
    if (c.targetHandle && canConnect(graph, c.source, c.target, c.targetHandle)) {
      onchange(connect(graph, c.source, c.target, c.targetHandle));
    }
  }

  function ondelete({ nodes: gone, edges: cut }: { nodes: FlowNode[]; edges: Edge[] }) {
    let g = graph;
    for (const e of cut) {
      if (e.id.startsWith('a:')) g = dropAfter(g, e.target, e.source);
      else if (e.targetHandle) g = connect(g, null, e.target, e.targetHandle);
    }
    for (const n of gone) g = removeNode(g, n.id);
    if (gone.some((n) => n.id === selected)) selected = null;
    if (g !== graph) onchange(g);
  }

  function ondragstop({ nodes: moved }: { nodes: FlowNode[] }) {
    const g = moveNodes(graph, moved.map((n) => ({ id: n.id, pos: n.position })));
    if (g !== graph) onchange(g);
  }

  /** Canvas position of a point on the screen. */
  function toFlow(clientX: number, clientY: number): Pos {
    const r = box?.getBoundingClientRect();
    const x = clientX - (r?.left ?? 0);
    const y = clientY - (r?.top ?? 0);
    return { x: (x - viewport.x) / viewport.zoom, y: (y - viewport.y) / viewport.zoom };
  }

  function add(kind: NodeKind, at: Pos) {
    if (full) return;
    const r = placeNode(graph, kind, at);
    selected = r.id;
    onchange(r.graph);
    menu = null;
    const placed = r.graph.nodes.find((n) => n.id === r.id);
    if (placed) reveal(placed.pos);
  }

  /** Pans so a node at `pos` is in view (a free spot may lie below the visible part). */
  function reveal(pos: Pos) {
    const r = box?.getBoundingClientRect();
    if (!r) return;
    const x = pos.x * viewport.zoom + viewport.x;
    const y = pos.y * viewport.zoom + viewport.y;
    const w = 200 * viewport.zoom;
    const h = 220 * viewport.zoom;
    const pad = 16;
    const shift = (start: number, size: number, room: number) =>
      start < pad ? pad - start : start + size > room - pad ? Math.max(pad - start, room - pad - start - size) : 0;
    const dx = shift(x, w, r.width);
    const dy = shift(y, h, r.height);
    if (dx || dy) viewport = { ...viewport, x: viewport.x + dx, y: viewport.y + dy };
  }

  function addInView() {
    const r = box?.getBoundingClientRect();
    const at = r ? toFlow(r.left + r.width / 2 - 100, r.top + r.height / 3) : { x: 0, y: 0 };
    add(addKind, at);
  }

  function onpanecontextmenu({ event }: { event: MouseEvent }) {
    event.preventDefault();
    const r = box?.getBoundingClientRect();
    const width = r?.width ?? 0;
    const height = r?.height ?? 0;
    // Keep the menu inside the canvas: open it up or to the left near an edge.
    let x = event.clientX - (r?.left ?? 0);
    let y = event.clientY - (r?.top ?? 0);
    if (x + MENU_WIDTH > width) x = Math.max(4, x - MENU_WIDTH);
    if (y + MENU_HEIGHT > height) y = Math.max(4, Math.min(y, height) - MENU_HEIGHT);
    menu = { x, y, at: toFlow(event.clientX, event.clientY) };
  }
</script>

<div class="canvas-wrap">
  <div class="toolbar">
    <label class="sr-only" for="canvas-kind">{t('automations.canvas.kind')}</label>
    <select id="canvas-kind" bind:value={addKind}>
      <optgroup label={t('automations.canvas.actions')}>
        {#each OPERATION_KINDS as k (k)}<option value={k}>{kindName(k)}</option>{/each}
      </optgroup>
      <optgroup label={t('automations.canvas.inputs')}>
        {#each INPUT_KINDS as k (k)}<option value={k}>{kindName(k)}</option>{/each}
      </optgroup>
    </select>
    <button type="button" class="btn" onclick={addInView} disabled={full}>
      <Plus size={16} aria-hidden="true" />{t('automations.canvas.add')}
    </button>
    <span class="muted small">{t('automations.canvas.hint')}</span>
  </div>

  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="canvas" bind:this={box} onkeydown={(e) => e.key === 'Escape' && (menu = null)}>
    <SvelteFlow
      bind:nodes
      bind:edges
      bind:viewport
      {nodeTypes}
      {isValidConnection}
      {onconnect}
      {ondelete}
      onnodedragstop={ondragstop}
      onselectiondragstop={(_e, moved) => ondragstop({ nodes: moved as FlowNode[] })}
      onnodeclick={({ node }) => ((selected = node.id), (menu = null))}
      onpaneclick={() => ((selected = null), (menu = null))}
      {onpanecontextmenu}
      deleteKey={['Delete', 'Backspace']}
      zoomOnScroll={false}
      preventScrolling={false}
      fitView
      fitViewOptions={{ maxZoom: 1, padding: 0.15 }}
      minZoom={0.25}
      maxZoom={2}
      proOptions={{ hideAttribution: true }}
    >
      <Background gap={20} />
      <Controls showLock={false} />
    </SvelteFlow>

    {#if menu}
      <div class="menu" role="menu" aria-label={t('automations.canvas.add')} style="left: {menu.x}px; top: {menu.y}px">
        {#each kinds as k (k)}
          <button type="button" role="menuitem" disabled={full} onclick={() => menu && add(k, menu.at)}>{kindName(k)}</button>
        {/each}
      </div>
    {/if}
  </div>
</div>

<style>
  .canvas-wrap {
    display: grid;
    gap: var(--space-2);
    min-width: 0;
  }

  .toolbar {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2);
    align-items: center;
  }

  .muted {
    color: var(--text-muted);
  }

  .small {
    font-size: var(--text-s);
  }

  .canvas {
    position: relative;
    height: clamp(380px, calc(100vh - 280px), 760px);
    border: 1px solid var(--border);
    border-radius: var(--radius-l);
    overflow: hidden;
    --xy-background-color: var(--surface-2);
    --xy-background-pattern-dots-color: var(--border-strong);
    --xy-edge-stroke: var(--text-faint);
    --xy-edge-stroke-width: 2;
    --xy-edge-stroke-selected: var(--accent);
    --xy-connectionline-stroke: var(--accent);
    --xy-connectionline-stroke-width: 2;
    --xy-selection-background-color: var(--accent-soft);
    --xy-selection-border: 1px dotted var(--accent);
    --xy-controls-button-background-color: var(--surface);
    --xy-controls-button-background-color-hover: var(--surface-3);
    --xy-controls-button-color: var(--text);
    --xy-controls-button-border-color: var(--border);
    --xy-edge-label-background-color: var(--surface);
    --xy-edge-label-color: var(--text-muted);
  }

  .canvas :global(.svelte-flow__node) {
    border: 0;
    background: transparent;
    padding: 0;
  }

  .canvas :global(.wire.t-text path.svelte-flow__edge-path) {
    stroke: var(--info);
  }

  .canvas :global(.wire.t-number path.svelte-flow__edge-path) {
    stroke: var(--warn);
  }

  .canvas :global(.wire.t-image path.svelte-flow__edge-path) {
    stroke: var(--ok);
  }

  .canvas :global(.wire.t-audio path.svelte-flow__edge-path) {
    stroke: var(--accent);
  }

  .canvas :global(.wire.t-subtitles path.svelte-flow__edge-path) {
    stroke: var(--speed-usable);
  }

  .canvas :global(.wire.gate path.svelte-flow__edge-path) {
    stroke: var(--text-faint);
    stroke-dasharray: 6 4;
  }

  .canvas :global(.wire.bad path.svelte-flow__edge-path) {
    stroke: var(--error);
  }

  .canvas :global(.wire.selected path.svelte-flow__edge-path) {
    stroke-width: 4;
  }

  .canvas :global(.svelte-flow__edge-label) {
    font-size: var(--text-xs);
  }

  .menu {
    position: absolute;
    z-index: 10;
    display: grid;
    width: 200px;
    max-height: calc(100% - 8px);
    overflow-y: auto;
    padding: var(--space-1);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-m);
    background: var(--surface);
    box-shadow: var(--shadow);
  }

  .menu button {
    padding: var(--space-1) var(--space-2);
    border: 0;
    border-radius: var(--radius-s);
    background: transparent;
    color: var(--text);
    text-align: left;
  }

  .menu button:hover:not(:disabled) {
    background: var(--accent-soft);
  }
</style>
