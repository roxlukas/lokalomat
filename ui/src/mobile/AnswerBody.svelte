<script lang="ts">
  import FileHtml from 'phosphor-svelte/lib/FileHtmlIcon';
  import FileText from 'phosphor-svelte/lib/FileTextIcon';
  import { t } from '../lib/i18n/index.svelte';
  import { renderMarkdown } from '../lib/markdown';
  import type { Artifact } from './api';
  import { segments } from './artifacts';
  import ArtifactViewer from './ArtifactViewer.svelte';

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
</script>

{#if parts}
  {#each parts as part, i (i)}
    {#if part.kind === 'text'}
      <!-- eslint-disable-next-line svelte/no-at-html-tags -- sanitised by renderMarkdown (DOMPurify) -->
      {@html renderMarkdown(part.text)}
    {:else}
      <button
        type="button"
        class="chip"
        onclick={() => {
          open = part.artifact;
          onOpen?.(part.artifact);
        }}
        title={t('mobile.artifact.open')}
      >
        {#if part.artifact.type === 'html'}<FileHtml size={26} aria-hidden="true" />{:else}<FileText size={26} aria-hidden="true" />{/if}
        <span class="text">
          <span class="title">{part.artifact.title}</span>
          <span class="kind"
            >{t(`mobile.artifact.formats.${part.artifact.type}`)}{(part.artifact.version ?? 1) > 1
              ? ` · ${t('mobile.artifact.versionShort', { n: part.artifact.version ?? 1 })}`
              : ''}</span
          >
        </span>
      </button>
    {/if}
  {/each}
{:else}
  <!-- eslint-disable-next-line svelte/no-at-html-tags -- sanitised by renderMarkdown (DOMPurify) -->
  {@html renderMarkdown(content)}
{/if}

{#if open}
  {@const id = open.id}
  <ArtifactViewer
    artifact={open}
    versions={id ? all.filter((a) => a.id === id).sort((a, b) => (a.version ?? 1) - (b.version ?? 1)) : []}
    onClose={() => (open = null)}
  />
{/if}

<style>
  .chip {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    width: 100%;
    max-width: 22rem;
    min-height: 56px;
    margin: var(--space-2) 0;
    padding: var(--space-2) var(--space-3);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-m);
    background: var(--surface);
    color: var(--accent);
    text-align: left;
  }

  .chip:active {
    background: var(--surface-2);
  }

  .text {
    display: grid;
    min-width: 0;
  }

  .title {
    overflow: hidden;
    color: var(--text);
    font-weight: 600;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .kind {
    color: var(--text-muted);
    font-size: var(--text-s);
  }
</style>
