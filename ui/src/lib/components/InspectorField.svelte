<script lang="ts">
  import type { Snippet } from 'svelte';

  /** One labelled control of an Inspector section (ADR 0036); `tip` is the technical explanation. */
  let {
    label,
    tip,
    id,
    value,
    children,
  }: { label: string; tip?: string; id: string; value?: string; children: Snippet } = $props();
</script>

<div class="field">
  <div class="head">
    <label for={id} title={tip}>{label}</label>
    {#if value}<output for={id}>{value}</output>{/if}
  </div>
  {@render children()}
</div>

<style>
  .field {
    display: grid;
    gap: var(--space-1);
  }

  .head {
    display: flex;
    align-items: baseline;
    gap: var(--space-2);
  }

  label {
    font-weight: 600;
    white-space: nowrap;
    cursor: help;
  }

  output {
    margin-left: auto;
    font-family: var(--font-mono);
    font-size: var(--text-s);
  }

  .field :global(input[type='range']) {
    width: 100%;
    accent-color: var(--accent);
  }
</style>
