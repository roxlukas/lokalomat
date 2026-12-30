<script lang="ts">
  import { studioIpc } from '../lib/ipc.studio';
  import AudioLines from '@lucide/svelte/icons/audio-lines';
  import Plus from '@lucide/svelte/icons/plus';
  import Upload from '@lucide/svelte/icons/upload';
  import Download from '@lucide/svelte/icons/download';
  import Pencil from '@lucide/svelte/icons/pencil';
  import Copy from '@lucide/svelte/icons/copy';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import Play from '@lucide/svelte/icons/play';
  import Pause from '@lucide/svelte/icons/pause';
  import Wand from '@lucide/svelte/icons/wand-sparkles';
  import { convertFileSrc } from '@tauri-apps/api/core';
  import { open as openDialog, save } from '@tauri-apps/plugin-dialog';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import VoiceEditor from '../lib/components/VoiceEditor.svelte';
  import { getLocale, t } from '../lib/i18n/index.svelte';
  import { inTauri, ipc, type Voice } from '../lib/ipc';
  import { describeError } from '../lib/feedback';
  import { clock, modelOptions } from '../lib/media';
  import { models } from '../lib/stores.svelte';
  import { router } from '../lib/router.svelte';
  import { jobs } from '../lib/jobs.svelte';
  import { voices } from '../lib/voices.svelte';

  let editorOpen = $state(false);
  let editing = $state<Voice | null>(null);
  let error = $state('');
  let note = $state('');
  let confirmDelete = $state<number | null>(null);
  let importPath = $state<string | null>(null);
  let importConsent = $state(false);
  let playingId = $state<number | null>(null);
  let player: HTMLAudioElement | undefined = $state();

  let cloningModels = $derived(modelOptions(models.list, 'tts').filter((o) => o.cloning));

  $effect(() => {
    if (!voices.loaded) void voices.load();
  });

  async function act(fn: () => Promise<unknown>) {
    error = '';
    note = '';
    try {
      await fn();
    } catch (e) {
      error = describeError(e);
    }
  }

  function create() {
    editing = null;
    editorOpen = true;
  }

  function edit(v: Voice) {
    editing = v;
    editorOpen = true;
  }

  function play(v: Voice) {
    if (!player) return;
    if (playingId === v.id) {
      player.pause();
      playingId = null;
      return;
    }
    player.src = convertFileSrc(v.sample_path);
    playingId = v.id;
    void player.play().catch(() => (playingId = null));
  }

  function useInWorkshop(v: Voice) {
    jobs.replay = { kind: 'tts', params: { voice_id: v.id, language: v.language } };
    router.go('workshop');
  }

  async function exportVoice(v: Voice) {
    const dest = await save({
      defaultPath: `${v.name.replace(/[\\/:*?"<>|]/g, '_')}.lokalsi-voice.zip`,
      filters: [{ name: 'ZIP', extensions: ['zip'] }],
    });
    if (!dest) return;
    await studioIpc.exportVoice(v.id, dest);
    note = t('voices.exported');
  }

  async function pickImport() {
    const path = await openDialog({ multiple: false, directory: false, filters: [{ name: 'ZIP', extensions: ['zip'] }] }).catch(
      () => null,
    );
    if (typeof path === 'string') {
      importPath = path;
      importConsent = false;
    }
  }

  async function confirmImport() {
    if (!importPath || !importConsent) return;
    const path = importPath;
    importPath = null;
    await voices.import(path, t('voices.consent'));
    note = t('voices.imported');
  }

  function when(secs: number): string {
    return new Date(secs * 1000).toLocaleDateString(getLocale(), { dateStyle: 'medium' });
  }
</script>

