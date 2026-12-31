<script lang="ts">
  import { studioJobs } from '../../lib/jobs.studio';
  import { onMount } from 'svelte';
  import Music from '@lucide/svelte/icons/music';
  import ModeNotes from '../../lib/components/ModeNotes.svelte';
  import SpeechCard from '../../lib/components/SpeechCard.svelte';
  import SpeedBadge from '../../lib/components/SpeedBadge.svelte';
  import { describeError } from '../../lib/feedback';
  import { t } from '../../lib/i18n/index.svelte';
  import { jobs } from '../../lib/jobs.svelte';
  import { modelOptions } from '../../lib/media';
  import { settings } from '../../lib/settings.svelte';
  import { hardware, models } from '../../lib/stores.svelte';
  import { readLocal, writeLocal } from '../../lib/storage';
  import { modeParams } from '../../lib/modeParams.svelte';
  import { engineStatus, workshop } from '../../lib/workshop.svelte';

  /** The music mode: a style description and lyrics in, a song out. */
  /** Song length in seconds; 0 = the model decides. */
  const DURATIONS = [0, 10, 15, 30, 60, 120, 180] as const;

  let musicModel = $state<string>(readLocal<string>('lokalsi.music-model', ''));
  let musicDuration = $state<number>(readLocal<number>('lokalsi.music-duration', 0));
  // Language of the lyrics and the seed are in the Inspector (ADR 0036).
  const p = modeParams.music;
  let lyrics = $state('');

  let options = $derived(modelOptions(models.list, 'music'));
  let effective = $derived(
    options.find((o) => `${o.modelId}/${o.variantId}` === musicModel) ??
      options.find((o) => models.list.find((m) => m.id === o.modelId)?.default_variant === o.variantId) ??
      options[0],
  );
  let status = $derived(engineStatus('ace-step'));
  let modeJobs = $derived(jobs.of('music'));
  let busy = $derived(jobs.active.some((j) => j.kind === 'music'));
  let canSend = $derived(
    options.length > 0 && (workshop.prompt.trim().length > 0 || lyrics.trim().length > 0) && !status.unavailable,
  );

  $effect(() => writeLocal('lokalsi.music-model', musicModel));
  $effect(() => writeLocal('lokalsi.music-duration', musicDuration));

  function chosen(value: string) {
    const [modelId, variantId] = value.split('/');
    return modelId && variantId ? { modelId, variantId } : undefined;
  }

  // "Użyj ponownie" (song card, Gallery) opens this mode with the parameters.
  $effect(() => {
    const r = workshop.reuse;
    if (r?.mode !== 'music') return;
    workshop.reuse = null;
    reuseSong(r.params);
  });

  /** "Użyj ponownie" on a song card and Gallery replays. */
  function reuseSong(params: Record<string, unknown>) {
    workshop.prompt = typeof params['caption'] === 'string' ? params['caption'] : '';
    lyrics = typeof params['text'] === 'string' ? params['text'] : '';
    if (typeof params['language'] === 'string') p.language = params['language'];
    const saved = params['settings'] as Record<string, unknown> | undefined;
    const d = saved?.['duration'];
    musicDuration = typeof d === 'number' && (DURATIONS as readonly number[]).includes(d) ? d : 0;
    const s = saved?.['seed'];
    p.seed = typeof s === 'number' && settings.value.expert ? s : null;
    if (typeof params['model_id'] === 'string' && typeof params['variant_id'] === 'string') {
      const value = `${params['model_id']}/${params['variant_id']}`;
      if (options.some((o) => `${o.modelId}/${o.variantId}` === value)) musicModel = value;
    }
    workshop.focusInput();
  }

  async function compose() {
    workshop.stick = true;
    try {
      await studioJobs.compose({
        caption: workshop.prompt,
        lyrics,
        language: p.language,
        duration: musicDuration || null,
        seed: settings.value.expert ? p.seed : null,
        ...(chosen(musicModel) ?? {}),
      });
      workshop.prompt = '';
      lyrics = '';
    } catch (err) {
      workshop.error = describeError(err);
    }
  }

  // Ctrl/⌘+Enter in the lyrics field sends too (PRD V2).
  function onLyricsKey(e: KeyboardEvent) {
    if (e.key === 'Enter' && (e.ctrlKey || e.metaKey) && canSend) {
      e.preventDefault();
      workshop.error = '';
      void compose();
    }
  }

  onMount(() => {
    workshop.attach('music', {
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
      send: compose,
      get placeholder() {
        return t('workshop.music.placeholder');
      },
      maxlength: 2000,
      get submitLabel() {
        return busy ? t('workshop.image.queue') : t('workshop.music.compose');
      },
      submitIcon: Music,
    });
    return () => workshop.detach('music');
  });
</script>

{#snippet output()}
  <div class="messages" aria-live="polite">
    {#each modeJobs as j (j.id)}
      <SpeechCard job={j} onReuse={reuseSong} />
    {/each}
  </div>
{/snippet}

{#snippet controls()}
  <div class="chips">
    <div class="chip-group" role="radiogroup" aria-label={t('workshop.music.duration')}>
      {#each DURATIONS as d (d)}
        <button type="button" role="radio" aria-checked={musicDuration === d} class="chip" class:active={musicDuration === d} onclick={() => (musicDuration = d)}>
          {d === 0 ? t('workshop.music.durationAuto') : d < 60 ? t('workshop.music.seconds', { count: d }) : t('workshop.music.minutes', { count: d / 60 })}
        </button>
      {/each}
    </div>
    {#if options.length > 1}
      <label class="model">
        <span class="sr-only">{t('chat.model')}</span>
        <select bind:value={musicModel}>
          <option value="">{t('chat.defaultModel')}</option>
          {#each options as o (`${o.modelId}/${o.variantId}`)}
            <option value={`${o.modelId}/${o.variantId}`}>{o.label}</option>
          {/each}
        </select>
      </label>
    {/if}
    {#if effective?.speed}
      <SpeedBadge speed={effective.speed} kind={hardware.view?.budget?.kind ?? 'gpu'} showValue={settings.value.expert} />
    {/if}
  </div>
  <label class="lyrics">
    <span class="muted small">{t('workshop.music.lyrics')}</span>
    <textarea rows="4" bind:value={lyrics} onkeydown={onLyricsKey} maxlength="10000" placeholder={t('workshop.music.lyricsPlaceholder')}></textarea>
  </label>
  <p class="muted small">{t('workshop.music.note')}</p>
  <ModeNotes mode="music" {status} optionCount={options.length} />
{/snippet}
