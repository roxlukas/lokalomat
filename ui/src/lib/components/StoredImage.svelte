<script lang="ts" module>
  import { ipc } from '../ipc';

  const cache = new Map<string, Promise<string>>();
  /** Read once per file. */
  function chatImageUri(name: string): Promise<string> {
    let uri = cache.get(name);
    if (!uri) {
      uri = ipc.getChatImage(name);
      uri.catch(() => cache.delete(name));
      cache.set(name, uri);
    }
    return uri;
  }
</script>

<script lang="ts">
  /** An image of a chat message: attached by the user (ADR 0054) or made by the model (ADR 0071); a click shows it larger. */
  import { t } from '../i18n/index.svelte';

  /** `load` reads the stored image; the phone passes its own (ADR 0054). `made`: a picture the model made, shown bigger. */
  let { file, load = chatImageUri, made = false }: { file: string; load?: (file: string) => Promise<string>; made?: boolean } = $props();
  let src = $state<string | null>(null);
  let failed = $state(false);
  let big = $state(false);

  $effect(() => {
    let live = true;
    failed = false;
    load(file).then(
      (uri) => live && (src = uri),
      () => live && (failed = true),
    );
    return () => {
      live = false;
    };
  });
</script>

{#if src}
  <button type="button" class="image" class:made class:big aria-pressed={big} title={t('chat.image.zoom')} onclick={() => (big = !big)}>
    <img {src} alt={t(made ? 'chat.image.made' : 'chat.image.sent')} />
  </button>
{:else if failed}
  <span class="missing">{t('chat.image.missing')}</span>
{/if}

<style>
  .image {
    display: block;
    padding: 0;
    border: 1px solid var(--border);
    border-radius: var(--radius-m);
    background: none;
    overflow: hidden;
    cursor: zoom-in;
  }

  .image img {
    display: block;
    max-width: 160px;
    max-height: 160px;
    object-fit: cover;
  }

  .image.made img {
    max-width: min(100%, 360px);
    max-height: 360px;
  }

  .image.big {
    cursor: zoom-out;
  }

  .image.big img {
    max-width: 100%;
    max-height: 70vh;
    object-fit: contain;
  }

  .image:focus-visible {
    outline: 2px solid var(--focus);
  }

  .missing {
    color: var(--text-faint);
    font-size: var(--text-xs);
  }
</style>
