<script lang="ts">
  import { studioIpc } from '../ipc.studio';
  import AudioLines from '@lucide/svelte/icons/audio-lines';
  import Copy from '@lucide/svelte/icons/copy';
  import Download from '@lucide/svelte/icons/download';
  import FolderOpen from '@lucide/svelte/icons/folder-open';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import { convertFileSrc } from '@tauri-apps/api/core';
  import { save } from '@tauri-apps/plugin-dialog';
  import { t } from '../i18n/index.svelte';
  import { inTauri, ipc, type Job } from '../ipc';
  import { describeError } from '../feedback';
  import { jobs } from '../jobs.svelte';
  import { clock, jobSegments, segmentAt, transcriptText } from '../media';
  import JobStatus from './JobStatus.svelte';

  let { job }: { job: Job } = $props();

  const FORMATS = ['srt', 'vtt', 'txt', 'json'] as const;

  let audio: HTMLAudioElement | undefined = $state();
  let list: HTMLElement | undefined = $state();
  let nowMs = $state(0);
  let note = $state('');
  let confirmDelete = $state(false);

  let segments = $derived(jobSegments(job));
  let current = $derived(segmentAt(segments, nowMs));
  let audioPath = $derived(typeof job.outputs['audio'] === 'string' ? (job.outputs['audio'] as string) : null);
  let src = $derived(audioPath && inTauri ? convertFileSrc(audioPath) : null);
  let fileName = $derived(String(job.inputs['file_name'] ?? ''));
  let durationMs = $derived(Number(job.outputs['audio_duration_ms'] ?? 0));
  let language = $derived(String(job.outputs['language'] ?? job.params['language'] ?? ''));

  // Keep the spoken line in view while playing.
  $effect(() => {
    if (current < 0 || !list) return;
    const el = list.querySelector<HTMLElement>(`[data-i="${current}"]`);
    if (!el) return;
    const top = el.offsetTop - list.offsetTop;
    if (top < list.scrollTop || top > list.scrollTop + list.clientHeight - el.clientHeight) {
      list.scrollTo({ top: top - list.clientHeight / 3, behavior: 'smooth' });
    }
  });

  function seek(ms: number) {
    if (!audio) return;
    audio.currentTime = ms / 1000;
    void audio.play().catch(() => undefined);
  }

  async function exportAs(format: (typeof FORMATS)[number]) {
    note = '';
    const base = fileName.replace(/\.[^.]+$/, '') || `transcript-${job.id}`;
    try {
      const dest = await save({ defaultPath: `${base}.${format}`, filters: [{ name: format.toUpperCase(), extensions: [format] }] });
      if (!dest) return;
      await studioIpc.exportTranscript(job.id, format, dest);
      note = t('jobs.saved');
    } catch (e) {
      note = describeError(e);
    }
  }

  async function copyText() {
    await navigator.clipboard.writeText(transcriptText(segments)).catch(() => undefined);
    note = t('jobs.copied');
  }
</script>

{#snippet deleteButton()}
  {#if confirmDelete}
    <button type="button" class="btn small btn-danger" onclick={() => jobs.remove([job.id])}>{t('jobs.confirmDelete')}</button>
  {:else}
    <button type="button" class="btn small danger" onclick={() => (confirmDelete = true)} aria-label={t('jobs.delete')}><Trash2 size={14} aria-hidden="true" /></button>
  {/if}
{/snippet}

<article class="card" aria-label={t('jobs.transcriptOf', { name: fileName })}>
  <header>
    <AudioLines size={18} aria-hidden="true" />
    <div class="title">
      <h3>{fileName || t('workshop.modes.stt')}</h3>
      <span class="muted small">
        {job.model_name}{#if durationMs} · {clock(durationMs)}{/if}{#if language && language !== 'auto'} · {language.toUpperCase()}{/if}
      </span>
    </div>
  </header>

  <JobStatus {job} onCancel={(id) => jobs.cancel(id)} />

  {#if job.status === 'done'}
    {#if src}
      <audio bind:this={audio} {src} controls preload="metadata" ontimeupdate={() => (nowMs = (audio?.currentTime ?? 0) * 1000)}></audio>
    {/if}
    {#if segments.length === 0}
      <p class="muted">{t('jobs.noSpeech')}</p>
    {:else}
      <ol class="segments" bind:this={list} aria-label={t('jobs.transcript')}>
        {#each segments as s, i (i)}
          <li data-i={i} class:current={i === current}>
            <button type="button" class="seg" onclick={() => seek(s.start_ms)} title={t('jobs.playFrom', { time: clock(s.start_ms) })}>
              <span class="time">{clock(s.start_ms)}</span>
              <span class="text">{s.text}</span>
            </button>
          </li>
        {/each}
      </ol>
    {/if}
    <div class="actions">
      {#each FORMATS as f (f)}
        <button type="button" class="btn small" onclick={() => exportAs(f)} disabled={!inTauri}>
          <Download size={14} aria-hidden="true" />{f.toUpperCase()}
        </button>
      {/each}
      <button type="button" class="btn small" onclick={copyText}><Copy size={14} aria-hidden="true" />{t('jobs.copy')}</button>
      <button type="button" class="btn small" onclick={() => studioIpc.revealJob(job.id).catch(() => undefined)} disabled={!inTauri}>
        <FolderOpen size={14} aria-hidden="true" />{t('jobs.reveal')}
      </button>
      {@render deleteButton()}
    </div>
    {#if note}<p class="muted small" role="status">{note}</p>{/if}
  {:else if job.status === 'failed' || job.status === 'cancelled'}
    <div class="actions">{@render deleteButton()}</div>
  {:else}
    <p class="muted small">{t('jobs.sttHint')}</p>
  {/if}
</article>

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
    align-items: center;
  }

  h3 {
    font-size: var(--text-m);
    overflow-wrap: anywhere;
  }

  .title {
    display: grid;
  }

  audio {
    width: 100%;
  }

  .segments {
    max-height: 320px;
    margin: 0;
    padding: 0;
    overflow-y: auto;
    list-style: none;
  }

  .seg {
    display: grid;
    grid-template-columns: 4.5em 1fr;
    gap: var(--space-2);
    width: 100%;
    padding: var(--space-1) var(--space-2);
    border: 0;
    border-radius: var(--radius-s);
    background: none;
    color: var(--text);
    text-align: left;
  }

  .seg:hover {
    background: var(--surface-2);
  }

  li.current .seg {
    background: var(--accent-soft);
  }

  .time {
    color: var(--text-faint);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    line-height: 1.9;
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
</style>
