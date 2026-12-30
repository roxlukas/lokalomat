<script lang="ts">
  import Workflow from '@lucide/svelte/icons/workflow';
  import Plus from '@lucide/svelte/icons/plus';
  import Play from '@lucide/svelte/icons/play';
  import Save from '@lucide/svelte/icons/save';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import List from '@lucide/svelte/icons/list';
  import Network from '@lucide/svelte/icons/network';
  import FileAudio from '@lucide/svelte/icons/file-audio';
  import ImageIcon from '@lucide/svelte/icons/image';
  import { open as openDialog } from '@tauri-apps/plugin-dialog';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import AutomationRunCard from '../lib/components/AutomationRunCard.svelte';
  import NodeCard from '../lib/components/NodeCard.svelte';
  import AutomationCanvas from '../lib/components/AutomationCanvas.svelte';
  import AutomationList from '../lib/components/AutomationList.svelte';
  import { rail } from '../lib/rail.svelte';
  import { t } from '../lib/i18n/index.svelte';
  import { inTauri } from '../lib/ipc';
  import { describeError } from '../lib/feedback';
  import { AUDIO_EXTENSIONS } from '../lib/media';
  import { settings } from '../lib/settings.svelte';
  import { voices } from '../lib/voices.svelte';
  import { automations } from '../lib/automations.svelte';
  import {
    EXPERT_KINDS,
    INPUT_KINDS,
    MAX_NODES,
    OPERATION_KINDS,
    addNode,
    copyAutomation,
    isInput,
    ordered,
    validate,
    type Automation,
    type Graph,
    type GraphNode,
    type InputValue,
    type NodeKind,
  } from '../lib/automation';
  import { kindName, nodeName } from '../lib/automationText';

  const IMAGE_EXTENSIONS = ['png', 'jpg', 'jpeg', 'webp'];

  let editing = $state<Automation | null>(null);
  let dirty = $state(false);
  let addKind = $state<NodeKind>('chat');
  let values = $state<Record<string, InputValue>>({});
  let error = $state('');
  let note = $state('');
  let confirmDelete = $state(false);
  let myRuns = $state<number[]>([]);
  /** Expert only: the list or the canvas; both edit the same graph. */
  let look = $state<'list' | 'canvas'>('canvas');
  let picked = $state<string | null>(null);
  /** Changes when another automation opens, so the canvas fits it anew. */
  let opened = $state(0);

  let expert = $derived(settings.value.expert);
  let issues = $derived(editing ? validate(editing.name, editing.graph) : []);
  let list = $derived<GraphNode[]>(editing ? ordered(editing.graph) : []);
  let inputNodes = $derived(list.filter((n) => isInput(n.kind)));
  let missing = $derived(inputNodes.filter((n) => !hasValue(n)));
  let canRun = $derived(Boolean(editing) && issues.length === 0 && missing.length === 0 && inTauri);
  let runs = $derived(myRuns.map((id) => automations.run(id)).filter((r) => r !== undefined).reverse());
  let showCanvas = $derived(expert && look === 'canvas');
  let pickedNode = $derived(editing && picked ? (editing.graph.nodes.find((n) => n.id === picked) ?? null) : null);
  let lastRun = $derived(runs[0]?.nodes ?? null);
  let addKinds = $derived([...OPERATION_KINDS, ...INPUT_KINDS].filter((k) => expert || !EXPERT_KINDS.includes(k)));

  function hasValue(n: GraphNode): boolean {
    const v = values[n.id];
    switch (n.kind) {
      case 'input_text':
        return Boolean(v?.text?.trim() || n.params.text?.trim());
      case 'input_number':
        return v?.number != null || n.params.number != null;
      default:
        return Boolean(v?.file);
    }
  }

  $effect(() => {
    if (!automations.loaded) void automations.load();
    if (!voices.loaded) void voices.load();
  });

  // The list (in the sidebar, or here while it is collapsed) asks; the editor opens.
  $effect(() => {
    const request = automations.request;
    if (!request) return;
    automations.request = null;
    if (request.kind === 'new') create();
    else open(request.automation, request.kind === 'template');
  });

  // The list marks what is open.
  $effect(() => {
    automations.current = editing ? { id: editing.id, template: editing.template } : null;
  });
  $effect(() => () => (automations.current = null));

  function open(a: Automation, isTemplate: boolean) {
    const copy = copyAutomation(a);
    if (isTemplate) copy.id = null;
    editing = copy;
    dirty = isTemplate;
    error = '';
    note = '';
    confirmDelete = false;
    values = {};
    picked = null;
    opened++;
    myRuns = automations.runs.filter((r) => copy.id != null && r.automation_id === copy.id).map((r) => r.id);
  }

  function create() {
    const first = addNode({ version: 1, nodes: [], wires: [] }, 'chat').graph;
    editing = { id: null, name: t('pipelines.newName'), template: null, graph: first };
    dirty = true;
    myRuns = [];
    values = {};
    picked = null;
    opened++;
    error = '';
    note = '';
  }

  function change(graph: Graph) {
    if (!editing) return;
    editing = { ...editing, graph };
    dirty = true;
    note = '';
  }

  function add() {
    if (!editing) return;
    change(addNode(editing.graph, addKind).graph);
  }

  async function act(fn: () => Promise<unknown>) {
    error = '';
    note = '';
    try {
      await fn();
    } catch (e) {
      error = describeError(e);
    }
  }

  async function save() {
    if (!editing) return;
    const saved = await automations.save(editing);
    editing = copyAutomation(saved);
    dirty = false;
    note = t('pipelines.saved');
  }

  async function remove() {
    if (!editing?.id) return;
    await automations.remove(editing.id);
    editing = null;
    confirmDelete = false;
  }

  async function pickFile(id: string, extensions: string[], name: string) {
    const path = await openDialog({ multiple: false, directory: false, filters: [{ name, extensions }] }).catch(() => null);
    if (typeof path === 'string') values = { ...values, [id]: { file: path } };
  }

  async function run() {
    if (!editing || !canRun) return;
    const started = await automations.start(editing, $state.snapshot(values));
    myRuns = [...myRuns, started.id];
  }
