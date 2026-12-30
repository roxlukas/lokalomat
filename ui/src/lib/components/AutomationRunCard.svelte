<script lang="ts">
  import Workflow from '@lucide/svelte/icons/workflow';
  import Square from '@lucide/svelte/icons/square';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import Copy from '@lucide/svelte/icons/copy';
  import { convertFileSrc } from '@tauri-apps/api/core';
  import { t } from '../i18n/index.svelte';
  import { inTauri } from '../ipc';
  import { describeJobError, jobs } from '../jobs.svelte';
  import { automations, runFinished } from '../automations.svelte';
  import ProgressBar from './ProgressBar.svelte';
  import { YES, NO } from '../decisions';
  import { isInput, ordered, results, type AutomationRun, type GraphNode } from '../automation';
  import { nodeName } from '../automationText';

  /** One automation run with the result of every node (editor, Workshop). */
  let { run, compact = false }: { run: AutomationRun; compact?: boolean } = $props();

  let confirmDelete = $state(false);
  let copied = $state<string | null>(null);
  let running = $derived(!runFinished(run));
  let graph = $derived(run.definition.graph);
  let names = $derived(new Map(ordered(graph).map((n) => [n.id, nodeName(graph, n)])));
  /** Compact (Workshop): only the results; full: every node in run order, inputs first. */
  let shown = $derived<GraphNode[]>(compact ? results(graph) : ordered(graph));

  /** A decide node's answer: yes/no are translated. */
  function shownText(kind: string, text: string): string {
    if (kind !== 'decide') return text;
    return text === YES ? t('decisions.yes') : text === NO ? t('decisions.no') : text;
  }

  function src(path: string): string | null {
    return inTauri ? convertFileSrc(path) : null;
  }

  function progressOf(jobId: number | null | undefined): number | null {
    if (jobId == null) return null;
    return jobs.list.find((j) => j.id === jobId)?.progress ?? null;
  }

  async function copy(text: string, id: string) {
    await navigator.clipboard.writeText(text).catch(() => undefined);
    copied = id;
    setTimeout(() => (copied = null), 1500);
  }

  function seconds(ms: number | null | undefined): string {
    return ms ? t('pipelines.seconds', { s: (ms / 1000).toFixed(ms < 10_000 ? 1 : 0) }) : '';
  }
</script>

<article class="run" aria-label={t('pipelines.runOf', { name: run.name })}>
  <header>
    <Workflow size={16} aria-hidden="true" />
    <h3>{run.name}</h3>
    <span class="badge s-{run.status}">{t(`jobs.status.${run.status}`)}</span>
    <span class="spacer"></span>
    {#if running}
      <button type="button" class="btn small" onclick={() => automations.cancel(run.id)}>
        <Square size={12} aria-hidden="true" />{t('common.cancel')}
      </button>
    {:else if !compact}
      {#if confirmDelete}
        <button type="button" class="btn small btn-danger" onclick={() => automations.removeRun(run.id)}>{t('jobs.confirmDelete')}</button>
      {:else}
        <button type="button" class="icon-btn danger" aria-label={t('pipelines.deleteRun')} title={t('pipelines.deleteRun')} onclick={() => (confirmDelete = true)}>
          <Trash2 size={14} aria-hidden="true" />
        </button>
      {/if}
    {/if}
  </header>
  <ol class="steps">
    {#each shown as node (node.id)}
      {@const s = run.nodes[node.id]}
      {#if s && isInput(node.kind)}
        {@const v = run.inputs[node.id]}
        <li class="step input muted small">
          {names.get(node.id)}: {v?.text ?? (v?.number != null ? String(v.number) : (v?.file ?? '').split(/[\/]/).pop())}
        </li>
      {:else if s}
        <li class="step">
          <div class="step-head">
            <span class="mode">{names.get(node.id)}</span>
            <span class="badge s-{s.status}">{s.skipped ? t('decisions.skipped') : t(`jobs.status.${s.status}`)}</span>
            {#if s.duration_ms}<span class="muted small">{seconds(s.duration_ms)}</span>{/if}
          </div>
          {#if s.status === 'running' || s.status === 'loading_model' || s.status === 'preparing'}
            <ProgressBar value={progressOf(s.job_id)} label={t(`jobs.status.${s.status}`)} />
          {/if}
          {#if s.status === 'failed'}
            <p class="note note-error small" title={s.error ?? ''}>{describeJobError(s.error ?? null)}</p>
          {/if}
          {#if s.output?.gate_passed === false}
            <p class="note note-info small">{t('decisions.gateClosed')}</p>
          {/if}
          {#if s.output}
            {#if s.output.type === 'audio'}
              {#each s.output.files as f (f)}
                {@const url = src(f)}
                {#if url}<audio controls preload="metadata" src={url}></audio>{/if}
              {/each}
            {:else if s.output.type === 'image'}
              <div class="images">
                {#each s.output.files as f (f)}
                  {@const url = src(f)}
                  {#if url}<img src={url} alt={s.output.text} loading="lazy" />{/if}
                {/each}
              </div>
              {#if !compact}<p class="muted small prompt">{s.output.text}</p>{/if}
            {:else}
              <div class="text">
                <p class:clamp={compact}>{shownText(node.kind, s.output.text)}</p>
                <button type="button" class="icon-btn" aria-label={t('jobs.copy')} title={copied === node.id ? t('jobs.copied') : t('jobs.copy')}
                  onclick={() => copy(s.output!.text, node.id)}>
                  <Copy size={14} aria-hidden="true" />
                </button>
              </div>
            {/if}
          {/if}
        </li>
      {/if}
    {/each}
  </ol>
</article>

<style>
  .run {
    display: grid;
    gap: var(--space-2);
    padding: var(--space-4);
    border: 1px solid var(--border);
    border-radius: var(--radius-l);
    background: var(--surface);
  }

  header {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    color: var(--text-muted);
  }

  h3 {
    color: var(--text);
    font-size: var(--text-m);
  }

  .spacer {
    flex: 1;
  }

  .muted {
    color: var(--text-muted);
  }

  .small {
    font-size: var(--text-s);
  }

  .input {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .steps {
    display: grid;
    gap: var(--space-2);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .step {
    display: grid;
    gap: var(--space-2);
    padding: var(--space-3);
    border-radius: var(--radius-m);
    background: var(--surface-2);
  }

  .step-head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2);
  }


  .mode {
    font-weight: 600;
  }

  .badge {
    padding: 1px var(--space-2);
    border-radius: var(--radius-pill);
    background: var(--surface-3);
    font-size: var(--text-xs);
  }

  .s-done {
    background: var(--ok-bg);
    color: var(--ok);
  }

  .s-failed {
    background: var(--error-bg);
    color: var(--error);
  }

  .s-running,
  .s-loading_model,
  .s-preparing {
    background: var(--busy-bg);
    color: var(--busy);
  }

  .text {
    display: flex;
    align-items: flex-start;
    gap: var(--space-2);
  }

  .text p {
    flex: 1;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .clamp {
    display: -webkit-box;
    -webkit-line-clamp: 4;
    line-clamp: 4;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .images {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2);
  }

  img {
    max-width: min(100%, 360px);
    border-radius: var(--radius-m);
  }

  audio {
    width: 100%;
    max-width: 480px;
  }

  .prompt {
    font-style: italic;
  }

  .btn.small {
    min-height: 28px;
    padding: 0 var(--space-2);
    font-size: var(--text-s);
  }
</style>
