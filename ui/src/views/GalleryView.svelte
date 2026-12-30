<script lang="ts">
  import { studioIpc } from '../lib/ipc.studio';
  import Images from '@lucide/svelte/icons/images';
  import AudioLines from '@lucide/svelte/icons/audio-lines';
  import Music from '@lucide/svelte/icons/music';
  import Search from '@lucide/svelte/icons/search';
  import Archive from '@lucide/svelte/icons/archive';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import RotateCcw from '@lucide/svelte/icons/rotate-ccw';
  import X from '@lucide/svelte/icons/x';
  import { convertFileSrc } from '@tauri-apps/api/core';
  import { save } from '@tauri-apps/plugin-dialog';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import ImageCard from '../lib/components/ImageCard.svelte';
  import TranscriptCard from '../lib/components/TranscriptCard.svelte';
  import SpeechCard from '../lib/components/SpeechCard.svelte';
  import { getLocale, t } from '../lib/i18n/index.svelte';
  import { inTauri, ipc, type Job, type JobKind } from '../lib/ipc';
  import { jobs } from '../lib/jobs.svelte';
  import { clock, jobImages } from '../lib/media';
  import { describeError } from '../lib/feedback';
  import { router } from '../lib/router.svelte';
  import { settings } from '../lib/settings.svelte';
  import { takeLibraryFocus } from '../lib/library.svelte';

  const KINDS = ['all', 'image', 'stt', 'tts', 'music'] as const;
  const PERIODS = ['all', '7', '30'] as const;

  let kind = $state<(typeof KINDS)[number]>('all');
  let period = $state<(typeof PERIODS)[number]>('all');
  let model = $state('');
  /** Opened from a Search hit (ADR 0064): its query, and that result shown. */
  const focus = takeLibraryFocus();
  let query = $state(focus?.query ?? '');
  let items = $state<Job[]>([]);
  let loading = $state(true);
  let error = $state('');
  let note = $state('');
  let selected = $state<number[]>([]);
  let current = $state<Job | null>(null);
  let meta = $state<[string, string][]>([]);
  let confirmDelete = $state(false);

  let models = $derived([...new Map(items.map((j) => [j.model_id ?? '', j.model_name])).entries()].filter(([id]) => id));

  async function load() {
    error = '';
    try {
      const since = period === 'all' ? null : Math.floor(Date.now() / 1000) - Number(period) * 86_400;
      items = await ipc.listJobs({
        kind: kind === 'all' ? null : (kind as JobKind),
        query: query.trim() || null,
        model_id: model || null,
        done_only: true,
        media_only: true,
        since,
        limit: 500,
      });
      if (focus && !current) current = items.find((j) => j.id === focus.id) ?? null;
      selected = selected.filter((id) => items.some((j) => j.id === id));
      if (current && !items.some((j) => j.id === current!.id)) current = null;
    } catch (e) {
      error = describeError(e);
    } finally {
      loading = false;
    }
  }

  // Reload when filters change (search is debounced) and when jobs finish.
  $effect(() => {
    void kind;
    void period;
    void model;
    const q = query;
    void jobs.list.filter((j) => j.status === 'done').length;
    const timer = setTimeout(() => void load(), q ? 250 : 0);
    return () => clearTimeout(timer);
  });

  $effect(() => {
    const job = current;
    meta = [];
    if (job?.kind === 'image' && inTauri && settings.value.expert) {
      void studioIpc.imageMetadata(job.id, 0).then((m) => (meta = m)).catch(() => undefined);
    }
  });

  function toggle(id: number) {
    selected = selected.includes(id) ? selected.filter((x) => x !== id) : [...selected, id];
  }

  function replay(job: Job) {
    const text = job.kind === 'tts' || job.kind === 'music' ? { text: job.text } : {};
    jobs.replay = { kind: job.kind, params: { ...job.params, ...text, model_id: job.model_id, variant_id: job.variant_id } };
    router.go('workshop');
  }

  async function exportZip() {
    note = '';
    try {
      const dest = await save({ defaultPath: 'lokalomat-wyniki.zip', filters: [{ name: 'ZIP', extensions: ['zip'] }] });
      if (!dest) return;
      const n = await studioIpc.exportJobs(selected, dest);
      note = t('gallery.exported', { count: n });
    } catch (e) {
      note = describeError(e);
    }
  }

  async function removeSelected() {
    try {
      await jobs.remove(selected);
      selected = [];
      confirmDelete = false;
      await load();
    } catch (e) {
      error = describeError(e);
    }
  }

  function when(secs: number): string {
    return new Date(secs * 1000).toLocaleString(getLocale(), { dateStyle: 'medium', timeStyle: 'short' });
  }
