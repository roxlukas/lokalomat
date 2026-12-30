<script lang="ts">
  import { studioJobs } from '../../lib/jobs.studio';
  import { onMount } from 'svelte';
  import ImagePlus from '@lucide/svelte/icons/image-plus';
  import ImageCard from '../../lib/components/ImageCard.svelte';
  import ModeNotes from '../../lib/components/ModeNotes.svelte';
  import { describeError } from '../../lib/feedback';
  import { t } from '../../lib/i18n/index.svelte';
  import { jobs } from '../../lib/jobs.svelte';
  import { modelOptions } from '../../lib/media';
  import { settings } from '../../lib/settings.svelte';
  import { hardware, models } from '../../lib/stores.svelte';
  import { readLocal, writeLocal } from '../../lib/storage';
  import { IMAGE_SIZES, cleanSd, type SdOptions } from '../../lib/modeParams';
  import { modeParams } from '../../lib/modeParams.svelte';
  import { engineStatus, workshop } from '../../lib/workshop.svelte';

  /** The image mode. */
  const ASPECTS = ['1:1', '3:4', '16:9'] as const;
  const COUNTS = [1, 2, 4] as const;

  let aspect = $state<string>(readLocal<string>('lokalsi.image-aspect', '1:1'));
  let count = $state<number>(readLocal<number>('lokalsi.image-count', 1));
  // Steps, CFG and seed are in the Inspector (ADR 0036); the negative prompt is under the prompt.
  const p = modeParams.image;
  let imageModel = $state<string>('');

  let options = $derived(modelOptions(models.list, 'image'));
  let status = $derived(engineStatus('sd-cpp'));
  let modeJobs = $derived(jobs.of('image'));
  let busy = $derived(jobs.active.some((j) => j.kind === 'image'));
  let canSend = $derived(options.length > 0 && workshop.prompt.trim().length > 0 && !status.unavailable);

  $effect(() => writeLocal('lokalsi.image-aspect', aspect));
  $effect(() => writeLocal('lokalsi.image-count', count));
  // The Inspector shows only the engine options of this model's family (ADR 0052).
  $effect(() => {
    p.modelId = chosen(imageModel)?.modelId ?? options[0]?.modelId;
  });

  function chosen(value: string) {
    const [modelId, variantId] = value.split('/');
    return modelId && variantId ? { modelId, variantId } : undefined;
  }

  // "Odtwórz parametry w Warsztacie" (Gallery) opens this mode with the parameters.
  $effect(() => {
    const r = workshop.reuse;
    if (r?.mode !== 'image') return;
    workshop.reuse = null;
    reuseImage(r.params);
  });

  function reuseImage(params: Record<string, unknown>) {
    workshop.prompt = String(params['prompt'] ?? '');
    p.negative = String(params['negative_prompt'] ?? '');
    if (typeof params['aspect'] === 'string' && (ASPECTS as readonly string[]).includes(params['aspect'])) aspect = params['aspect'];
    if (typeof params['count'] === 'number') count = params['count'];
    p.seed = typeof params['seed'] === 'number' ? params['seed'] : null;
    p.steps = typeof params['steps'] === 'number' && settings.value.expert ? params['steps'] : null;
    p.cfgScale = typeof params['cfg_scale'] === 'number' && settings.value.expert ? params['cfg_scale'] : null;
    p.size = settings.value.expert ? reusedSize(params) : null;
    if (settings.value.expert) p.sd = isRecord(params['sd']) ? (params['sd'] as SdOptions) : {};
    if (typeof params['model_id'] === 'string' && typeof params['variant_id'] === 'string') {
      const value = `${params['model_id']}/${params['variant_id']}`;
      if (options.some((o) => `${o.modelId}/${o.variantId}` === value)) imageModel = value;
    }
  }

  function isRecord(v: unknown): v is Record<string, unknown> {
    return typeof v === 'object' && v !== null && !Array.isArray(v);
  }

  /** The long side of a past image when it is one of the offered sizes, else Auto. */
  function reusedSize(params: Record<string, unknown>): number | null {
    const w = params['width'];
    const h = params['height'];
    if (typeof w !== 'number' || typeof h !== 'number') return null;
    const long = Math.max(w, h);
    return (IMAGE_SIZES as readonly number[]).includes(long) ? long : null;
  }

  async function generate() {
    const text = workshop.prompt;
    workshop.stick = true;
    try {
      await studioJobs.generate({
        prompt: text,
        negativePrompt: settings.value.expert ? p.negative : '',
        aspect,
        count,
        // The same image every time works in Basic too; the rest is Expert.
        seed: p.seed,
        steps: settings.value.expert ? p.steps : null,
        cfgScale: settings.value.expert ? p.cfgScale : null,
        size: settings.value.expert ? p.size : null,
        sd: settings.value.expert ? cleanSd(p.sd) : undefined,
        ...(chosen(imageModel) ?? {}),
      });
      // The prompt stays in the field so it can be tweaked and generated again.
    } catch (err) {
      workshop.error = describeError(err);
    }
  }

  onMount(() => {
    workshop.attach('image', {
      output,
      controls,
      // A good image prompt is long: 5 lines (the negative prompt has 4).
      promptRows: 5,
      get belowPrompt() {
        return settings.value.expert ? belowPrompt : undefined;
      },
      get hasOutput() {
        return modeJobs.length > 0;
      },
      get scrollKey() {
        return `${modeJobs.length}:${modeJobs.at(-1)?.status ?? ''}`;
      },
      get canSend() {
        return canSend;
      },
      send: generate,
      get placeholder() {
        return t('workshop.image.placeholder');
      },
      get submitLabel() {
        return busy ? t('workshop.image.queue') : t('workshop.image.generate');
      },
      submitIcon: ImagePlus,
    });
    return () => workshop.detach('image');
  });
</script>

{#snippet output()}
  <div class="messages" aria-live="polite">
    {#each modeJobs as j (j.id)}
      <ImageCard job={j} onReuse={reuseImage} />
    {/each}
  </div>
{/snippet}

{#snippet belowPrompt()}
  <label class="sr-only" for="image-negative">{t('workshop.image.negative')}</label>
  <textarea id="image-negative" rows="4" bind:value={p.negative} placeholder={t('workshop.image.negative')}></textarea>
{/snippet}

{#snippet controls()}
  <div class="chips">
    <div class="chip-group" role="radiogroup" aria-label={t('workshop.image.aspect')}>
      {#each ASPECTS as a (a)}
        <button type="button" role="radio" aria-checked={aspect === a} class="chip" class:active={aspect === a} onclick={() => (aspect = a)}>{a}</button>
      {/each}
    </div>
    <div class="chip-group" role="radiogroup" aria-label={t('workshop.image.count')}>
      {#each COUNTS as c (c)}
        <button type="button" role="radio" aria-checked={count === c} class="chip" class:active={count === c} onclick={() => (count = c)}
          title={t('workshop.image.countHint', { count: c })}>×{c}</button>
      {/each}
    </div>
    {#if options.length > 1}
      <label class="model">
        <span class="sr-only">{t('chat.model')}</span>
        <select bind:value={imageModel}>
          <option value="">{t('chat.defaultModel')}</option>
          {#each options as o (`${o.modelId}/${o.variantId}`)}
            <option value={`${o.modelId}/${o.variantId}`}>{o.label}</option>
          {/each}
        </select>
      </label>
    {/if}
  </div>
  {#if hardware.view?.budget?.kind === 'cpu'}
    <p class="note note-warn setup">{t('workshop.image.needsGpu')}</p>
  {/if}
  <ModeNotes mode="image" {status} optionCount={options.length} />
{/snippet}
