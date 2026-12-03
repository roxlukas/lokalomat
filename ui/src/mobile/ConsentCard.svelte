<script lang="ts">
  import { t } from '../lib/i18n/index.svelte';
  import { consent } from './consent.svelte';

  /** "Pozwól / Nie pozwalaj" for a tool of the computer with the "Ask" policy (ADR 0051). */
  const p = $derived(consent.pending);
  const tool = $derived(p ? p.tool.name.split('__').slice(1).join('__') || p.tool.name : '');
</script>

{#if p}
  <div class="consent" role="alertdialog" aria-labelledby="consent-title">
    <p id="consent-title" class="title">{t('mobile.consent.title')}</p>
    <p class="what"><strong>{tool}</strong> · {p.tool.server}</p>
    {#if p.tool.remote}<p class="small muted">{t('mobile.consent.remote')}</p>{/if}
    <details>
      <summary class="small muted">{t('mobile.consent.details')}</summary>
      <pre>{p.args}</pre>
    </details>
    <div class="actions">
      <button type="button" class="btn" onclick={() => consent.answer(false)}>{t('mobile.consent.deny')}</button>
      <button type="button" class="btn btn-primary" onclick={() => consent.answer(true)}>{t('mobile.consent.allow')}</button>
    </div>
  </div>
{/if}

<style>
  .consent {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    margin: var(--space-2) 0;
    padding: var(--space-3);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-l);
    background: var(--surface);
  }

  .title {
    font-weight: 600;
  }

  .what {
    overflow-wrap: anywhere;
  }

  pre {
    max-height: 160px;
    overflow: auto;
    font-size: var(--text-xs);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .actions {
    display: flex;
    justify-content: flex-end;
    gap: var(--space-2);
  }
</style>
