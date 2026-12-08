<script lang="ts">
  import Plus from 'phosphor-svelte/lib/PlusIcon';
  import Trash from 'phosphor-svelte/lib/TrashIcon';
  import { getLocale, t } from '../lib/i18n/index.svelte';
  import { chats } from './chats.svelte';

  /**
   * The list of chats kept on the device (ADR 0039): in the drawer on a phone,
   * in the side panel on a wide screen (ADR 0061). `onDone` closes the drawer.
   */
  let { onDone }: { onDone?: () => void } = $props();

  /** Deleting takes two taps: the first asks, the second does it. */
  let confirmDelete = $state('');
  let timer: ReturnType<typeof setTimeout> | undefined;

  function remove(id: string) {
    clearTimeout(timer);
    if (confirmDelete !== id) {
      confirmDelete = id;
      timer = setTimeout(() => (confirmDelete = ''), 4000);
      return;
    }
    confirmDelete = '';
    chats.remove(id);
  }

  function pick(id: string) {
    chats.open(id);
    chats.picked++;
    onDone?.();
  }

  function startNew() {
    chats.startNew();
    chats.picked++;
    onDone?.();
  }

  function day(ms: number): string {
    return new Date(ms).toLocaleDateString(getLocale(), { day: 'numeric', month: 'short' });
  }
</script>

<button type="button" class="btn btn-primary new" onclick={startNew} disabled={chats.busy}>
  <Plus size={20} aria-hidden="true" />{t('mobile.chats.new')}
</button>
{#if chats.list.length === 0}
  <p class="empty">{t('mobile.chats.empty')}</p>
{:else}
  <ul>
    {#each chats.list as c (c.id)}
      <li class:current={c.id === chats.currentId}>
        <button
          type="button"
          class="pick"
          onclick={() => pick(c.id)}
          disabled={chats.busy}
          aria-current={c.id === chats.currentId ? 'true' : undefined}
        >
          <span class="title">{c.title || t('chat.sessions.untitled')}</span>
          <span class="when">{day(c.updated)}</span>
        </button>
        <button
          type="button"
          class={confirmDelete === c.id ? 'btn btn-danger sure' : 'icon-btn danger'}
          aria-label={confirmDelete === c.id ? t('mobile.chats.deleteSure') : t('mobile.chats.delete')}
          title={t('mobile.chats.delete')}
          onclick={() => remove(c.id)}
          disabled={chats.busy && c.id === chats.currentId}
        >
          <Trash size={20} aria-hidden="true" />{#if confirmDelete === c.id}{t('mobile.chats.deleteSure')}{/if}
        </button>
      </li>
    {/each}
  </ul>
{/if}

<style>
  .new {
    justify-content: center;
    min-height: 52px;
  }

  ul {
    display: grid;
    gap: 2px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  li {
    display: flex;
    align-items: center;
    gap: var(--space-1);
    border-radius: var(--radius-m);
  }

  li.current {
    background: var(--surface-2);
  }

  .pick {
    display: grid;
    flex: 1;
    min-width: 0;
    min-height: 52px;
    padding: var(--space-2) var(--space-3);
    border: 0;
    background: none;
    color: var(--text);
    text-align: left;
  }

  .title {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .when {
    color: var(--text-faint);
    font-size: var(--text-xs);
  }

  li :global(.icon-btn),
  li :global(.btn) {
    min-width: 48px;
    min-height: 48px;
  }

  li :global(.icon-btn.danger) {
    color: var(--error);
  }

  .sure {
    padding: 0 var(--space-3);
    white-space: nowrap;
  }

  .empty {
    color: var(--text-muted);
    font-size: var(--text-s);
  }
</style>
