<script lang="ts">
  import { t } from '../../lib/i18n/index.svelte';
  import { settings } from '../../lib/settings.svelte';
  import InspectorField from '../../lib/components/InspectorField.svelte';
  import { modeParams } from '../../lib/modeParams.svelte';
  import { TTS_LANGUAGES, TTS_SETTINGS, settingsFor } from '../../lib/tts';

  /** Inspector section of the speech mode (ADR 0036): language and tempo; Expert adds the knobs of the voice engine. */
  const p = modeParams.tts;
  const shown = $derived(settings.value.expert ? settingsFor(p.engine) : settingsFor(p.engine).filter((k) => k === 'speed'));
</script>

{#if p.voiceChosen}
  <p class="hint">{t('inspector.tts.voiceLanguage')}</p>
{:else}
  <div class="params">
    <InspectorField id="tts-language" label={t('workshop.tts.language')}>
      <select id="tts-language" bind:value={p.language}>
        {#each TTS_LANGUAGES as l (l)}<option value={l}>{t(`workshop.tts.languages.${l}`)}</option>{/each}
      </select>
    </InspectorField>
  </div>
{/if}

<div class="params">
  {#each shown as k (k)}
    {@const r = TTS_SETTINGS[k]}
    <InspectorField id={`tts-${k}`} label={t(`workshop.tts.settings.${k}`)} tip={t(`workshop.tts.hints.${k}`)} value={p.values[k].toFixed(2)}>
      <input id={`tts-${k}`} type="range" min={r.min} max={r.max} step={r.step} bind:value={p.values[k]} />
    </InspectorField>
  {/each}
</div>

<style>
  .params {
    display: grid;
    gap: var(--space-4);
    margin-top: var(--space-4);
  }

  .hint {
    margin-top: var(--space-4);
    color: var(--text-muted);
    font-size: var(--text-s);
  }
</style>
