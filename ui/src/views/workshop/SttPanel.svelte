<script lang="ts">
  import { studioJobs } from '../../lib/jobs.studio';
  import { onMount } from 'svelte';
  import FileAudio from '@lucide/svelte/icons/file-audio';
  import { open as openDialog } from '@tauri-apps/plugin-dialog';
  import ModeNotes from '../../lib/components/ModeNotes.svelte';
  import TranscriptCard from '../../lib/components/TranscriptCard.svelte';
  import { describeError } from '../../lib/feedback';
  import { t } from '../../lib/i18n/index.svelte';
  import { inTauri } from '../../lib/ipc';
  import { jobs } from '../../lib/jobs.svelte';
  import { AUDIO_EXTENSIONS, modelOptions } from '../../lib/media';
  import { settings } from '../../lib/settings.svelte';
  import { models } from '../../lib/stores.svelte';
  import { readLocal, writeLocal } from '../../lib/storage';
  import { canTranslate } from '../../lib/modeParams';
  import { modeParams } from '../../lib/modeParams.svelte';
  import { engineStatus, workshop } from '../../lib/workshop.svelte';

  /** The transcription mode: a recording in, text out. */
  const LANGUAGES = ['auto', 'pl', 'en', 'de', 'uk', 'fr', 'es'] as const;

  let language = $state<string>(readLocal<string>('lokalsi.stt-language', 'auto'));
  let sttModel = $state<string>('');

  let options = $derived(modelOptions(models.list, 'stt'));
  let status = $derived(engineStatus('whisper-cpp'));
  let modeJobs = $derived(jobs.of('stt'));
  // Translation to English is an Inspector setting (ADR 0036); not every model can do it.
  const p = modeParams.stt;
  let effectiveModel = $derived(
    chosen(sttModel)?.modelId ??
      (options.find((o) => models.list.find((m) => m.id === o.modelId)?.default_variant === o.variantId) ?? options[0])?.modelId,
  );
  $effect(() => {
    p.modelId = effectiveModel;
  });

  $effect(() => writeLocal('lokalsi.stt-language', language));

  function chosen(value: string) {
    const [modelId, variantId] = value.split('/');
    return modelId && variantId ? { modelId, variantId } : undefined;
  }

  // "Odtwórz parametry w Warsztacie" (Gallery) opens this mode with the language.
  $effect(() => {
    const r = workshop.reuse;
    if (r?.mode !== 'stt') return;
    workshop.reuse = null;
    if (typeof r.params['language'] === 'string') language = r.params['language'];
  });

  // A recording dropped while another mode was open.
  $effect(() => {
    const path = workshop.pendingAudio;
    if (!path) return;
    workshop.pendingAudio = null;
    void startTranscription(path);
  });

  async function pickAudio() {
    workshop.error = '';
    const path = await openDialog({
      multiple: false,
      directory: false,
      filters: [{ name: t('workshop.stt.audioFiles'), extensions: AUDIO_EXTENSIONS }],
    }).catch(() => null);
    if (typeof path === 'string') await startTranscription(path);
  }

  async function startTranscription(path: string) {
    workshop.error = '';
    workshop.stick = true;
    try {
      await studioJobs.transcribe(path, language, chosen(sttModel), settings.value.expert && canTranslate(effectiveModel) && p.translate);
    } catch (err) {
      workshop.error = describeError(err);
    }
  }

  onMount(() => {
    workshop.attach('stt', {
      output,
      controls,
      input,
      get hasOutput() {
        return modeJobs.length > 0;
      },
      get scrollKey() {
        return `${modeJobs.length}:${modeJobs.at(-1)?.status ?? ''}`;
      },
      // The recording is picked, not typed: there is nothing to send.
      canSend: false,
      send: () => undefined,
      placeholder: '',
      submitLabel: '',
      submitIcon: FileAudio,
      audioDrop: { show: true, handles: true, run: (path: string) => void startTranscription(path) },
    });
    return () => workshop.detach('stt');
  });
</script>

{#snippet output()}
  <div class="messages" aria-live="polite">
    {#each modeJobs as j (j.id)}
      <TranscriptCard job={j} />
    {/each}
  </div>
{/snippet}

{#snippet controls()}
  <div class="chips">
    <label class="model">
      <span>{t('workshop.stt.language')}</span>
      <select bind:value={language}>
        {#each LANGUAGES as l (l)}
          <option value={l}>{t(`workshop.stt.languages.${l}`)}</option>
        {/each}
      </select>
    </label>
    {#if options.length > 1}
      <label class="model">
        <span class="sr-only">{t('chat.model')}</span>
        <select bind:value={sttModel}>
          <option value="">{t('chat.defaultModel')}</option>
          {#each options as o (`${o.modelId}/${o.variantId}`)}
            <option value={`${o.modelId}/${o.variantId}`}>{o.label}</option>
          {/each}
        </select>
      </label>
    {/if}
  </div>
  <ModeNotes mode="stt" {status} optionCount={options.length} />
{/snippet}

{#snippet input()}
  <div class="input-row">
    <button type="button" class="drop" class:active={workshop.dropActive} onclick={pickAudio}
      disabled={options.length === 0 || status.unavailable || !inTauri}>
      <FileAudio size={18} aria-hidden="true" />
      <span>{t('workshop.stt.pick')}</span>
      <span class="muted small">{t('workshop.stt.drop')}</span>
    </button>
  </div>
{/snippet}
