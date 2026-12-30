<script lang="ts">
  import { studioIpc } from '../ipc.studio';
  import Mic from '@lucide/svelte/icons/mic';
  import Square from '@lucide/svelte/icons/square';
  import FileAudio from '@lucide/svelte/icons/file-audio';
  import Play from '@lucide/svelte/icons/play';
  import Pause from '@lucide/svelte/icons/pause';
  import X from '@lucide/svelte/icons/x';
  import { convertFileSrc } from '@tauri-apps/api/core';
  import { open as openDialog } from '@tauri-apps/plugin-dialog';
  import { t } from '../i18n/index.svelte';
  import { inTauri, ipc, type SampleInfo, type SampleQuality, type Voice } from '../ipc';
  import { describeError } from '../feedback';
  import { AUDIO_EXTENSIONS, clock } from '../media';
  import { qualityAdvice, Recorder, voices } from '../voices.svelte';
  import { TTS_LANGUAGES } from '../tts';
  import Waveform from './Waveform.svelte';

  /** Creates a voice (record or upload, trim, consent) or edits one (`voice`). */
  let { open = $bindable(false), voice = null }: { open?: boolean; voice?: Voice | null } = $props();

  const MAX_RECORDING_S = 60;

  let dialog: HTMLDialogElement | undefined = $state();
  let player: HTMLAudioElement | undefined = $state();
  let sample = $state<SampleInfo | null>(null);
  let quality = $state<SampleQuality | null>(null);
  let start = $state(0);
  let end = $state(0);
  let name = $state('');
  let language = $state('pl');
  let consent = $state(false);
  let source = $state<'recording' | 'upload'>('upload');
  let error = $state('');
  let busy = $state(false);
  let recorder: Recorder | null = null;
  let recording = $state(false);
  let elapsed = $state(0);
  let level = $state(0);
  let playing = $state(false);
  let nowMs = $state(0);
  let timer: ReturnType<typeof setInterval> | null = null;

  let editing = $derived(voice !== null);
  let src = $derived(sample && inTauri ? convertFileSrc(sample.path) : null);
  let trimmed = $derived(Boolean(sample && (start > 0 || (end > 0 && end < sample.duration_ms))));
  let canSave = $derived(
    Boolean(sample) && name.trim().length > 0 && !busy && !recording && (editing || consent),
  );

  $effect(() => {
    if (!dialog) return;
    if (open && !dialog.open) {
      reset();
      dialog.showModal();
      if (voice) void loadExisting(voice);
    } else if (!open && dialog.open) {
      dialog.close();
    }
  });

  function reset() {
    stopTimer();
    recorder?.cancel();
    recorder = null;
    recording = false;
    sample = null;
    quality = null;
    start = 0;
    end = 0;
    name = voice?.name ?? '';
    language = voice?.language ?? 'pl';
    consent = false;
    error = '';
    busy = false;
    playing = false;
  }

  async function loadExisting(v: Voice) {
    await open_(v.sample_path);
  }

  async function open_(path: string) {
    error = '';
    busy = true;
    try {
      const info = await studioIpc.inspectSample(path);
      sample = info;
      quality = info.quality;
      start = 0;
      end = info.duration_ms;
      // Long recordings: keep the first 30 s by default (PRD V6: 10–30 s).
      if (!editing && info.duration_ms > 30_000) {
        end = 30_000;
        await updateQuality();
      }
    } catch (e) {
      error = describeError(e);
    } finally {
      busy = false;
    }
  }

  async function pickFile() {
    const path = await openDialog({
      multiple: false,
      directory: false,
      filters: [{ name: t('workshop.stt.audioFiles'), extensions: AUDIO_EXTENSIONS }],
    }).catch(() => null);
    if (typeof path !== 'string') return;
    source = 'upload';
    if (!name) name = path.split(/[\\/]/).pop()?.replace(/\.[^.]+$/, '') ?? '';
    await open_(path);
  }

  function stopTimer() {
    if (timer) clearInterval(timer);
    timer = null;
  }

  async function startRecording() {
    error = '';
    try {
      recorder = new Recorder();
      await recorder.start();
      recording = true;
      elapsed = 0;
      const began = Date.now();
      timer = setInterval(() => {
        elapsed = Date.now() - began;
        level = recorder?.level() ?? 0;
        if (elapsed >= MAX_RECORDING_S * 1000) void stopRecording();
      }, 100);
    } catch {
      recorder = null;
      error = t('voices.noMicrophone');
    }
  }

  async function stopRecording() {
    stopTimer();
    if (!recorder) return;
    const rec = recorder;
    recorder = null;
    recording = false;
    busy = true;
    try {
      const wav = await rec.stop();
      const info = await studioIpc.saveRecording(wav);
      source = 'recording';
      busy = false;
      if (!name) name = t('voices.defaultName');
      await open_(info.path);
    } catch (e) {
      error = describeError(e);
    } finally {
      busy = false;
    }
  }

  async function updateQuality() {
    if (!sample) return;
    try {
      quality = await studioIpc.sampleQuality(sample.path, start, end);
    } catch {
      /* the indicator keeps its last value */
    }
  }

  function togglePlay() {
    if (!player) return;
    if (playing) {
      player.pause();
      return;
    }
    player.currentTime = start / 1000;
    void player.play().catch(() => undefined);
  }

  function onTime() {
    if (!player) return;
    nowMs = player.currentTime * 1000;
    if (end && nowMs >= end) player.pause();
  }

  async function saveVoice() {
    if (!sample || !canSave) return;
    error = '';
    busy = true;
    try {
      if (voice) {
        if (name.trim() !== voice.name || language !== voice.language) await voices.update(voice.id, name, language);
        if (trimmed) await voices.trim(voice.id, start, end);
      } else {
        await voices.create({
          path: sample.path,
          startMs: start,
          endMs: end,
          name,
          language,
          consent,
          consentText: t('voices.consent'),
          source,
        });
      }
      open = false;
    } catch (e) {
      error = describeError(e);
    } finally {
      busy = false;
    }
  }
