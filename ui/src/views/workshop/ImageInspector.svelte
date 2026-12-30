<script lang="ts">
  import Expand from '@lucide/svelte/icons/expand';
  import ImageIcon from '@lucide/svelte/icons/image';
  import MemoryStick from '@lucide/svelte/icons/memory-stick';
  import Rabbit from '@lucide/svelte/icons/rabbit';
  import RotateCcw from '@lucide/svelte/icons/rotate-ccw';
  import SlidersHorizontal from '@lucide/svelte/icons/sliders-horizontal';
  import InspectorSection from '../../lib/components/InspectorSection.svelte';
  import ParamSlider from '../../lib/components/ParamSlider.svelte';
  import { t } from '../../lib/i18n/index.svelte';
  import { jobs } from '../../lib/jobs.svelte';
  import { cpuThreadsMax } from '../../lib/modelParams';
  import { settings } from '../../lib/settings.svelte';
  import InspectorField from '../../lib/components/InspectorField.svelte';
  import {
    IMAGE_CFG,
    IMAGE_SEED_MAX,
    IMAGE_SIZES,
    IMAGE_STEPS,
    SD_HIRES_UPSCALERS,
    SD_SAMPLERS,
    SD_SCHEDULERS,
    SD_SPECS,
    imageDefaults,
    imageFamily,
    integerOrNull,
    lastImageSeed,
    randomSeed,
    sdSupports,
    type SdNumber,
    type SdOptions,
  } from '../../lib/modeParams';
  import { modeParams } from '../../lib/modeParams.svelte';

  /**
   * Inspector of the image mode (ADR 0036, 0052): the same image every time;
   * Expert adds the stable-diffusion.cpp options in collapsible sections, only
   * those the chosen model's family uses (the negative prompt sits under the prompt).
   */
  const p = modeParams.image;
  const same = $derived(p.seed !== null);
  const family = $derived(imageFamily(p.modelId));
  const supports = $derived(sdSupports(family));
  const defaults = $derived(imageDefaults(p.modelId));
  const threadsMax = cpuThreadsMax();

  /** Turning it on keeps the seed of the last image, so that image can be repeated. */
  function setSame(on: boolean) {
    p.seed = on ? (lastImageSeed(jobs.of('image')) ?? randomSeed()) : null;
  }

  function setSeed(el: HTMLInputElement) {
    p.seed = integerOrNull(el.value, 0, IMAGE_SEED_MAX);
    el.value = p.seed === null ? '' : String(p.seed);
  }

  /** Writes one option; `undefined` (or an empty choice) = Auto. */
  function set<K extends keyof SdOptions>(key: K, value: SdOptions[K] | '' | undefined) {
    const next = { ...p.sd };
    if (value === undefined || value === '') delete next[key];
    else next[key] = value;
    p.sd = next;
  }

  /** `""` = Auto, else on/off (offloading and VAE tiling decide themselves when Auto). */
  function triState(value: boolean | undefined): string {
    return value === undefined ? '' : value ? 'on' : 'off';
  }

  function fromTriState(value: string): boolean | undefined {
    return value === '' ? undefined : value === 'on';
  }

  function sd(key: SdNumber, max?: number) {
    return {
      id: `sd-${key}`,
      label: t(`inspector.image.sd.${key}`),
      tip: t(`inspector.image.sd.${key}Tip`),
      value: p.sd[key] ?? null,
      spec: SD_SPECS[key],
      ...(max === undefined ? {} : { max }),
      onpreview: () => undefined,
      onsave: (v: number | null) => set(key, v ?? undefined),
    };
  }

  function reset() {
    p.sd = {};
    p.steps = null;
    p.cfgScale = null;
    p.size = null;
  }
</script>

<label class="check">
  <input type="checkbox" checked={same} onchange={(e) => setSame(e.currentTarget.checked)} />
  {t('inspector.image.same')}
</label>
<p class="hint">{t('inspector.image.sameHint')}</p>

