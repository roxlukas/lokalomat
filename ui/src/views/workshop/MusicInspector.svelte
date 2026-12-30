<script lang="ts">
  import { t } from '../../lib/i18n/index.svelte';
  import { settings } from '../../lib/settings.svelte';
  import InspectorField from '../../lib/components/InspectorField.svelte';
  import { MUSIC_SEED_MAX, integerOrNull } from '../../lib/modeParams';
  import { modeParams } from '../../lib/modeParams.svelte';

  /** Inspector section of the music mode (ADR 0036): Expert sets the language of the lyrics and the seed. */
  const MUSIC_LANGUAGES = ['pl', 'en', 'de', 'fr', 'es', 'it', 'uk'] as const;
  const p = modeParams.music;

  function setSeed(el: HTMLInputElement) {
    p.seed = integerOrNull(el.value, 0, MUSIC_SEED_MAX);
    el.value = p.seed === null ? '' : String(p.seed);
  }
</script>

{#if settings.value.expert}
  <div class="params">
    <InspectorField id="music-language" label={t('workshop.music.language')}>
      <select id="music-language" bind:value={p.language}>
        {#each MUSIC_LANGUAGES as l (l)}<option value={l}>{t(`workshop.music.languages.${l}`)}</option>{/each}
      </select>
    </InspectorField>
    <InspectorField id="music-seed" label={t('workshop.image.seed')} tip={t('inspector.music.seedTip')}>
      <input id="music-seed" type="number" min="0" max={MUSIC_SEED_MAX} value={p.seed ?? ''} placeholder={t('workshop.image.random')} onchange={(e) => setSeed(e.currentTarget)} />
    </InspectorField>
  </div>
{:else}
  <p class="hint">{t('inspector.expertOnly')}</p>
{/if}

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