</script>

<div class="view">
  <div class="top">
    <h1>{t('views.gallery.title')}</h1>
    <div class="filters">
      <div class="chip-group" role="radiogroup" aria-label={t('gallery.kind')}>
        {#each KINDS as k (k)}
          <button type="button" role="radio" aria-checked={kind === k} class="chip" class:active={kind === k} onclick={() => (kind = k)}>{t(`gallery.kinds.${k}`)}</button>
        {/each}
      </div>
      <label class="select">
        <span class="sr-only">{t('gallery.period')}</span>
        <select bind:value={period}>
          {#each PERIODS as p (p)}<option value={p}>{t(`gallery.periods.${p}`)}</option>{/each}
        </select>
      </label>
      {#if models.length > 1}
        <label class="select">
          <span class="sr-only">{t('gallery.model')}</span>
          <select bind:value={model}>
            <option value="">{t('gallery.allModels')}</option>
            {#each models as [id, name] (id)}<option value={id}>{name}</option>{/each}
          </select>
        </label>
      {/if}
      <label class="search">
        <Search size={14} aria-hidden="true" />
        <span class="sr-only">{t('gallery.search')}</span>
        <input type="search" bind:value={query} placeholder={t('gallery.search')} />
      </label>
    </div>
    {#if selected.length}
      <div class="bulk" role="toolbar" aria-label={t('gallery.selection')}>
        <span>{t('gallery.selected', { count: selected.length })}</span>
        <button type="button" class="btn small" onclick={exportZip} disabled={!inTauri}><Archive size={14} aria-hidden="true" />{t('gallery.exportZip')}</button>
        {#if confirmDelete}
          <button type="button" class="btn small btn-danger" onclick={removeSelected}>{t('gallery.confirmDelete', { count: selected.length })}</button>
          <button type="button" class="btn small" onclick={() => (confirmDelete = false)}>{t('common.cancel')}</button>
        {:else}
          <button type="button" class="btn small danger" onclick={() => (confirmDelete = true)}><Trash2 size={14} aria-hidden="true" />{t('jobs.delete')}</button>
        {/if}
        <button type="button" class="btn small" onclick={() => (selected = [])}>{t('gallery.clearSelection')}</button>
      </div>
    {/if}
    {#if error}<p class="note note-error" role="alert">{error}</p>{/if}
    {#if note}<p class="muted small" role="status">{note}</p>{/if}
  </div>

  <div class="body" class:with-details={current}>
    {#if !loading && items.length === 0}
      <EmptyState icon={Images} title={t('gallery.emptyTitle')} body={t('gallery.emptyBody')} />
    {:else}
      <ul class="grid" aria-label={t('views.gallery.title')}>
        {#each items as job (job.id)}
          {@const images = jobImages(job)}
          <li class="tile" class:active={current?.id === job.id}>
            <input type="checkbox" class="pick" checked={selected.includes(job.id)} onchange={() => toggle(job.id)}
              aria-label={t('gallery.select')} />
            <button type="button" class="open" onclick={() => (current = job)}>
              {#if job.kind === 'image' && images[0] && inTauri}
                <img src={convertFileSrc(images[0])} alt={job.text} loading="lazy" />
                {#if images.length > 1}<span class="count">+{images.length - 1}</span>{/if}
              {:else}
                <span class="audio">
                  {#if job.kind === 'music'}<Music size={22} aria-hidden="true" />{:else}<AudioLines size={22} aria-hidden="true" />{/if}
                  <span class="excerpt">{(job.kind === 'music' && String(job.params['caption'] ?? '')) || job.text || String(job.inputs['file_name'] ?? '')}</span>
                </span>
              {/if}
              <span class="caption">
                <span>{t(`gallery.kinds.${job.kind}`)}{#if job.kind === 'stt' && job.outputs['audio_duration_ms']} · {clock(Number(job.outputs['audio_duration_ms']))}{/if}{#if (job.kind === 'tts' || job.kind === 'music') && job.outputs['duration_ms']} · {clock(Number(job.outputs['duration_ms']))}{/if}</span>
                <span class="muted">{when(job.created_at)}</span>
              </span>
            </button>
          </li>
        {/each}
      </ul>
    {/if}

    {#if current}
      <aside class="details" aria-label={t('gallery.details')}>
        <div class="details-head">
          <h2>{t('gallery.details')}</h2>
          <button type="button" class="icon-btn" aria-label={t('common.close')} onclick={() => (current = null)}><X size={16} aria-hidden="true" /></button>
        </div>
        {#key current.id}
          {#if current.kind === 'image'}<ImageCard job={current} />{:else if current.kind === 'tts' || current.kind === 'music'}<SpeechCard job={current} />{:else}<TranscriptCard job={current} />{/if}
        {/key}
        <dl class="facts">
          <div><dt>{t('gallery.facts.model')}</dt><dd>{current.model_name}</dd></div>
          <div><dt>{t('gallery.facts.created')}</dt><dd>{when(current.created_at)}</dd></div>
          {#if current.duration_ms}<div><dt>{t('gallery.facts.took')}</dt><dd>{clock(current.duration_ms)}</dd></div>{/if}
          {#if current.kind === 'tts'}
            <div><dt>{t('gallery.facts.voice')}</dt><dd>{(current.params['voice_name'] as string | null) || t('jobs.modelVoice')}</dd></div>
            {#if settings.value.expert}
              <div><dt>{t('gallery.facts.engine')}</dt><dd>{current.engine} · {current.outputs['device']}</dd></div>
            {/if}
          {/if}
          {#if current.kind === 'music' && settings.value.expert}
            <div><dt>{t('gallery.facts.engine')}</dt><dd>{current.engine} · {current.outputs['device']}</dd></div>
          {/if}
          {#if current.kind === 'image'}
            <div><dt>{t('gallery.facts.size')}</dt><dd>{current.params['width']}×{current.params['height']}</dd></div>
            <div><dt>{t('jobs.seed')}</dt><dd>{(current.outputs['seeds'] as number[] | undefined)?.join(', ') ?? current.params['seed']}</dd></div>
            {#if settings.value.expert}
              <div><dt>{t('workshop.image.steps')}</dt><dd>{current.params['steps']}</dd></div>
              <div><dt>{t('workshop.image.cfg')}</dt><dd>{current.params['cfg_scale']}</dd></div>
              <div><dt>{t('gallery.facts.engine')}</dt><dd>{current.engine}</dd></div>
            {/if}
          {/if}
        </dl>
        {#if meta.length}
          <details class="meta">
            <summary>{t('gallery.fileMetadata')}</summary>
            <dl>
              {#each meta as [k, v], i (i)}<div><dt>{k}</dt><dd>{v}</dd></div>{/each}
            </dl>
          </details>
        {/if}
        <button type="button" class="btn" onclick={() => replay(current!)}><RotateCcw size={16} aria-hidden="true" />{t('gallery.replay')}</button>
      </aside>
    {/if}
  </div>
</div>

<style>
  .view {
    display: flex;
    flex-direction: column;
    height: 100%;
    overflow: hidden;
  }

  .top {
    display: grid;
    gap: var(--space-3);
    padding: var(--space-5) var(--space-4) var(--space-3);
    border-bottom: 1px solid var(--border);
  }

  .filters,
  .bulk {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2);
  }

  .bulk {
    font-size: var(--text-s);
  }

  .chip-group {
    display: inline-flex;
    gap: 2px;
    padding: 2px;
    border: 1px solid var(--border);
    border-radius: var(--radius-pill);
  }

  .chip {
    padding: 2px var(--space-3);
    border: 1px solid transparent;
    border-radius: var(--radius-pill);
    background: transparent;
    color: var(--text-muted);
    font-size: var(--text-s);
  }

  .chip.active {
    background: var(--surface-2);
    border-color: var(--border-strong);
    color: var(--text);
  }

  select,
  .search {
    min-height: 30px;
    padding: 0 var(--space-2);
    border: 1px solid var(--border);
    border-radius: var(--radius-pill);
    background: var(--bg);
    font-size: var(--text-s);
  }

  .search {
    display: inline-flex;
    align-items: center;
    gap: var(--space-1);
    flex: 1;
    min-width: 160px;
    max-width: 320px;
    color: var(--text-muted);
  }

  .search input {
    flex: 1;
    border: 0;
    background: none;
    outline: none;
    box-shadow: none;
    min-height: 0;
    padding: 0;
  }

  .body {
    display: grid;
    flex: 1;
    min-height: 0;
  }

  .body.with-details {
    grid-template-columns: minmax(0, 1fr) minmax(320px, 420px);
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(180px, 1fr));
    align-content: start;
    gap: var(--space-3);
    margin: 0;
    padding: var(--space-4);
    overflow-y: auto;
    list-style: none;
  }

  .tile {
    position: relative;
  }

  .pick {
    position: absolute;
    top: var(--space-2);
    left: var(--space-2);
    z-index: 1;
  }

  .open {
    display: grid;
    width: 100%;
    padding: 0;
    border: 1px solid var(--border);
    border-radius: var(--radius-m);
    background: var(--surface);
    overflow: hidden;
    text-align: left;
  }

  .tile.active .open,
  .open:hover {
    border-color: var(--accent);
  }

  .open img,
  .audio {
    width: 100%;
    aspect-ratio: 1;
    object-fit: cover;
    background: var(--surface-2);
  }

  .audio {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    padding: var(--space-3);
    color: var(--text-muted);
  }

  .excerpt {
    display: -webkit-box;
    overflow: hidden;
    color: var(--text);
    font-size: var(--text-s);
    -webkit-line-clamp: 6;
    line-clamp: 6;
    -webkit-box-orient: vertical;
  }

  .count {
    position: absolute;
    top: var(--space-2);
    right: var(--space-2);
    padding: 0 6px;
    border-radius: var(--radius-pill);
    background: var(--surface);
    font-size: var(--text-xs);
  }

  .caption {
    display: flex;
    justify-content: space-between;
    gap: var(--space-2);
    padding: var(--space-2);
    font-size: var(--text-xs);
  }

  .details {
    display: grid;
    align-content: start;
    gap: var(--space-3);
    padding: var(--space-4);
    border-left: 1px solid var(--border);
    overflow-y: auto;
  }

  .details-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  .facts,
  .meta dl {
    display: grid;
    gap: var(--space-1);
    margin: 0;
    font-size: var(--text-s);
  }

  .facts div,
  .meta div {
    display: grid;
    grid-template-columns: 9em 1fr;
    gap: var(--space-2);
  }

  dt {
    color: var(--text-muted);
  }

  dd {
    margin: 0;
    overflow-wrap: anywhere;
  }

  .meta summary {
    cursor: pointer;
    font-size: var(--text-s);
  }

  .btn.small {
    min-height: 28px;
    padding: 0 var(--space-2);
    font-size: var(--text-s);
  }

  @media (max-width: 900px) {
    .body.with-details {
      grid-template-columns: 1fr;
      overflow-y: auto;
    }

    .details {
      border-left: 0;
      border-top: 1px solid var(--border);
    }
  }
</style>
