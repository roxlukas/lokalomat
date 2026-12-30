<script lang="ts">
  import { t } from '../../lib/i18n/index.svelte';
  import { settings } from '../../lib/settings.svelte';
  import { canTranslate } from '../../lib/modeParams';
  import { modeParams } from '../../lib/modeParams.svelte';

  /** Inspector section of the transcription mode (ADR 0036): Expert can translate the speech to English. */
  const p = modeParams.stt;
  const possible = $derived(canTranslate(p.modelId));
</script>

{#if settings.value.expert}
  <label class="check" title={t('inspector.stt.translateTip')}>
    <input type="checkbox" checked={possible && p.translate} disabled={!possible} onchange={(e) => (p.translate = e.currentTarget.checked)} />
    {t('inspector.stt.translate')}
  </label>
  <p class="hint">{possible ? t('inspector.stt.translateHint') : t('inspector.stt.noTranslate')}</p>
{:else}
  <p class="hint">{t('inspector.expertOnly')}</p>
{/if}

<style>
  .check {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    margin-top: var(--space-4);
    font-weight: 600;
  }

  .hint {
    margin-top: var(--space-2);
    color: var(--text-muted);
    font-size: var(--text-s);
  }
</style>
