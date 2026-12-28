<script lang="ts">
  import StoredImage from '../lib/components/StoredImage.svelte';
  import ToolPill from '../lib/components/ToolPill.svelte';
  import type { Turn } from './api';
  import { readImage } from './images';

  /** Around the text of an answer (ADR 0071): the tools it used above, its pictures below. */
  let { turn, part }: { turn: Turn; part: 'tools' | 'images' } = $props();
</script>

{#if part === 'tools' && turn.tools?.length}
  <div class="chat-pills">
    {#each turn.tools as use, i (i)}<ToolPill {use} />{/each}
  </div>
{:else if part === 'images' && turn.images?.length}
  <div class="chat-pills">
    {#each turn.images as img (img)}<StoredImage file={img} load={readImage} made />{/each}
  </div>
{/if}
