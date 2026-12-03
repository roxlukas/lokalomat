<script lang="ts">
  import FileHtml from 'phosphor-svelte/lib/FileHtmlIcon';
  import FileText from 'phosphor-svelte/lib/FileTextIcon';
  import { t } from '../i18n/index.svelte';
  import type { Artifact } from './artifacts';

  /** A document in an answer (ADR 0049, 0051): icon, title and kind; a tap opens it. */
  let { artifact, onOpen }: { artifact: Artifact; onOpen: (a: Artifact) => void } = $props();
</script>

<button type="button" class="chip" onclick={() => onOpen(artifact)} title={t('mobile.artifact.open')}>
  {#if artifact.type === 'html'}<FileHtml size={26} aria-hidden="true" />{:else}<FileText size={26} aria-hidden="true" />{/if}
  <span class="text">
    <span class="title">{artifact.title}</span>
    <span class="kind"
      >{t(`mobile.artifact.formats.${artifact.type}`)}{(artifact.version ?? 1) > 1
        ? ` · ${t('mobile.artifact.versionShort', { n: artifact.version ?? 1 })}`
        : ''}</span
    >
  </span>
</button>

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
    cursor: pointer;
  }

  .chip:hover,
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
