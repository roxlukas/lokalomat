<script lang="ts">
  import { studioIpc } from '../ipc.studio';
  import ImageIcon from '@lucide/svelte/icons/image';
  import Download from '@lucide/svelte/icons/download';
  import FolderOpen from '@lucide/svelte/icons/folder-open';
  import Repeat from '@lucide/svelte/icons/repeat';
  import Dices from '@lucide/svelte/icons/dices';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import X from '@lucide/svelte/icons/x';
  import ChevronLeft from '@lucide/svelte/icons/chevron-left';
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import { convertFileSrc } from '@tauri-apps/api/core';
  import { save } from '@tauri-apps/plugin-dialog';
  import { t } from '../i18n/index.svelte';
  import { inTauri, ipc, type Job } from '../ipc';
  import { describeError } from '../feedback';
  import { jobs } from '../jobs.svelte';
  import { fileNameOf, jobImages, jobSeeds } from '../media';
  import JobStatus from './JobStatus.svelte';

  let { job, onReuse }: { job: Job; onReuse?: (params: Record<string, unknown>) => void } = $props();

  let images = $derived(jobImages(job));
  let seeds = $derived(jobSeeds(job));
  let count = $derived(Number(job.params['count'] ?? 1));
  let width = $derived(Number(job.params['width'] ?? 1024));
  let height = $derived(Number(job.params['height'] ?? 1024));
  let open = $state<number | null>(null);
  let dialog: HTMLElement | undefined = $state();
  let note = $state('');
  let confirmDelete = $state(false);

  const src = (path: string) => (inTauri ? convertFileSrc(path) : '');

  $effect(() => {
    if (open !== null) dialog?.focus();
  });

  function onKey(e: KeyboardEvent) {
    if (open === null) return;
    if (e.key === 'Escape') open = null;
    else if (e.key === 'ArrowRight') open = (open + 1) % images.length;
    else if (e.key === 'ArrowLeft') open = (open - 1 + images.length) % images.length;
  }

  async function saveAs(index: number) {
    note = '';
    try {
      const dest = await save({ defaultPath: fileNameOf(images[index]!), filters: [{ name: 'PNG', extensions: ['png'] }] });
      if (!dest) return;
      await studioIpc.exportImage(job.id, index, dest);
      note = t('jobs.saved');
    } catch (e) {
      note = describeError(e);
    }
  }

  function reuse(sameSeed: boolean, index = 0) {
    const params: Record<string, unknown> = { ...job.params, model_id: job.model_id, variant_id: job.variant_id };
    params['seed'] = sameSeed ? (seeds[index] ?? job.params['seed']) : null;
    if (sameSeed) params['count'] = 1;
    onReuse?.(params);
  }
</script>

