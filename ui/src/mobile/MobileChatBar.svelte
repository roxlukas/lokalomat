<script lang="ts">
  import type { Snippet } from 'svelte';
  import List from 'phosphor-svelte/lib/ListIcon';
  import Trash from 'phosphor-svelte/lib/TrashIcon';
  import X from 'phosphor-svelte/lib/XIcon';
  import { t } from '../lib/i18n/index.svelte';
  import ChatList from './ChatList.svelte';
  import { chats } from './chats.svelte';
  import { layout } from './layout.svelte';

  /**
   * The top of the phone chat (ADR 0039): the button that opens the chat list
   * (a drawer from the left), the model in the middle and the red trash button
   * that clears the open chat. On a wide screen the list stays open on the
   * left instead (ADR 0061), so there is no button for it.
   */
  let { busy = false, children }: { busy?: boolean; children?: Snippet } = $props();

  let open = $state(false);
  /** Clearing takes two taps: the first asks, the second does it. */
  let confirmClear = $state(false);
  let timer: ReturnType<typeof setTimeout> | undefined;

  // The list (drawer or side panel) keeps the open chat while an answer is written.
  $effect(() => {
    chats.busy = busy;
  });

  // The screen got wide (rotated): the side panel takes over from the drawer.
  $effect(() => {
    if (layout.wide) open = false;
  });

  function clear() {
    clearTimeout(timer);
    if (!confirmClear) {
      confirmClear = true;
      timer = setTimeout(() => (confirmClear = false), 4000);
      return;
    }
    confirmClear = false;
    chats.clear();
  }
</script>

<div class="chat-bar">
  {#if !layout.wide}
    <button
      type="button"
      class="icon-btn"
      aria-label={t('mobile.chats.open')}
      title={t('mobile.chats.open')}
      aria-expanded={open}
      onclick={() => (open = true)}
    >
      <List size={26} aria-hidden="true" />
    </button>
  {/if}
  <div class="middle">{@render children?.()}</div>
  {#if chats.messages.length}
    <button
      type="button"
      class={confirmClear ? 'btn btn-danger sure' : 'icon-btn danger'}
      aria-label={confirmClear ? t('mobile.chats.clearSure') : t('mobile.chats.clear')}
      title={t('mobile.chats.clear')}
      onclick={clear}
      disabled={busy}
    >
      <Trash size={24} aria-hidden="true" />{#if confirmClear}{t('mobile.chats.clearSure')}{/if}
    </button>
  {/if}
</div>

{#if open}
  <div class="backdrop" role="presentation" onclick={() => (open = false)}></div>
  <div class="drawer" role="dialog" aria-modal="true" aria-labelledby="chats-title">
    <header>
      <h2 id="chats-title">{t('mobile.chats.title')}</h2>
      <button type="button" class="icon-btn" aria-label={t('common.close')} title={t('common.close')} onclick={() => (open = false)}>
        <X size={22} aria-hidden="true" />
      </button>
    </header>
    <ChatList onDone={() => (open = false)} />
  </div>
{/if}

<style>
  .chat-bar {
    display: flex;
    align-items: center;
    gap: var(--space-2);
  }

  .middle {
    display: flex;
    flex: 1;
    min-width: 0;
  }

  .middle {
    justify-content: center;
  }

  .middle > :global(*) {
    min-width: 0;
    max-width: 100%;
  }

  /* The model in the middle: a rounded pill like Edge Gallery's. */
  .middle :global(.pill) {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: var(--space-2);
    min-height: 48px;
    padding: 0 var(--space-4);
    overflow: hidden;
    border: 0;
    border-radius: var(--radius-pill);
    background: var(--surface-2);
    color: var(--text);
    font-size: var(--text-m);
    font-weight: 600;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .middle :global(select.pill) {
    padding-right: var(--space-8);
  }

  .chat-bar > :global(.icon-btn),
  .chat-bar > :global(.btn) {
    min-width: 52px;
    min-height: 52px;
    border-radius: var(--radius-pill);
  }

  .chat-bar > :global(.icon-btn) {
    color: var(--text);
  }

  .chat-bar > :global(.icon-btn.danger) {
    color: var(--error);
  }

  .sure {
    padding: 0 var(--space-3);
    white-space: nowrap;
  }

  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 40;
    background: var(--overlay);
  }

  .drawer {
    position: fixed;
    top: 0;
    bottom: 0;
    left: 0;
    z-index: 41;
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    width: min(85vw, 340px);
    padding: max(var(--space-8), var(--safe-top)) var(--space-4)
      max(var(--space-4), var(--safe-bottom))
      max(var(--space-4), var(--safe-left));
    border-right: 1px solid var(--border);
    background: var(--surface);
    box-shadow: var(--shadow);
    overflow-y: auto;
    animation: slide-in var(--dur-mid) var(--ease);
  }

  @keyframes slide-in {
    from {
      transform: translateX(-100%);
    }
  }

  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  h2 {
    margin: 0;
    font-size: var(--text-l);
  }
</style>
