<script lang="ts">
  import { studioJobs } from '../../lib/jobs.studio';
  import { onMount } from 'svelte';
  import AudioLines from '@lucide/svelte/icons/audio-lines';
  import ModeNotes from '../../lib/components/ModeNotes.svelte';
  import SpeechCard from '../../lib/components/SpeechCard.svelte';
  import SpeedBadge from '../../lib/components/SpeedBadge.svelte';
  import { describeError } from '../../lib/feedback';
  import { t } from '../../lib/i18n/index.svelte';
  import { jobs } from '../../lib/jobs.svelte';
  import { modelOptions } from '../../lib/media';
  import { router } from '../../lib/router.svelte';
  import { settings } from '../../lib/settings.svelte';
  import { hardware, models } from '../../lib/stores.svelte';
  import { readLocal, writeLocal } from '../../lib/storage';
  import { modeParams } from '../../lib/modeParams.svelte';
  import { settingsFor, type TtsSetting } from '../../lib/tts';
  import { voices } from '../../lib/voices.svelte';
  import { engineStatus, workshop } from '../../lib/workshop.svelte';

  /** The speech mode: text in, a voice out. */
  let ttsModel = $state<string>(readLocal<string>('lokalsi.tts-model', ''));
  let voiceId = $state<number | null>(readLocal<number | null>('lokalsi.tts-voice', null));
  // Language and the knobs of the model are in the Inspector (ADR 0036).
  const p = modeParams.tts;

  let options = $derived(modelOptions(models.list, 'tts'));
  let cloningOptions = $derived(options.filter((o) => o.cloning));
  let voiceList = $derived(voices.list.filter((v) => v.sample_exists));
  let voice = $derived(voiceList.find((v) => v.id === voiceId) ?? null);
  // The model the backend will use: the chosen one, a cloning one for a voice, else the default.
  let effective = $derived(
    options.find((o) => `${o.modelId}/${o.variantId}` === ttsModel) ??
      (voice
        ? cloningOptions[0]
        : (options.find((o) => models.list.find((m) => m.id === o.modelId)?.default_variant === o.variantId) ?? options[0])),
  );
  let engine = $derived(models.list.find((m) => m.id === effective?.modelId)?.engine);
  let knobs = $derived(settingsFor(engine));
  let status = $derived(engineStatus(engine));
  let needsCloner = $derived(voice !== null && cloningOptions.length === 0);
  let modeJobs = $derived(jobs.of('tts'));
  let busy = $derived(jobs.active.some((j) => j.kind === 'tts'));
  let canSend = $derived(options.length > 0 && workshop.prompt.trim().length > 0 && !status.unavailable && !needsCloner);

  $effect(() => writeLocal('lokalsi.tts-model', ttsModel));
  $effect(() => writeLocal('lokalsi.tts-voice', voiceId));
  // The Inspector needs to know which knobs the engine of the next job has.
  $effect(() => {
    p.engine = engine;
    p.voiceChosen = voice !== null;
  });
  $effect(() => {
    if (!voices.loaded) void voices.load();
  });

  function chosen(value: string) {
    const [modelId, variantId] = value.split('/');
    return modelId && variantId ? { modelId, variantId } : undefined;
  }

  // "Użyj ponownie" (voice library, Gallery) opens this mode with the parameters.
  $effect(() => {
    const r = workshop.reuse;
    if (r?.mode !== 'tts') return;
    workshop.reuse = null;
    reuseSpeech(r.params);
  });

  /** "Użyj ponownie z innym tekstem", the voice library and Gallery replays. */
  function reuseSpeech(params: Record<string, unknown>) {
    voiceId = typeof params['voice_id'] === 'number' ? params['voice_id'] : null;
    if (typeof params['language'] === 'string') p.language = params['language'];
    if (typeof params['model_id'] === 'string' && typeof params['variant_id'] === 'string') {
      const value = `${params['model_id']}/${params['variant_id']}`;
      if (options.some((o) => `${o.modelId}/${o.variantId}` === value)) ttsModel = value;
    }
    const saved = params['settings'];
    if (settings.value.expert && saved && typeof saved === 'object') {
      const map: Record<string, TtsSetting> = { speed: 'speed', exaggeration: 'exaggeration', cfg_weight: 'cfgWeight', temperature: 'temperature' };
      for (const [k, v] of Object.entries(saved as Record<string, unknown>)) {
        const key = map[k];
        if (key && typeof v === 'number') p.values[key] = v;
      }
    }
    workshop.prompt = typeof params['text'] === 'string' ? params['text'] : '';
    workshop.focusInput();
  }

  async function speak() {
    const text = workshop.prompt;
    workshop.stick = true;
    // Tempo is a Basic setting; the other knobs are Expert.
    const active = settings.value.expert ? knobs : knobs.filter((k) => k === 'speed');
    const pick = (k: TtsSetting) => (active.includes(k) ? p.values[k] : null);
    try {
      await studioJobs.speak({
        text,
        language: voice ? null : p.language,
        voiceId: voice?.id ?? null,
        ...(chosen(ttsModel) ?? {}),
        speed: pick('speed'),
        exaggeration: pick('exaggeration'),
        cfgWeight: pick('cfgWeight'),
        temperature: pick('temperature'),
      });
      workshop.prompt = '';
    } catch (err) {
      workshop.error = describeError(err);
    }
  }

  onMount(() => {
    workshop.attach('tts', {
      output,
      controls,
      get hasOutput() {
        return modeJobs.length > 0;
      },
      get scrollKey() {
        return `${modeJobs.length}:${modeJobs.at(-1)?.status ?? ''}`;
      },
      get canSend() {
        return canSend;
      },
      send: speak,
      get placeholder() {
        return t('workshop.tts.placeholder');
      },
      maxlength: 20000,
      get submitLabel() {
        return busy ? t('workshop.image.queue') : t('workshop.tts.speak');
      },
      submitIcon: AudioLines,
    });
    return () => workshop.detach('tts');
  });
