<script lang="ts">
  import ChevronDown from '@lucide/svelte/icons/chevron-down';
  import type { Component, Snippet } from 'svelte';
  import { readLocal, writeLocal } from '../storage';

  /** A collapsible group of Inspector settings (ADR 0044); its open state is remembered. */
  let {
    id,
    title,
    icon: Icon,
    open: openByDefault = true,
    children,
  }: {
    /** Stable key for the remembered open state. */
    id: string;
    title: string;
    icon?: Component<{ size?: number; 'aria-hidden'?: boolean | 'true' | 'false' }>;
    open?: boolean;
    children: Snippet;
  } = $props();

  const storageKey = $derived(`lokalsi.inspector-section.${id}`);
  // svelte-ignore state_referenced_locally
  let open = $state(readLocal(`lokalsi.inspector-section.${id}`, openByDefault));

  function toggle() {
    open = !open;
    writeLocal(storageKey, open);
  }
</script>

<section class="section">
  <h3>
    <button type="button" aria-expanded={open} aria-controls={`section-${id}`} onclick={toggle}>
      {#if Icon}<Icon size={16} aria-hidden="true" />{/if}
      <span>{title}</span>
      <ChevronDown size={16} aria-hidden="true" class={open ? 'chevron open' : 'chevron'} />
    </button>
  </h3>
  <div id={`section-${id}`} class="body" hidden={!open}>
    {@render children()}
  </div>
</section>

<style>
  .section {
    margin: 0 calc(-1 * var(--space-5));
    padding: 0 var(--space-5);
    border-top: 1px solid var(--border);
  }

  h3 {
    margin: 0;
    font-size: var(--text-m);
  }

  button {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    width: 100%;
    padding: var(--space-3) 0;
    border: 0;
    background: none;
    color: var(--text);
    font: inherit;
    font-weight: 600;
    text-align: left;
    cursor: pointer;
  }

  button span {
    flex: 1;
  }

  button :global(.chevron) {
    color: var(--text-muted);
    transform: rotate(-90deg);
    transition: transform var(--dur-fast) var(--ease);
  }

  button :global(.chevron.open) {
    transform: none;
  }

  .body {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: var(--space-4);
    padding-bottom: var(--space-4);
  }

  .body[hidden] {
    display: none;
  }
</style>