</script>

<dialog bind:this={dialog} class="editor" aria-labelledby="voice-editor-title" onclose={() => ((open = false), reset())}>
  <form class="inner" method="dialog" onsubmit={(e) => (e.preventDefault(), void saveVoice())}>
    <header>
      <h2 id="voice-editor-title">{editing ? t('voices.editTitle') : t('voices.newTitle')}</h2>
      <button type="button" class="icon-btn" aria-label={t('common.close')} onclick={() => (open = false)}><X size={16} aria-hidden="true" /></button>
    </header>

    {#if !sample && !editing}
      <p class="muted">{t('voices.howTo')}</p>
      <div class="sources">
        {#if recording}
          <button type="button" class="btn btn-primary big" onclick={stopRecording}>
            <Square size={18} aria-hidden="true" />{t('voices.stop')} · {clock(elapsed)}
          </button>
          <div class="meter" aria-hidden="true"><span style:width="{Math.min(100, level * 100)}%" class:hot={level > 0.95}></span></div>
          <p class="muted small" role="status">{t('voices.recordingHint')}</p>
        {:else}
          <button type="button" class="btn big" onclick={startRecording} disabled={busy || !inTauri}>
            <Mic size={18} aria-hidden="true" />{t('voices.record')}
          </button>
          <button type="button" class="btn big" onclick={pickFile} disabled={busy || !inTauri}>
            <FileAudio size={18} aria-hidden="true" />{t('voices.upload')}
          </button>
        {/if}
      </div>
      <ul class="tips">
        <li>{t('voices.tips.quiet')}</li>
        <li>{t('voices.tips.length')}</li>
        <li>{t('voices.tips.natural')}</li>
      </ul>
    {/if}

    {#if sample}
      <Waveform peaks={sample.peaks} durationMs={sample.duration_ms} bind:start bind:end trim
        position={playing ? nowMs : null} onTrimEnd={updateQuality} label={t('voices.waveform')} />
      <div class="row">
        <button type="button" class="btn small" onclick={togglePlay} disabled={!src}>
          {#if playing}<Pause size={14} aria-hidden="true" />{t('voices.pause')}{:else}<Play size={14} aria-hidden="true" />{t('voices.play')}{/if}
        </button>
        <span class="muted small">{t('voices.selected', { length: clock((end || sample.duration_ms) - start) })}</span>
        {#if !editing}
          <button type="button" class="link small" onclick={() => ((sample = null), (quality = null))}>{t('voices.another')}</button>
        {/if}
      </div>
      {#if src}
        <audio bind:this={player} {src} preload="auto" ontimeupdate={onTime}
          onplay={() => (playing = true)} onpause={() => (playing = false)}></audio>
      {/if}

      {#if quality}
        <div class="quality quality-{quality.level}" role="status">
          <strong>{t(`voices.quality.${quality.level}`)}</strong>
          {#each qualityAdvice(quality) as issue (issue)}<span>{t(`voices.issues.${issue}`)}</span>{/each}
        </div>
      {/if}

      <div class="fields">
        <label>{t('voices.name')}<input type="text" bind:value={name} maxlength="80" required /></label>
        <label>{t('voices.language')}
          <select bind:value={language}>
            {#each TTS_LANGUAGES as l (l)}<option value={l}>{t(`workshop.tts.languages.${l}`)}</option>{/each}
          </select>
        </label>
      </div>

      {#if !editing}
        <label class="consent">
          <input type="checkbox" bind:checked={consent} required />
          <span><strong>{t('voices.consent')}</strong><br /><span class="muted small">{t('voices.consentWhy')}</span></span>
        </label>
      {/if}
    {/if}

    {#if error}<p class="note note-error" role="alert">{error}</p>{/if}

    <footer>
      <button type="button" class="btn" onclick={() => (open = false)}>{t('common.cancel')}</button>
      <button type="submit" class="btn btn-primary" disabled={!canSave}>{t('voices.save')}</button>
    </footer>
  </form>
</dialog>

<style>
  .editor {
    width: min(640px, calc(100vw - 32px));
    padding: 0;
    border: 1px solid var(--border);
    border-radius: var(--radius-l);
    background: var(--surface);
    color: var(--text);
    box-shadow: var(--shadow);
  }

  .editor::backdrop {
    background: rgb(0 0 0 / 40%);
  }

  .inner {
    display: grid;
    gap: var(--space-3);
    padding: var(--space-4) var(--space-5);
  }

  header,
  footer,
  .row {
    display: flex;
    align-items: center;
    gap: var(--space-2);
  }

  header h2 {
    flex: 1;
    font-size: var(--text-l);
  }

  footer {
    justify-content: flex-end;
  }

  .sources {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: var(--space-3);
  }

  .big {
    min-height: 56px;
  }

  .meter {
    grid-column: 1 / -1;
    height: 6px;
    border-radius: var(--radius-pill);
    background: var(--surface-2);
    overflow: hidden;
  }

  .meter span {
    display: block;
    height: 100%;
    background: var(--accent);
  }

  .meter span.hot {
    background: var(--error);
  }

  .sources p {
    grid-column: 1 / -1;
  }

  .tips {
    margin: 0;
    padding-left: var(--space-5);
    color: var(--text-muted);
    font-size: var(--text-s);
  }

  .quality {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-1) var(--space-3);
    padding: var(--space-2) var(--space-3);
    border-radius: var(--radius-m);
    font-size: var(--text-s);
  }

  .quality-good {
    background: var(--ok-bg);
  }

  .quality-fair {
    background: var(--warn-bg);
  }

  .quality-poor {
    background: var(--error-bg);
  }

  .fields {
    display: grid;
    grid-template-columns: 2fr 1fr;
    gap: var(--space-3);
    font-size: var(--text-s);
    color: var(--text-muted);
  }

  .fields label {
    display: grid;
    gap: 2px;
  }

  .consent {
    display: flex;
    gap: var(--space-2);
    align-items: flex-start;
    padding: var(--space-3);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-m);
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

  .small {
    font-size: var(--text-s);
  }

  .btn.small {
    min-height: 28px;
    padding: 0 var(--space-2);
  }
</style>
