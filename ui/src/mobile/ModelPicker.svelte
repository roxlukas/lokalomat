<script lang="ts">
  import { t } from '../lib/i18n/index.svelte';
  import { readLocal, writeLocal } from '../lib/storage';
  import { api, type Mode, type ModelOption } from './api';
  import { phone } from './phone.svelte';

  /**
   * Which installed model of the computer runs this mode. The choice is kept
   * on the phone; "" means the computer's default model.
   */
  let {
    mode,
    value = $bindable(''),
    compact = false,
    vision = $bindable(false),
  }: {
    mode: Mode;
    value?: string;
    compact?: boolean;
    /** Out: the chosen model (or the default) sees images (ADR 0054). */
    vision?: boolean;
  } = $props();

  let options = $state<ModelOption[]>([]);
  const key = () => `lokalsi.mobile.model.${mode}`;

  $effect(() => {
    const m = mode;
    // Load again once the computer answers: a list asked for before the link was up came back empty.
    void phone.link;
    value = readLocal<string>(key(), '');
    api
      .models(m)
      .then((list) => {
        options = list;
        // A model removed on the computer falls back to the default.
        if (value && !list.some((o) => o.id === value)) value = '';
      })
      .catch(() => (options = []));
  });

  function pick(id: string) {
    value = id;
    writeLocal(key(), id);
  }

  const fallback = $derived(options.find((o) => o.default)?.name ?? '');

  $effect(() => {
    const chosen = options.find((o) => (value ? o.id === value : o.default)) ?? (value ? undefined : options[0]);
    vision = chosen?.vision === true;
  });
</script>

{#if compact}
  <!-- the chat bar (ADR 0039): the model as a pill, no label above it -->
  {#if options.length > 1}
    <select class="pill" {value} onchange={(e) => pick(e.currentTarget.value)} aria-label={t('mobile.model.label')}>
      <option value="">{fallback ? t('mobile.model.default', { name: fallback }) : t('mobile.model.auto')}</option>
      {#each options as o (o.id)}<option value={o.id}>{o.name}</option>{/each}
    </select>
  {:else if options[0]}
    <span class="pill">{options[0].name}</span>
  {/if}
{:else if options.length > 1}
  <label class="picker">
    <span class="small muted">{t('mobile.model.label')}</span>
    <select {value} onchange={(e) => pick(e.currentTarget.value)}>
      <option value="">{fallback ? t('mobile.model.default', { name: fallback }) : t('mobile.model.auto')}</option>
      {#each options as o (o.id)}<option value={o.id}>{o.name}</option>{/each}
    </select>
  </label>
{:else if options[0]}
  <p class="small muted one">{t('mobile.model.only', { name: options[0].name })}</p>
{/if}

<style>
  .picker {
    display: grid;
    gap: var(--space-1);
  }

  .picker select {
    width: 100%;
  }

  .small {
    font-size: var(--text-s);
  }

  .muted {
    color: var(--text-muted);
  }

  .one {
    margin: 0;
  }
</style>
