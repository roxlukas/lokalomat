<script lang="ts">
  import Check from 'phosphor-svelte/lib/CheckIcon';
  import Copy from 'phosphor-svelte/lib/CopyIcon';
  import { getLocale, t } from '../lib/i18n/index.svelte';
  import ReportAnswer from './ReportAnswer.svelte';
  import { decimal } from './stats';

  /** The row under an AI answer: how long it took, copy, and "Zgłoś" (ADR 0040). */
  let { answer, model = '', where, seconds = null }: { answer: string; model?: string; where: string; seconds?: number | null } = $props();

  let copied = $state(false);

  async function copy() {
    await navigator.clipboard
      .writeText(answer)
      .then(() => {
        copied = true;
        setTimeout(() => (copied = false), 2000);
      })
      .catch(() => undefined);
  }
</script>

<div class="actions">
  {#if seconds !== null}<span class="time">{t('mobile.answer.seconds', { s: decimal(seconds, getLocale()) })}</span>{/if}
  <button type="button" class="icon" onclick={() => void copy()} aria-label={copied ? t('mobile.answer.copied') : t('mobile.answer.copy')} title={t('mobile.answer.copy')}>
    {#if copied}<Check size={22} aria-hidden="true" />{:else}<Copy size={22} aria-hidden="true" />{/if}
  </button>
  <ReportAnswer {answer} {model} {where} />
</div>

<style>
  .actions {
    display: flex;
    align-items: center;
    gap: var(--space-1);
    margin-top: calc(-1 * var(--space-1));
    color: var(--text-faint);
  }

  .time {
    margin-right: var(--space-2);
    font-size: var(--text-s);
    font-variant-numeric: tabular-nums;
  }

  .icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 44px;
    height: 44px;
    padding: 0;
    border: 0;
    border-radius: var(--radius-pill);
    background: none;
    color: inherit;
  }

  .icon:active {
    background: var(--surface-2);
  }
</style>