</script>

{#snippet output()}
  <div class="messages" aria-live="polite">
    {#each modeJobs as j (j.id)}
      <SpeechCard job={j} onReuse={reuseSpeech} />
    {/each}
  </div>
{/snippet}

{#snippet controls()}
  <div class="chips">
    <label class="model">
      <span>{t('workshop.tts.voice')}</span>
      <select value={voiceId ?? ''} onchange={(e) => (voiceId = e.currentTarget.value ? Number(e.currentTarget.value) : null)}>
        <option value="">{t('workshop.tts.modelVoice')}</option>
        {#each voiceList as v (v.id)}<option value={v.id}>{v.name}</option>{/each}
      </select>
    </label>
    <!-- The voice library has no menu entry of its own: it is part of the voice mode (ADR 0064). -->
    <button type="button" class="btn small" onclick={() => router.go('voices')}>
      <AudioLines size={14} aria-hidden="true" />{t('workshop.tts.manageVoices')}
    </button>
    {#if options.length > 1}
      <label class="model">
        <span class="sr-only">{t('chat.model')}</span>
        <select bind:value={ttsModel}>
          <option value="">{t('chat.defaultModel')}</option>
          {#each options as o (`${o.modelId}/${o.variantId}`)}
            <option value={`${o.modelId}/${o.variantId}`} disabled={voice !== null && !o.cloning}>{o.label}</option>
          {/each}
        </select>
      </label>
    {/if}
    {#if effective?.speed}
      <SpeedBadge speed={effective.speed} kind={hardware.view?.budget?.kind ?? 'gpu'} showValue={settings.value.expert} />
    {/if}
  </div>
  {#if needsCloner}
    <p class="note note-warn setup">
      {t('workshop.tts.needCloner')}
      <button type="button" class="link" onclick={() => router.go('models')}>{t('chat.goModels')}</button>
    </p>
  {/if}
  <ModeNotes mode="tts" {status} optionCount={options.length} />
{/snippet}

<style>
  .btn.small {
    min-height: 28px;
    padding: 0 var(--space-3);
    font-size: var(--text-s);
  }
</style>
