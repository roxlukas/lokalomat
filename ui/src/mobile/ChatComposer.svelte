<script lang="ts">
  import type { Snippet } from 'svelte';
  import PaperPlaneRight from 'phosphor-svelte/lib/PaperPlaneRightIcon';
  import Stop from 'phosphor-svelte/lib/StopIcon';
  import { t } from '../lib/i18n/index.svelte';

  /**
   * The input of the phone chat: one rounded box with the text on top and a row of
   * round buttons under it (`tools` on the left, send or stop on the right).
   */
  let {
    value = $bindable(''),
    answering = false,
    disabled = false,
    stopLabel,
    onSend,
    onStop,
    tools,
  }: {
    value?: string;
    /** The answer is being written: the stop button replaces send. */
    answering?: boolean;
    disabled?: boolean;
    stopLabel: string;
    onSend: () => void;
    onStop: () => void;
    tools?: Snippet;
  } = $props();
</script>

<form class="composer" onsubmit={(e) => (e.preventDefault(), onSend())}>
  <textarea rows="2" bind:value placeholder={t('mobile.chat.placeholder')} aria-label={t('mobile.chat.placeholder')}></textarea>
  <div class="row">
    <div class="tools">{@render tools?.()}</div>
    {#if answering}
      <button type="button" class="round stop" onclick={onStop} aria-label={stopLabel} title={stopLabel}>
        <Stop size={24} weight="fill" aria-hidden="true" />
      </button>
    {:else}
      <button type="submit" class="round send" disabled={disabled || !value.trim()} aria-label={t('mobile.send')} title={t('mobile.send')}>
        <PaperPlaneRight size={26} weight="fill" aria-hidden="true" />
      </button>
    {/if}
  </div>
</form>

<style>
  .composer {
    display: grid;
    gap: var(--space-2);
    padding: var(--space-3) var(--space-3) var(--space-3) var(--space-4);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-xl);
    background: var(--surface);
  }

  .composer:focus-within {
    border-color: var(--accent);
  }

  textarea {
    width: 100%;
    min-height: 2lh;
    max-height: 35vh;
    padding: var(--space-1) 0;
    border: 0;
    outline: none;
    background: transparent;
    box-shadow: none;
    color: var(--text);
    font-size: var(--text-l);
    line-height: 1.4;
    resize: none;
    field-sizing: content;
  }

  .row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
  }

  .tools {
    display: flex;
    align-items: center;
    gap: var(--space-2);
  }

  /* Round buttons like Edge Gallery's; the tools snippet uses the same class. */
  .composer :global(.round) {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 52px;
    height: 52px;
    padding: 0;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-pill);
    background: transparent;
    color: var(--text);
  }

  .composer :global(.round[aria-pressed='true']) {
    border-color: var(--accent);
    background: var(--accent-soft);
    color: var(--accent);
  }

  .send {
    border-color: var(--accent);
    background: var(--accent);
    color: var(--accent-contrast);
  }

  .send:disabled {
    opacity: 0.4;
  }

  .stop {
    border-color: var(--error);
    background: var(--error-bg);
    color: var(--error);
  }
</style>
