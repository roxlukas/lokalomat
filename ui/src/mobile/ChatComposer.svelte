<script lang="ts">
  import type { Snippet } from 'svelte';
  import PaperPlaneRight from 'phosphor-svelte/lib/PaperPlaneRightIcon';
  import Stop from 'phosphor-svelte/lib/StopIcon';
  import X from 'phosphor-svelte/lib/XIcon';
  import SeasonalEdge from '../lib/components/SeasonalEdge.svelte';
  import { t } from '../lib/i18n/index.svelte';
  import { phone } from './phone.svelte';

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
    images = [],
    onRemoveImage,
  }: {
    value?: string;
    /** The answer is being written: the stop button replaces send. */
    answering?: boolean;
    disabled?: boolean;
    stopLabel: string;
    onSend: () => void;
    onStop: () => void;
    tools?: Snippet;
    /** Images waiting to go with the message (ADR 0054), as `data:` URIs. */
    images?: string[];
    onRemoveImage?: (index: number) => void;
  } = $props();
</script>

<form class="composer" onsubmit={(e) => (e.preventDefault(), onSend())}>
  {#if phone.seasonal}<SeasonalEdge />{/if}
  {#if images.length}
    <ul class="attachments" aria-label={t('chat.image.attached')}>
      {#each images as uri, i (i)}
        <li>
          <img src={uri} alt={t('chat.image.alt', { n: i + 1 })} />
          <button type="button" class="remove" aria-label={t('chat.image.remove', { n: i + 1 })} onclick={() => onRemoveImage?.(i)}>
            <X size={14} weight="bold" aria-hidden="true" />
          </button>
        </li>
      {/each}
    </ul>
  {/if}
  <textarea rows="2" bind:value placeholder={t('mobile.chat.placeholder')} aria-label={t('mobile.chat.placeholder')}></textarea>
  <div class="row">
    <div class="tools">{@render tools?.()}</div>
    {#if answering}
      <button type="button" class="round stop" onclick={onStop} aria-label={stopLabel} title={stopLabel}>
        <Stop size={24} weight="fill" aria-hidden="true" />
      </button>
    {:else}
      <button type="submit" class="round send" disabled={disabled || (!value.trim() && !images.length)} aria-label={t('mobile.send')} title={t('mobile.send')}>
        <PaperPlaneRight size={26} weight="fill" aria-hidden="true" />
      </button>
    {/if}
  </div>
</form>

<style>
  .composer {
    /* Holds the seasonal decoration (ADR 0065): its frost sits under the text. */
    position: relative;
    isolation: isolate;
    display: grid;
    gap: var(--space-2);
    padding: var(--space-3) var(--space-3) var(--space-3) var(--space-4);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-xl);
    background: var(--surface);
  }

  .attachments {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2);
    margin: 0;
    padding: var(--space-1) 0 0;
    list-style: none;
  }

  .attachments li {
    position: relative;
  }

  .attachments img {
    display: block;
    width: 64px;
    height: 64px;
    object-fit: cover;
    border: 1px solid var(--border);
    border-radius: var(--radius-m);
  }

  .attachments .remove {
    position: absolute;
    top: -8px;
    right: -8px;
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    padding: 0;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-pill);
    background: var(--surface);
    color: var(--text);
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
    /* Solid, the box's own colour: the seasonal frost (ADR 0065) must not show through. */
    background: var(--surface);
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

  /* Faded with solid colours, not opacity, so nothing shows through. */
  .send:disabled {
    border-color: color-mix(in srgb, var(--accent) 40%, var(--surface));
    background: color-mix(in srgb, var(--accent) 40%, var(--surface));
    color: color-mix(in srgb, var(--accent-contrast) 40%, var(--surface));
  }

  .stop {
    border-color: var(--error);
    background: var(--error-bg);
    color: var(--error);
  }
</style>
