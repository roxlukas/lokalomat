<script lang="ts">
  import { renderMarkdown } from '../lib/markdown';
  import ArtifactChip from '../lib/artifacts/ArtifactChip.svelte';
  import ArtifactViewer from '../lib/artifacts/ArtifactViewer.svelte';
  import { segments, versionsOf, type ArtifactActions } from '../lib/artifacts/artifacts';
  import { api, describe, inApp, type Artifact } from './api';
  import { local } from './local';

  /**
   * An AI answer: Markdown text with a chip for each document the model made (ADR 0049).
   * `all` are the documents of the whole chat, for the viewer's versions (ADR 0050);
   * `onOpen` tells the chat which document the user looked at last.
   */
  let {
    content,
    artifacts = [],
    all = [],
    onOpen,
  }: { content: string; artifacts?: Artifact[]; all?: Artifact[]; onOpen?: (a: Artifact) => void } = $props();

  let open = $state<Artifact | null>(null);
  const parts = $derived(artifacts.length ? segments(content, artifacts) : null);
  /** The phone saves through the system dialog and prints through Android (ADR 0049). */
  const actions: ArtifactActions = inApp
    ? { saveText: api.saveText, printPdf: local.printPdf, run: local.runArtifact, describe }
    : { describe };

  function show(a: Artifact) {
    open = a;
    onOpen?.(a);
  }
</script>

{#if parts}
  {#each parts as part, i (i)}
    {#if part.kind === 'text'}
      <!-- eslint-disable-next-line svelte/no-at-html-tags -- sanitised by renderMarkdown (DOMPurify) -->
      {@html renderMarkdown(part.text)}
    {:else}
      <ArtifactChip artifact={part.artifact} onOpen={show} />
    {/if}
  {/each}
{:else}
  <!-- eslint-disable-next-line svelte/no-at-html-tags -- sanitised by renderMarkdown (DOMPurify) -->
  {@html renderMarkdown(content)}
{/if}

{#if open}
  <ArtifactViewer artifact={open} versions={versionsOf(all, open)} {actions} onClose={() => (open = null)} />
{/if}