{#if settings.value.expert}
  <div class="sections">
    <InspectorSection id="image-picture" title={t('inspector.image.sectionImage')} icon={ImageIcon}>
      <InspectorField id="img-size" label={t('inspector.image.size')} tip={t('inspector.image.sizeTip')}>
        <select id="img-size" value={p.size === null ? '' : String(p.size)} onchange={(e) => (p.size = e.currentTarget.value ? Number(e.currentTarget.value) : null)}>
          <option value="">{t('inspector.image.sizeAuto')}</option>
          {#each IMAGE_SIZES as s (s)}
            <option value={String(s)}>{s} px</option>
          {/each}
        </select>
      </InspectorField>
      <InspectorField id="img-seed" label={t('workshop.image.seed')} tip={t('inspector.image.seedTip')}>
        <input id="img-seed" type="number" min="0" max={IMAGE_SEED_MAX} value={p.seed ?? ''} placeholder={t('workshop.image.random')} onchange={(e) => setSeed(e.currentTarget)} />
      </InspectorField>
      <label class="check small" title={t('inspector.image.sd.circularTip')}>
        <input type="checkbox" checked={p.sd.circular ?? false} onchange={(e) => set('circular', e.currentTarget.checked || undefined)} />
        {t('inspector.image.sd.circular')}
      </label>
    </InspectorSection>

    <InspectorSection id="image-sampling" title={t('inspector.image.sectionSampling')} icon={SlidersHorizontal}>
      <ParamSlider
        id="img-steps"
        label={t('workshop.image.steps')}
        tip={t('inspector.image.stepsTip')}
        value={p.steps}
        spec={{ min: IMAGE_STEPS.min, max: IMAGE_STEPS.max, step: 1, start: defaults.steps, integer: true }}
        onpreview={() => undefined}
        onsave={(v) => (p.steps = v === null ? null : integerOrNull(v, IMAGE_STEPS.min, IMAGE_STEPS.max))}
      />
      <ParamSlider
        id="img-cfg"
        label={t('workshop.image.cfg')}
        tip={t('inspector.image.cfgTip')}
        value={p.cfgScale}
        spec={{ min: IMAGE_CFG.min, max: IMAGE_CFG.max, step: IMAGE_CFG.step, start: defaults.cfg }}
        onpreview={() => undefined}
        onsave={(v) => (p.cfgScale = v)}
      />
      <InspectorField id="sd-sampler" label={t('inspector.image.sd.sampler')} tip={t('inspector.image.sd.samplerTip')}>
        <select id="sd-sampler" value={p.sd.sampler ?? ''} onchange={(e) => set('sampler', e.currentTarget.value)}>
          <option value="">{t('inspector.image.sd.auto')}</option>
          {#each SD_SAMPLERS as s (s)}<option value={s}>{s}</option>{/each}
        </select>
      </InspectorField>
      <InspectorField id="sd-scheduler" label={t('inspector.image.sd.scheduler')} tip={t('inspector.image.sd.schedulerTip')}>
        <select id="sd-scheduler" value={p.sd.scheduler ?? ''} onchange={(e) => set('scheduler', e.currentTarget.value)}>
          <option value="">{t('inspector.image.sd.auto')}</option>
          {#each SD_SCHEDULERS as s (s)}<option value={s}>{s}</option>{/each}
        </select>
      </InspectorField>
      {#if supports.guidance}<ParamSlider {...sd('guidance')} />{/if}
      {#if supports.flowShift}<ParamSlider {...sd('flowShift')} />{/if}
      <ParamSlider {...sd('eta')} />
      {#if supports.clipSkip}<ParamSlider {...sd('clipSkip')} />{/if}
      {#if supports.slg}<ParamSlider {...sd('slgScale')} />{/if}
    </InspectorSection>

    <InspectorSection id="image-hires" title={t('inspector.image.sectionHires')} icon={Expand} open={false}>
      <label class="check small" title={t('inspector.image.sd.hiresTip')}>
        <input type="checkbox" checked={p.sd.hires ?? false} onchange={(e) => set('hires', e.currentTarget.checked || undefined)} />
        {t('inspector.image.sd.hires')}
      </label>
      <ParamSlider {...sd('hiresScale')} disabled={!p.sd.hires} />
      <ParamSlider {...sd('hiresSteps')} disabled={!p.sd.hires} />
      <ParamSlider {...sd('hiresStrength')} disabled={!p.sd.hires} />
      <InspectorField id="sd-hires-upscaler" label={t('inspector.image.sd.hiresUpscaler')} tip={t('inspector.image.sd.hiresUpscalerTip')}>
        <select id="sd-hires-upscaler" disabled={!p.sd.hires} value={p.sd.hiresUpscaler ?? ''} onchange={(e) => set('hiresUpscaler', e.currentTarget.value)}>
          <option value="">{t('inspector.image.sd.auto')}</option>
          {#each SD_HIRES_UPSCALERS as u (u)}<option value={u}>{u}</option>{/each}
        </select>
      </InspectorField>
    </InspectorSection>

    <InspectorSection id="image-speed" title={t('inspector.image.sectionSpeed')} icon={Rabbit} open={false}>
      <InspectorField id="sd-cache" label={t('inspector.image.sd.cacheMode')} tip={t('inspector.image.sd.cacheModeTip')}>
        <select id="sd-cache" value={p.sd.cacheMode ?? ''} onchange={(e) => set('cacheMode', e.currentTarget.value)}>
          <option value="">{t('inspector.image.sd.off')}</option>
          {#each supports.cacheModes as m (m)}<option value={m}>{m}</option>{/each}
        </select>
      </InspectorField>
      <ParamSlider {...sd('cacheThreshold')} disabled={!p.sd.cacheMode || p.sd.cacheMode === 'spectrum'} />
      <InspectorField id="sd-fa" label={t('inspector.image.sd.flashAttn')} tip={t('inspector.image.sd.flashAttnTip')}>
        <select id="sd-fa" value={p.sd.flashAttn ?? ''} onchange={(e) => set('flashAttn', (e.currentTarget.value || undefined) as SdOptions['flashAttn'])}>
          <option value="">{t('inspector.image.sd.auto')}</option>
          <option value="on">{t('inspector.image.sd.on')}</option>
          <option value="off">{t('inspector.image.sd.off')}</option>
        </select>
      </InspectorField>
      <label class="check small" title={t('inspector.image.sd.sageAttnTip')}>
        <input type="checkbox" checked={p.sd.sageAttn ?? false} onchange={(e) => set('sageAttn', e.currentTarget.checked || undefined)} />
        {t('inspector.image.sd.sageAttn')}
      </label>
    </InspectorSection>

    <InspectorSection id="image-memory" title={t('inspector.image.sectionMemory')} icon={MemoryStick} open={false}>
      <InspectorField id="sd-offload" label={t('inspector.image.sd.offload')} tip={t('inspector.image.sd.offloadTip')}>
        <select id="sd-offload" value={triState(p.sd.offload)} onchange={(e) => set('offload', fromTriState(e.currentTarget.value))}>
          <option value="">{t('inspector.image.sd.auto')}</option>
          <option value="on">{t('inspector.image.sd.on')}</option>
          <option value="off">{t('inspector.image.sd.off')}</option>
        </select>
      </InspectorField>
      <InspectorField id="sd-tiling" label={t('inspector.image.sd.vaeTiling')} tip={t('inspector.image.sd.vaeTilingTip')}>
        <select id="sd-tiling" value={triState(p.sd.vaeTiling)} onchange={(e) => set('vaeTiling', fromTriState(e.currentTarget.value))}>
          <option value="">{t('inspector.image.sd.auto')}</option>
          <option value="on">{t('inspector.image.sd.on')}</option>
          <option value="off">{t('inspector.image.sd.off')}</option>
        </select>
      </InspectorField>
      <ParamSlider {...sd('vaeTileSize')} disabled={p.sd.vaeTiling === false} />
      <ParamSlider {...sd('maxVramGb')} />
      <label class="check small" title={t('inspector.image.sd.textEncoderOnCpuTip')}>
        <input type="checkbox" checked={p.sd.textEncoderOnCpu ?? false} onchange={(e) => set('textEncoderOnCpu', e.currentTarget.checked || undefined)} />
        {t('inspector.image.sd.textEncoderOnCpu')}
      </label>
      <label class="check small" title={t('inspector.image.sd.vaeOnCpuTip')}>
        <input type="checkbox" checked={p.sd.vaeOnCpu ?? false} onchange={(e) => set('vaeOnCpu', e.currentTarget.checked || undefined)} />
        {t('inspector.image.sd.vaeOnCpu')}
      </label>
      <ParamSlider {...sd('threads', threadsMax)} />
    </InspectorSection>

    <button type="button" class="btn reset" onclick={reset}>
      <RotateCcw size={16} aria-hidden="true" />
      {t('inspector.image.reset')}
    </button>
  </div>
{:else if same}
  <p class="hint">{t('inspector.image.seedIs', { seed: p.seed ?? 0 })}</p>
{/if}

<style>
  .check {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    margin-top: var(--space-4);
    font-weight: 600;
  }

  .check.small {
    margin-top: 0;
    font-weight: 500;
    cursor: help;
  }

  .sections {
    margin-top: var(--space-4);
  }

  .hint {
    margin-top: var(--space-2);
    color: var(--text-muted);
    font-size: var(--text-s);
  }

  .reset {
    display: inline-flex;
    align-items: center;
    gap: var(--space-2);
    margin-top: var(--space-4);
  }
</style>
