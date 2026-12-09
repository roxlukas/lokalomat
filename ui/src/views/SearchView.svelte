<script lang="ts">
  import { onMount } from 'svelte';
  import SearchIcon from '@lucide/svelte/icons/search';
  import { registeredSearchSources, type SearchHit, type SearchSource } from '../lib/edition/registry';
  import { describeError } from '../lib/feedback';
  import { t } from '../lib/i18n/index.svelte';
  import { cleanQuery } from '../lib/search';

  /** Search in the chats and (Pro) the Library, ADR 0064. Each source answers on its own. */
  interface Group {
    source: SearchSource;
    hits: SearchHit[];
    error: string;
  }

  const sources = registeredSearchSources();
  let query = $state('');
  let groups = $state<Group[]>([]);
  let busy = $state(false);
  let input: HTMLInputElement | undefined = $state();
  let timer: ReturnType<typeof setTimeout> | null = null;
  /** Answers to an older query must not overwrite the newer one. */
  let round = 0;

  let searched = $derived(cleanQuery(query) !== null);
  let found = $derived(groups.reduce((n, g) => n + g.hits.length, 0));

  onMount(() => input?.focus());

  function onInput() {
    if (timer) clearTimeout(timer);
    timer = setTimeout(() => void run(), 200);
  }

  async function run() {
    const q = cleanQuery(query);
    const mine = ++round;
    if (q === null) {
      groups = [];
      busy = false;
      return;
    }
    busy = true;
    const results = await Promise.all(
      sources.map(async (source): Promise<Group> => {
        try {
          return { source, hits: await source.search(q), error: '' };
        } catch (e) {
          return { source, hits: [], error: describeError(e) };
        }
      }),
    );
    if (mine !== round) return;
    groups = results;
    busy = false;
  }
</script>

<div class="view" role="region" aria-labelledby="search-title">
  <h1 id="search-title">{t('views.search.title')}</h1>
  <p class="muted">{t('views.search.body')}</p>

  <form class="field" role="search" onsubmit={(e) => (e.preventDefault(), void run())}>
    <SearchIcon size={18} aria-hidden="true" />
    <label class="sr-only" for="search-input">{t('views.search.title')}</label>
    <input
      id="search-input"
      type="search"
      bind:this={input}
      bind:value={query}
      oninput={onInput}
      placeholder={t('search.placeholder')}
      autocomplete="off"
    />
  </form>

  <div class="results" aria-live="polite" aria-busy={busy}>
    {#if !searched}
      <p class="muted hint">{t('search.hint')}</p>
    {:else if !busy && found === 0 && groups.every((g) => !g.error)}
      <p class="muted hint">{t('search.none')}</p>
    {/if}
    {#each groups as g (g.source.id)}
      {#if g.hits.length || g.error}
        {@const Icon = g.source.icon}
        <section aria-labelledby={`search-${g.source.id}`}>
          <h2 id={`search-${g.source.id}`}>
            <Icon size={16} aria-hidden="true" />{t(g.source.labelKey)}<span class="count">{g.hits.length}</span>
          </h2>
          {#if g.error}<p class="note note-error">{g.error}</p>{/if}
          <ul>
            {#each g.hits as hit (hit.key)}
              <li>
                <button type="button" class="hit" onclick={hit.open}>
                  <span class="title">{hit.title}</span>
                  {#if hit.detail}<span class="detail">{hit.detail}</span>{/if}
                </button>
              </li>
            {/each}
          </ul>
        </section>
      {/if}
    {/each}
  </div>
</div>

<style>
  .view {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    max-width: 900px;
    height: 100%;
    margin: 0 auto;
    padding: var(--space-6) var(--space-4) var(--space-10);
    overflow-y: auto;
  }

  h1 {
    margin: 0;
    font-size: var(--text-2xl);
  }

  .muted {
    margin: 0;
    color: var(--text-muted);
  }

  .field {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    padding: 0 var(--space-4);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-l);
    background: var(--surface);
    color: var(--text-muted);
  }

  .field:focus-within {
    border-color: var(--accent);
  }

  .field input {
    flex: 1;
    min-width: 0;
    height: 48px;
    padding: 0;
    border: 0;
    border-radius: 0;
    box-shadow: none;
    background: transparent;
    color: var(--text);
    font-size: var(--text-l);
    outline: none;
  }

  /* the whole field shows the focus (accent border) */
  .field input:focus-visible {
    outline: none;
  }

  .results {
    display: flex;
    flex-direction: column;
    gap: var(--space-5);
  }

  .hint {
    padding: var(--space-4) 0;
  }

  h2 {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    margin: 0 0 var(--space-2);
    color: var(--text-muted);
    font-size: var(--text-s);
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.04em;
  }

  .count {
    color: var(--text-faint);
    font-weight: 400;
  }

  ul {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .hit {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: var(--space-3);
    width: 100%;
    padding: var(--space-2) var(--space-3);
    border: 1px solid var(--border);
    border-radius: var(--radius-m);
    background: var(--surface);
    color: var(--text);
    text-align: left;
  }

  .hit:hover,
  .hit:focus-visible {
    border-color: var(--accent);
    background: var(--surface-2);
  }

  .title {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .detail {
    flex-shrink: 0;
    color: var(--text-faint);
    font-size: var(--text-s);
  }
</style>