<div class="view">
  <div class="top">
    <div class="heading">
      <h1>{t('views.voices.title')}</h1>
      <p class="muted">{t('views.voices.body')}</p>
    </div>
    <div class="actions">
      <button type="button" class="btn btn-primary" onclick={create} disabled={!inTauri}><Plus size={16} aria-hidden="true" />{t('voices.new')}</button>
      <button type="button" class="btn" onclick={() => act(pickImport)} disabled={!inTauri}><Upload size={16} aria-hidden="true" />{t('voices.import')}</button>
    </div>
  </div>

  {#if cloningModels.length === 0}
    <p class="note note-warn setup">
      {t('voices.needModel')}
      <button type="button" class="link" onclick={() => router.go('models')}>{t('chat.goModels')}</button>
    </p>
  {/if}
  {#if importPath}
    <div class="note note-warn import" role="group" aria-label={t('voices.import')}>
      <label class="consent">
        <input type="checkbox" bind:checked={importConsent} />
        <span><strong>{t('voices.consent')}</strong><br /><span class="small">{t('voices.importConsent')}</span></span>
      </label>
      <div class="actions">
        <button type="button" class="btn small" onclick={() => (importPath = null)}>{t('common.cancel')}</button>
        <button type="button" class="btn btn-primary small" disabled={!importConsent} onclick={() => act(confirmImport)}>{t('voices.import')}</button>
      </div>
    </div>
  {/if}
  {#if error}<p class="note note-error" role="alert">{error}</p>{/if}
  {#if note}<p class="muted small" role="status">{note}</p>{/if}

  {#if voices.loaded && voices.list.length === 0}
    <EmptyState icon={AudioLines} title={t('voices.emptyTitle')} body={t('voices.emptyBody')} />
  {:else}
    <ul class="grid" aria-label={t('views.voices.title')}>
      {#each voices.list as v (v.id)}
        <li class="card">
          <header>
            <button type="button" class="icon-btn play" onclick={() => play(v)} disabled={!v.sample_exists || !inTauri}
              aria-label={playingId === v.id ? t('voices.pause') : t('voices.listen', { name: v.name })}>
              {#if playingId === v.id}<Pause size={18} aria-hidden="true" />{:else}<Play size={18} aria-hidden="true" />{/if}
            </button>
            <div class="title">
              <h2>{v.name}</h2>
              <span class="muted small">
                {t(`workshop.tts.languages.${v.language}`)} · {clock(v.sample_ms)}
                {#if v.quality?.level} · <span class="q q-{v.quality.level}">{t(`voices.quality.${v.quality.level}`)}</span>{/if}
              </span>
            </div>
          </header>
          {#if !v.sample_exists}<p class="note note-error small">{t('voices.sampleMissing')}</p>{/if}
          <p class="muted small" title={v.consent_text}>{t('voices.consentGiven', { date: when(v.consent_at) })}</p>
          <div class="actions">
            <button type="button" class="btn small btn-primary" onclick={() => useInWorkshop(v)} disabled={!v.sample_exists}>
              <Wand size={14} aria-hidden="true" />{t('voices.use')}
            </button>
            <button type="button" class="btn small" onclick={() => edit(v)} disabled={!v.sample_exists}><Pencil size={14} aria-hidden="true" />{t('voices.edit')}</button>
            <button type="button" class="btn small" onclick={() => act(() => voices.duplicate(v.id, t('voices.copySuffix')))}
              aria-label={t('voices.duplicate')} title={t('voices.duplicate')}><Copy size={14} aria-hidden="true" /></button>
            <button type="button" class="btn small" onclick={() => act(() => exportVoice(v))} aria-label={t('voices.export')} title={t('voices.export')}>
              <Download size={14} aria-hidden="true" />
            </button>
            {#if confirmDelete === v.id}
              <button type="button" class="btn small btn-danger" onclick={() => act(async () => { await voices.remove(v.id); confirmDelete = null; })}>{t('jobs.confirmDelete')}</button>
            {:else}
              <button type="button" class="btn small danger" onclick={() => (confirmDelete = v.id)} aria-label={t('jobs.delete')} title={t('jobs.delete')}>
                <Trash2 size={14} aria-hidden="true" />
              </button>
            {/if}
          </div>
        </li>
      {/each}
    </ul>
  {/if}
</div>

<audio bind:this={player} onended={() => (playingId = null)} hidden></audio>
<VoiceEditor bind:open={editorOpen} voice={editing} />

<style>
  .view {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    max-width: 1100px;
    height: 100%;
    margin: 0 auto;
    padding: var(--space-6) var(--space-4) var(--space-10);
    overflow-y: auto;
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

  .muted {
    color: var(--text-muted);
  }

  .small {
    font-size: var(--text-s);
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2);
  }

  .setup {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2);
    align-items: center;
  }

  .import {
    display: grid;
    gap: var(--space-2);
  }

  .consent {
    display: flex;
    gap: var(--space-2);
    align-items: flex-start;
  }

  .consent input {
    margin-top: 3px;
  }

  .link {
    padding: 0;
    border: 0;
    background: none;
    color: var(--focus);
    text-decoration: underline;
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(280px, 1fr));
    gap: var(--space-3);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .card {
    display: grid;
    align-content: start;
    gap: var(--space-2);
    padding: var(--space-4);
    border: 1px solid var(--border);
    border-radius: var(--radius-l);
    background: var(--surface);
  }

  header {
    display: flex;
    align-items: center;
    gap: var(--space-3);
  }

  .title {
    display: grid;
    min-width: 0;
  }

  h2 {
    font-size: var(--text-m);
    overflow-wrap: anywhere;
  }

  .play {
    flex: none;
    width: 40px;
    height: 40px;
    border-radius: 50%;
    background: var(--accent-soft);
  }

  .q-good {
    color: var(--ok);
  }

  .q-fair {
    color: var(--warn);
  }

  .q-poor {
    color: var(--error);
  }

  .btn.small {
    min-height: 28px;
    padding: 0 var(--space-2);
    font-size: var(--text-s);
  }
</style>
