<script lang="ts">
  import { studioIpc } from '../ipc.studio';
  import AudioLines from '@lucide/svelte/icons/audio-lines';
  import Music from '@lucide/svelte/icons/music';
  import Download from '@lucide/svelte/icons/download';
  import FolderOpen from '@lucide/svelte/icons/folder-open';
  import RotateCcw from '@lucide/svelte/icons/rotate-ccw';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import { convertFileSrc } from '@tauri-apps/api/core';
  import { save } from '@tauri-apps/plugin-dialog';
  import { t } from '../i18n/index.svelte';
  import { inTauri, ipc, type Job } from '../ipc';
  import { describeError } from '../feedback';
  import { jobs } from '../jobs.svelte';
  import { clock, jobAudio } from '../media';
  import { peaksOf } from '../voices.svelte';
  import JobStatus from './JobStatus.svelte';
  import Waveform from './Waveform.svelte';

  /** A speech or song result (Workshop Głos and Muzyka modes, Gallery). */
  let { job, onReuse }: { job: Job; onReuse?: (params: Record<string, unknown>) => void } = $props();

  let audio: HTMLAudioElement | undefined = $state();
  let nowMs = $state(0);
  let peaks = $state<number[]>([]);
  let note = $state('');
  let confirmDelete = $state(false);
  let expanded = $state(false);

  let wav = $derived(jobAudio(job));
  let src = $derived(wav && inTauri ? convertFileSrc(wav) : null);
  let durationMs = $derived(Number(job.outputs['duration_ms'] ?? 0));
  let voiceName = $derived((job.outputs['voice_name'] ?? job.params['voice_name']) as string | null);
  let language = $derived(String(job.params['language'] ?? ''));
  let song = $derived(job.kind === 'music');
  let caption = $derived(String(job.params['caption'] ?? ''));
  let longText = $derived(job.text.length > 220);

  $effect(() => {
    const url = src;
    if (!url || job.status !== 'done') return;
    let alive = true;
    peaksOf(url, 300)
      .then((p) => alive && (peaks = p))
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  });

  function seek(ms: number) {
    if (!audio) return;
    audio.currentTime = ms / 1000;
    void audio.play().catch(() => undefined);
  }

  async function exportAs(format: 'wav' | 'mp3') {
    note = '';
    try {
      const dest = await save({
        defaultPath: `${song ? t('jobs.songFile') : t('jobs.speechFile')}-${job.id}.${format}`,
        filters: [{ name: format.toUpperCase(), extensions: [format] }],
      });
      if (!dest) return;
      await studioIpc.exportAudio(job.id, format, dest);
      note = t('jobs.saved');
    } catch (e) {
      note = describeError(e);
    }
  }

  function reuse() {
    const params = { ...job.params, text: job.text, model_id: job.model_id, variant_id: job.variant_id };
    if (onReuse) onReuse(params);
    else jobs.replay = { kind: song ? 'music' : 'tts', params };
  }
</script>

{#snippet deleteButton()}
  {#if confirmDelete}
    <button type="button" class="btn small btn-danger" onclick={() => jobs.remove([job.id])}>{t('jobs.confirmDelete')}</button>
  {:else}
    <button type="button" class="btn small danger" onclick={() => (confirmDelete = true)} aria-label={t('jobs.delete')}><Trash2 size={14} aria-hidden="true" /></button>
  {/if}
{/snippet}

<article class="card" aria-label={song ? t('jobs.songOf') : t('jobs.speechOf')}>
  <header>
    {#if song}<Music size={18} aria-hidden="true" />{:else}<AudioLines size={18} aria-hidden="true" />{/if}
    <div class="title">
      <h3>{song ? caption || t('jobs.song') : voiceName || t('jobs.modelVoice')}</h3>
      <span class="muted small">
        {job.model_name}{#if durationMs} · {clock(durationMs)}{/if}{#if language && !(song && job.params['instrumental'])} · {language.toUpperCase()}{/if}{#if song && job.params['instrumental']} · {t('jobs.instrumental')}{/if}
      </span>
    </div>
  </header>

  {#if job.text}<p class="text" class:clamped={longText && !expanded}>{job.text}</p>{/if}
  {#if longText}
    <button type="button" class="link small" onclick={() => (expanded = !expanded)}>{expanded ? t('jobs.less') : t('jobs.more')}</button>
  {/if}

  <JobStatus {job} onCancel={(id) => jobs.cancel(id)} />

  {#if job.status === 'done'}
    {#if peaks.length}
      <Waveform {peaks} {durationMs} position={nowMs} onSeek={seek} label={t('jobs.waveform')} />
    {/if}
    {#if src}
      <audio bind:this={audio} {src} controls preload="metadata" ontimeupdate={() => (nowMs = (audio?.currentTime ?? 0) * 1000)}></audio>
    {/if}
    <div class="actions">
      <button type="button" class="btn small" onclick={() => exportAs('wav')} disabled={!inTauri}><Download size={14} aria-hidden="true" />WAV</button>
      {#if jobAudio(job, 'mp3')}
        <button type="button" class="btn small" onclick={() => exportAs('mp3')} disabled={!inTauri}><Download size={14} aria-hidden="true" />MP3</button>
      {/if}
      <button type="button" class="btn small" onclick={reuse}><RotateCcw size={14} aria-hidden="true" />{song ? t('jobs.reuseSong') : t('jobs.reuseText')}</button>
      <button type="button" class="btn small" onclick={() => studioIpc.revealJob(job.id).catch(() => undefined)} disabled={!inTauri}>
        <FolderOpen size={14} aria-hidden="true" />{t('jobs.reveal')}
      </button>
      {@render deleteButton()}
    </div>
    {#if note}<p class="muted small" role="status">{note}</p>{/if}
  {:else if job.status === 'failed' || job.status === 'cancelled'}
    <div class="actions">{@render deleteButton()}</div>
  {:else if job.status === 'preparing'}
    <p class="muted small">{t('jobs.ttsPreparing')}</p>
  {:else if job.status === 'loading_model'}
    <p class="muted small">{song ? t('jobs.musicLoading') : t('jobs.ttsLoading')}</p>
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

  .text {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .text.clamped {
    display: -webkit-box;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .link {
    justify-self: start;
    padding: 0;
    border: 0;
    background: none;
    color: var(--focus);
    text-decoration: underline;
  }

  audio {
    width: 100%;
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