{#snippet deleteButton()}
  {#if confirmDelete}
    <button type="button" class="btn small btn-danger" onclick={() => jobs.remove([job.id])}>{t('jobs.confirmDelete')}</button>
  {:else}
    <button type="button" class="btn small danger" onclick={() => (confirmDelete = true)} aria-label={t('jobs.delete')}><Trash2 size={14} aria-hidden="true" /></button>
  {/if}
{/snippet}

<article class="card" aria-label={t('jobs.imageOf')}>
  <header>
    <ImageIcon size={18} aria-hidden="true" />
    <div class="title">
      <p class="prompt">{job.params['prompt']}</p>
      <span class="muted small">{job.model_name} · {width}×{height}{#if seeds.length} · {t('jobs.seed')} {seeds[0]}{/if}</span>
    </div>
  </header>

  <JobStatus {job} onCancel={(id) => jobs.cancel(id)} />

  {#if job.status === 'done' && images.length}
    <div class="grid" class:single={images.length === 1}>
      {#each images as path, i (path)}
        <button type="button" class="thumb" onclick={() => (open = i)} aria-label={t('jobs.openImage', { n: i + 1 })}>
          <img src={src(path)} alt={String(job.params['prompt'] ?? '')} loading="lazy" style:aspect-ratio="{width} / {height}" />
        </button>
      {/each}
    </div>
    {#if job.outputs['offload']}<p class="muted small">{t('jobs.offloaded')}</p>{/if}
    <div class="actions">
      {#if onReuse}
        <button type="button" class="btn small" onclick={() => reuse(false)}><Dices size={14} aria-hidden="true" />{t('jobs.newSeed')}</button>
        <button type="button" class="btn small" onclick={() => reuse(true)}><Repeat size={14} aria-hidden="true" />{t('jobs.sameSeed')}</button>
      {/if}
      <button type="button" class="btn small" onclick={() => saveAs(0)} disabled={!inTauri}><Download size={14} aria-hidden="true" />{t('jobs.saveAs')}</button>
      <button type="button" class="btn small" onclick={() => studioIpc.revealJob(job.id).catch(() => undefined)} disabled={!inTauri}>
        <FolderOpen size={14} aria-hidden="true" />{t('jobs.reveal')}
      </button>
      {@render deleteButton()}
    </div>
    {#if note}<p class="muted small" role="status">{note}</p>{/if}
  {:else if job.status === 'done' || job.status === 'failed' || job.status === 'cancelled'}
    <div class="actions">{@render deleteButton()}</div>
  {:else}
    <div class="grid" class:single={count === 1} aria-hidden="true">
      {#each Array.from({ length: count }, (_, i) => i) as i (i)}
        <div class="placeholder" style:aspect-ratio="{width} / {height}"></div>
      {/each}
    </div>
  {/if}
</article>

{#if open !== null && images[open]}
  <div class="lightbox" role="dialog" aria-modal="true" aria-label={t('jobs.preview')} tabindex="-1" bind:this={dialog} onkeydown={onKey}>
    <img src={src(images[open]!)} alt={String(job.params['prompt'] ?? '')} />
    <div class="lb-bar">
      {#if images.length > 1}
        <button type="button" class="icon-btn" aria-label={t('jobs.previous')} onclick={() => (open = (open! - 1 + images.length) % images.length)}><ChevronLeft size={20} aria-hidden="true" /></button>
        <span>{open + 1} / {images.length}</span>
        <button type="button" class="icon-btn" aria-label={t('jobs.next')} onclick={() => (open = (open! + 1) % images.length)}><ChevronRight size={20} aria-hidden="true" /></button>
      {/if}
      <button type="button" class="btn small" onclick={() => saveAs(open!)}><Download size={14} aria-hidden="true" />{t('jobs.saveAs')}</button>
      {#if onReuse}
        <button type="button" class="btn small" onclick={() => { reuse(true, open!); open = null; }}><Repeat size={14} aria-hidden="true" />{t('jobs.sameSeed')}</button>
      {/if}
      <button type="button" class="icon-btn" aria-label={t('common.close')} onclick={() => (open = null)}><X size={20} aria-hidden="true" /></button>
    </div>
  </div>
{/if}

<style>
  .card {
    display: grid;
    gap: var(--space-3);
    padding: var(--space-4);
    border: 1px solid var(--border);
    border-radius: var(--radius-l);
    background: var(--surface);
  }

  header {
    display: flex;
    gap: var(--space-2);
    align-items: flex-start;
  }

  .title {
    display: grid;
    gap: 2px;
  }

  .prompt {
    overflow-wrap: anywhere;
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: var(--space-2);
  }

  .grid.single {
    grid-template-columns: minmax(0, 480px);
  }

  .thumb {
    padding: 0;
    border: 1px solid var(--border);
    border-radius: var(--radius-m);
    background: var(--surface-2);
    overflow: hidden;
    cursor: zoom-in;
  }

  .thumb img {
    display: block;
    width: 100%;
    height: auto;
    object-fit: cover;
  }

  .placeholder {
    border-radius: var(--radius-m);
    background: linear-gradient(100deg, var(--surface-2) 30%, var(--surface-3) 50%, var(--surface-2) 70%);
    background-size: 300% 100%;
    animation: shimmer 1.6s linear infinite;
  }

  @keyframes shimmer {
    to {
      background-position: -150% 0;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .placeholder {
      animation: none;
    }
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2);
  }

  .btn.small {
    min-height: 28px;
    padding: 0 var(--space-2);
    font-size: var(--text-s);
  }

  .small {
    font-size: var(--text-s);
  }

  .lightbox {
    position: fixed;
    inset: 0;
    z-index: 100;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--space-3);
    padding: var(--space-4);
    background: color-mix(in srgb, #000 85%, transparent);
  }

  .lightbox img {
    max-width: 100%;
    max-height: calc(100% - 64px);
    object-fit: contain;
    border-radius: var(--radius-m);
  }

  .lb-bar {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    padding: var(--space-1) var(--space-2);
    border-radius: var(--radius-pill);
    background: var(--surface);
  }
</style>
