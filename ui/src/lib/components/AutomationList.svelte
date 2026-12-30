<script lang="ts">
  import Plus from '@lucide/svelte/icons/plus';
  import { t } from '../i18n/index.svelte';
  import { rail } from '../rail.svelte';
  import { settings } from '../settings.svelte';
  import { automations, type OpenRequest } from '../automations.svelte';
  import { isInput, needsExpert } from '../automation';

  /**
   * Templates and saved automations. It sits in the expanded sidebar (ADR 0062 of the
   * free repo) and in the Automations view while the sidebar is collapsed; the editor
   * opens what is picked here through `automations.request`.
   */
  let expert = $derived(settings.value.expert);
  let templates = $derived(automations.templates.filter((a) => expert || !needsExpert(a.graph)));

  $effect(() => {
    if (!automations.loaded) void automations.load();
  });

  function ask(request: OpenRequest) {
    automations.request = request;
    // On a narrow window the sidebar covers the editor: get it out of the way.
    if (window.matchMedia('(max-width: 640px)').matches && rail.expanded) rail.toggle();
  }
</script>

<div class="automation-list" role="navigation" aria-label={t('pipelines.listLabel')}>
  <button type="button" class="btn new" onclick={() => ask({ kind: 'new' })}>
    <Plus size={16} aria-hidden="true" />{t('pipelines.new')}
  </button>

  <h2>{t('pipelines.templatesTitle')}</h2>
  <ul>
    {#each templates as a (a.template)}
      {@const active = automations.current?.id == null && automations.current?.template === a.template}
      <li>
        <button type="button" class="item" class:active aria-current={active ? 'true' : undefined}
          onclick={() => ask({ kind: 'template', automation: a })}>
          <span class="name">{a.name}</span>
          <span class="hint">{t(`pipelines.templates.${a.template}`)}</span>
        </button>
      </li>
    {/each}
  </ul>

  <h2>{t('pipelines.mineTitle')}</h2>
  {#if automations.saved.length === 0}
    <p class="empty">{t('pipelines.mineEmpty')}</p>
  {:else}
    <ul>
      {#each automations.saved as a (a.id)}
        {@const active = automations.current?.id === a.id}
        <li>
          <button type="button" class="item" class:active aria-current={active ? 'true' : undefined}
            onclick={() => ask({ kind: 'saved', automation: a })}>
            <span class="name">{a.name}</span>
            <span class="hint">{t('pipelines.stepCount', { count: a.graph.nodes.filter((n) => !isInput(n.kind)).length })}</span>
          </button>
        </li>
      {/each}
    </ul>
  {/if}
</div>

<style>
  .automation-list {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    padding: var(--space-3);
  }

  .new {
    justify-content: center;
  }

  h2 {
    margin: var(--space-2) 0 0;
    padding: 0 var(--space-2);
    color: var(--text-faint);
    font-size: var(--text-xs);
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
  }

  ul {
    display: flex;
    flex-direction: column;
    gap: 2px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .item {
    display: flex;
    flex-direction: column;
    width: 100%;
    padding: var(--space-2);
    border: 0;
    border-radius: var(--radius-s);
    background: none;
    color: var(--text);
    text-align: left;
  }

  .item:hover,
  .item.active {
    background: var(--surface-2);
  }

  .item.active {
    box-shadow: inset 2px 0 0 var(--accent);
  }

  .name,
  .hint {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .name {
    font-size: var(--text-s);
  }

  .hint {
    color: var(--text-faint);
    font-size: var(--text-xs);
  }

  .empty {
    padding: 0 var(--space-2);
    color: var(--text-muted);
    font-size: var(--text-s);
  }

  /* The highlighted row is darker or lighter than the muted grey allows (WCAG AA). */
  .item.active .hint {
    color: inherit;
  }
</style>
