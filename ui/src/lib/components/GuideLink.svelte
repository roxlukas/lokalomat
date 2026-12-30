<script lang="ts">
  import BookOpen from '@lucide/svelte/icons/book-open';
  import { getLocale, t } from '../i18n/index.svelte';
  import { openExternal } from '../external';
  import { GUIDES, guidesShown, type GuideId } from '../guides';
  import { settings } from '../settings.svelte';

  // One quiet line with a guide that fits the place (ADR 0076).
  let { guide }: { guide: GuideId } = $props();
</script>

{#if guidesShown(getLocale(), settings.value.guides)}
  <a class="guide" href={GUIDES[guide]} target="_blank" rel="noopener" onclick={(e) => openExternal(e, GUIDES[guide])}>
    <BookOpen size={14} aria-hidden="true" />{t(`guides.${guide}`)}
  </a>
{/if}

<style>
  .guide {
    display: inline-flex;
    gap: 6px;
    align-items: center;
    width: fit-content;
    color: var(--text-muted);
    font-size: var(--text-s);
  }

  .guide:hover {
    color: var(--text);
  }
</style>
