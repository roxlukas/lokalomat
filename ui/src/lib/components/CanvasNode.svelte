<script lang="ts">
  import { Handle, Position, useConnection, type NodeProps } from '@xyflow/svelte';
  import { t } from '../i18n/index.svelte';
  import { canConnect, inputSockets, nodeIssues, outputSocket, wireIssuesInto, type GraphNode } from '../automation';
  import { kindName, nodeName, socketName, typeName } from '../automationText';
  import { getCanvas } from './canvasContext';

  /** One node on the Expert canvas: a socket per input on the left, its output on the right (ADR 0057). */
  let { data, selected }: NodeProps & { data: { node: GraphNode } } = $props();

  const canvas = getCanvas();
  let node = $derived(data.node);
  let sockets = $derived(inputSockets(node));
  let out = $derived(outputSocket(node.kind));
  let own = $derived(nodeIssues(canvas.issues, node.id));
  let badWires = $derived(wireIssuesInto(canvas.graph, canvas.issues, node.id));
  let state = $derived(canvas.run?.[node.id] ?? null);
  let title = $derived(nodeName(canvas.graph, node));
  let preview = $derived(state?.output?.text ? state.output.text.slice(0, 80) : '');

  /** While a wire is dragged from an output, inputs that do not fit fade. */
  const connection = useConnection();
  let dragFrom = $derived(
    connection.current.inProgress && connection.current.fromHandle?.type === 'source' ? connection.current.fromNode.id : null,
  );
</script>

<div class="box" class:selected class:bad={own.length > 0} data-node={node.id}>
  <header>
    <span class="name">{title}</span>
    {#if node.label?.trim()}<span class="kind">{kindName(node.kind)}</span>{/if}
  </header>

  {#if state}
    <span class="badge s-{state.status}">{state.skipped ? t('decisions.skipped') : t(`jobs.status.${state.status}`)}</span>
  {/if}

  {#each sockets as s (s.name)}
    {@const bad = badWires.some((w) => w.socket === s.name)}
    {@const dim = dragFrom !== null && !canConnect(canvas.graph, dragFrom, node.id, s.name)}
    <div class="row in" class:bad class:dim>
      <Handle type="target" position={Position.Left} id={s.name} class="sock t-{s.type}" title={typeName(s.type)} />
      <span>{socketName(node, s)}{s.required ? '' : ` ${t('automations.optional')}`}</span>
    </div>
  {/each}

  {#if preview}
    <p class="preview" title={state?.output?.text}>{preview}</p>
  {/if}

  {#if out}
    <div class="row out">
      <span>{typeName(out.type)}</span>
      <Handle type="source" position={Position.Right} id={out.name} class="sock t-{out.type}" title={typeName(out.type)} />
    </div>
  {/if}

  {#each own as code (code)}
    <p class="issue">{t(`pipelines.issues.${code}`)}</p>
  {/each}
</div>

<style>
  .box {
    display: grid;
    gap: var(--space-1);
    width: 200px;
    padding: var(--space-2) 0;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-m);
    background: var(--surface);
    color: var(--text);
    font-size: var(--text-s);
    box-shadow: var(--shadow);
  }

  .box.selected {
    border-color: var(--accent);
    outline: 2px solid var(--accent-soft);
  }

  .box.bad {
    border-color: var(--error);
  }

  header {
    display: grid;
    padding: 0 var(--space-3) var(--space-1);
    border-bottom: 1px solid var(--border);
  }

  .name {
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .kind {
    color: var(--text-muted);
    font-size: var(--text-xs);
  }

  .badge {
    justify-self: start;
    margin: 0 var(--space-3);
    padding: 0 var(--space-2);
    border-radius: var(--radius-pill);
    background: var(--surface-3);
    font-size: var(--text-xs);
  }

  .badge.s-done {
    background: var(--ok-bg);
    color: var(--ok);
  }

  .badge.s-failed {
    background: var(--error-bg);
    color: var(--error);
  }

  .badge.s-running,
  .badge.s-loading_model,
  .badge.s-preparing {
    background: var(--busy-bg);
    color: var(--busy);
  }

  .row {
    position: relative;
    padding: 2px var(--space-3);
    color: var(--text-muted);
  }

  .row.out {
    text-align: right;
  }

  .row.bad {
    color: var(--error);
  }

  .row.dim {
    opacity: 0.35;
  }

  .preview {
    margin: 0 var(--space-3);
    color: var(--text-muted);
    font-size: var(--text-xs);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .issue {
    margin: 0 var(--space-3);
    color: var(--error);
    font-size: var(--text-xs);
  }

  .row :global(.sock) {
    width: 12px;
    height: 12px;
    border: 2px solid var(--surface);
  }

  .row :global(.sock.t-text) {
    background: var(--info);
  }

  .row :global(.sock.t-number) {
    background: var(--warn);
  }

  .row :global(.sock.t-image) {
    background: var(--ok);
  }

  .row :global(.sock.t-audio) {
    background: var(--accent);
  }

  .row :global(.sock.t-subtitles) {
    background: var(--speed-usable);
  }
</style>
