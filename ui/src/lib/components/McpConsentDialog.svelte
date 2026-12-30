<script lang="ts">
  import ShieldQuestion from '@lucide/svelte/icons/shield-question';
  import { t } from '../i18n/index.svelte';
  import { consent } from '../mcpConsent.svelte';
  import { logToApp } from '../errors';
  import { errorMessage } from '../ipc';

  /** "Zezwolić programowi …?" (ADR 0034): shown over everything, in any view and mode. */
  const request = $derived(consent.current);
  let heading = $state<HTMLElement>();

  // Move focus into the dialog when a question appears.
  $effect(() => {
    if (request) heading?.focus();
  });

  function answer(allow: boolean) {
    if (!request) return;
    consent.answer(request.id, allow).catch((e) => logToApp('error', `cannot answer the MCP question: ${errorMessage(e)}`));
  }

  function onKeydown(event: KeyboardEvent) {
    if (request && event.key === 'Escape') {
      event.preventDefault();
      answer(false);
    }
  }
</script>

<svelte:window onkeydown={onKeydown} />

{#if request}
  <div class="overlay">
    <div class="dialog" role="alertdialog" aria-modal="true" aria-labelledby="consent-title" aria-describedby="consent-body">
      <ShieldQuestion size={28} aria-hidden="true" />
      <h2 id="consent-title" tabindex="-1" bind:this={heading}>{t('consent.title', { client: request.client })}</h2>
      <p id="consent-body">{t('consent.body')}</p>
      <p class="muted small">
        {t('consent.key', { key: request.key_name })}{#if request.version}{' · '}{request.version}{/if}
      </p>
      <p class="muted small">{t('consent.hint')}</p>
      <div class="actions">
        <button type="button" class="btn" onclick={() => answer(false)}>{t('consent.deny')}</button>
        <button type="button" class="btn btn-primary" onclick={() => answer(true)}>{t('consent.allow')}</button>
      </div>
    </div>
  </div>
{/if}

<style>
  .overlay {
    position: fixed;
    inset: 0;
    display: grid;
    place-items: center;
    padding: var(--space-4);
    background: color-mix(in srgb, var(--bg) 70%, transparent);
    z-index: 200;
  }

  .dialog {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    width: min(440px, 100%);
    padding: var(--space-5);
    border: 1px solid var(--border);
    border-radius: var(--radius-l);
    background: var(--surface);
    box-shadow: var(--shadow);
  }

  h2 {
    margin: 0;
    font-size: var(--text-l, 1.15rem);
  }

  h2:focus {
    outline: none;
  }

  p {
    margin: 0;
  }

  .actions {
    display: flex;
    justify-content: flex-end;
    gap: var(--space-2);
    margin-top: var(--space-2);
  }
</style>