</script>

<div class="view" class:wide={showCanvas}>
  <div class="top">
    <div class="heading">
      <h1>{t('views.pipelines.title')}</h1>
      <p class="muted">{t('views.pipelines.body')}</p>
    </div>
  </div>

  <div class="layout" class:solo={rail.expanded}>
    <!-- The list sits in the expanded sidebar; with the sidebar collapsed it is here. -->
    {#if !rail.expanded}<aside class="list"><AutomationList /></aside>{/if}

    <section class="editor" aria-label={t('pipelines.editor')}>
      {#if !editing}
        <EmptyState icon={Workflow} title={t('pipelines.pickTitle')} body={t('pipelines.pickBody')} />
      {:else}
        <label class="name">
          <span class="small muted">{t('pipelines.name')}</span>
          <input type="text" value={editing.name} maxlength="80"
            oninput={(e) => editing && ((editing = { ...editing, name: e.currentTarget.value }), (dirty = true))} />
        </label>

        {#if expert}
          <div class="looks" role="group" aria-label={t('automations.canvas.look')}>
            <button type="button" class="btn" aria-pressed={look === 'list'} onclick={() => (look = 'list')}>
              <List size={16} aria-hidden="true" />{t('automations.canvas.list')}
            </button>
            <button type="button" class="btn" aria-pressed={look === 'canvas'} onclick={() => (look = 'canvas')}>
              <Network size={16} aria-hidden="true" />{t('automations.canvas.canvas')}
            </button>
          </div>
        {/if}

        {#if showCanvas}
          <div class="board">
            {#key opened}
              <AutomationCanvas graph={editing.graph} {issues} run={lastRun} bind:selected={picked} onchange={change} />
            {/key}
            <aside class="panel" aria-label={t('automations.canvas.panel')}>
              {#if pickedNode}
                <NodeCard graph={editing.graph} node={pickedNode} {issues} expert onchange={change} />
              {:else}
                <p class="muted small">{t('automations.canvas.pickNode')}</p>
              {/if}
            </aside>
          </div>
        {:else}
        <div class="flow">
          <p class="muted small">{t('automations.orderHint')}</p>
          <ol class="steps">
            {#each list as node, i (node.id)}
              <li class="step-item">
                <span class="num" aria-hidden="true">{i + 1}</span>
                <NodeCard graph={editing.graph} {node} {issues} {expert} onchange={change} />
              </li>
            {/each}
          </ol>
          <div class="add">
            <label class="sr-only" for="add-kind">{t('pipelines.mode')}</label>
            <select id="add-kind" bind:value={addKind}>
              {#each addKinds as k (k)}<option value={k}>{kindName(k)}</option>{/each}
            </select>
            <button type="button" class="btn" onclick={add} disabled={editing.graph.nodes.length >= MAX_NODES}>
              <Plus size={16} aria-hidden="true" />{t('pipelines.addStep')}
            </button>
          </div>
        </div>
        {/if}

        {#each issues.filter((x) => x.node === null && x.wire === null) as issue (issue.code)}
          <p class="note note-error small" role="alert">{t(`pipelines.issues.${issue.code}`)}</p>
        {/each}

        <div class="run-box">
          <h2>{t('pipelines.testTitle')}</h2>
          {#each inputNodes as n (n.id)}
            {@const name = nodeName(editing.graph, n)}
            {#if n.kind === 'input_audio'}
              <button type="button" class="drop" onclick={() => act(() => pickFile(n.id, AUDIO_EXTENSIONS, t('workshop.stt.audioFiles')))} disabled={!inTauri}>
                <FileAudio size={18} aria-hidden="true" />
                <span>{name}: {values[n.id]?.file ? values[n.id]!.file!.split(/[\\/]/).pop() : t('workshop.stt.pick')}</span>
              </button>
            {:else if n.kind === 'input_image'}
              <button type="button" class="drop" onclick={() => act(() => pickFile(n.id, IMAGE_EXTENSIONS, t('automations.imageFiles')))} disabled={!inTauri}>
                <ImageIcon size={18} aria-hidden="true" />
                <span>{name}: {values[n.id]?.file ? values[n.id]!.file!.split(/[\\/]/).pop() : t('automations.pickImage')}</span>
              </button>
            {:else if n.kind === 'input_number'}
              <label class="field inline">
                <span class="small muted">{name}</span>
                <input type="number" value={values[n.id]?.number ?? n.params.number ?? ''}
                  oninput={(e) => (values = { ...values, [n.id]: { number: e.currentTarget.value === '' ? null : Number(e.currentTarget.value) } })} />
              </label>
            {:else}
              <label class="field">
                <span class="small muted">{name}</span>
                <textarea rows="3" value={values[n.id]?.text ?? ''} placeholder={n.params.text || t('pipelines.inputPlaceholder')}
                  oninput={(e) => (values = { ...values, [n.id]: { text: e.currentTarget.value } })}></textarea>
              </label>
            {/if}
          {/each}
          <div class="actions">
            <button type="button" class="btn btn-primary" disabled={!canRun} onclick={() => act(run)}>
              <Play size={16} aria-hidden="true" />{t('pipelines.run')}
            </button>
            <button type="button" class="btn" disabled={!dirty || issues.some((x) => x.code === 'no_name')} onclick={() => act(save)}>
              <Save size={16} aria-hidden="true" />{t('pipelines.save')}
            </button>
            {#if editing.id}
              {#if confirmDelete}
                <button type="button" class="btn btn-danger" onclick={() => act(remove)}>{t('jobs.confirmDelete')}</button>
              {:else}
                <button type="button" class="btn danger" onclick={() => (confirmDelete = true)}><Trash2 size={16} aria-hidden="true" />{t('pipelines.delete')}</button>
              {/if}
            {/if}
          </div>
          {#if error}<p class="note note-error" role="alert">{error}</p>{/if}
          {#if note}<p class="muted small" role="status">{note}</p>{/if}
        </div>

        <div class="runs" aria-live="polite">
          {#each runs as r (r.id)}
            <AutomationRunCard run={r} />
          {/each}
        </div>
      {/if}
    </section>
  </div>
</div>

<style>
  .view {
    display: flex;
    flex-direction: column;
    gap: var(--space-4);
    max-width: 1200px;
    height: 100%;
    margin: 0 auto;
    padding: var(--space-6) var(--space-4) var(--space-10);
    overflow-y: auto;
  }

  .view.wide {
    max-width: 1680px;
  }

  .top {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    justify-content: space-between;
    gap: var(--space-3);
  }

  h1 {
    font-size: var(--text-2xl);
  }

  h2 {
    font-size: var(--text-m);
  }

  .muted {
    color: var(--text-muted);
  }

  .small {
    font-size: var(--text-s);
  }

  .layout {
    display: grid;
    grid-template-columns: minmax(220px, 280px) 1fr;
    gap: var(--space-4);
    align-items: start;
  }

  @media (max-width: 760px) {
    .layout {
      grid-template-columns: 1fr;
    }
  }

  .layout.solo {
    grid-template-columns: 1fr;
  }

  .list {
    border: 1px solid var(--border);
    border-radius: var(--radius-m);
    background: var(--surface);
  }

  .editor {
    display: grid;
    gap: var(--space-3);
    min-width: 0;
  }

  .name {
    display: grid;
    gap: var(--space-1);
  }

  .name input {
    font-size: var(--text-l);
  }

  .looks {
    display: flex;
    gap: var(--space-2);
  }

  .looks .btn[aria-pressed='true'] {
    border-color: var(--accent);
    background: var(--accent-soft);
  }

  .board {
    display: grid;
    grid-template-columns: 1fr minmax(260px, 320px);
    gap: var(--space-3);
    align-items: start;
  }

  @media (max-width: 1360px) {
    .board {
      grid-template-columns: 1fr;
    }
  }

  .panel {
    display: grid;
    gap: var(--space-2);
    max-height: 600px;
    overflow-y: auto;
  }

  .flow {
    display: grid;
    gap: var(--space-2);
  }

  .steps {
    display: grid;
    gap: var(--space-2);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .step-item {
    display: grid;
    grid-template-columns: 24px 1fr;
    gap: var(--space-2);
    align-items: start;
  }

  .field {
    display: grid;
    gap: var(--space-1);
  }

  .num {
    display: inline-grid;
    place-items: center;
    width: 24px;
    height: 24px;
    border-radius: 50%;
    background: var(--accent-soft);
    margin-top: var(--space-3);
    font-size: var(--text-xs);
    font-weight: 600;
  }

  .field.inline {
    display: inline-grid;
    justify-self: start;
  }


  textarea {
    width: 100%;
    resize: vertical;
  }

  .add {
    display: flex;
    gap: var(--space-2);
    align-items: center;
  }

  .run-box {
    display: grid;
    gap: var(--space-2);
    padding: var(--space-4);
    border: 1px dashed var(--border-strong);
    border-radius: var(--radius-l);
  }

  .drop {
    display: flex;
    gap: var(--space-2);
    align-items: center;
    justify-content: center;
    min-height: 56px;
    border: 1px dashed var(--border-strong);
    border-radius: var(--radius-m);
    background: var(--surface-2);
    color: var(--text);
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2);
  }

  .runs {
    display: grid;
    gap: var(--space-3);
  }
</style>
