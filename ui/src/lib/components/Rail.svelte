<script lang="ts">
  import ChevronsLeft from '@lucide/svelte/icons/chevrons-left';
  import ChevronsRight from '@lucide/svelte/icons/chevrons-right';
  import ChevronDown from '@lucide/svelte/icons/chevron-down';
  import { t } from '../i18n/index.svelte';
  import { router } from '../router.svelte';
  import { rail } from '../rail.svelte';
  import { entryActive, menuEntries, visibleModes, visibleViews, type MenuEntry } from '../views';
  import { findView } from '../edition/registry';
  import ViewHost from './ViewHost.svelte';
  import { settings } from '../settings.svelte';
  import { openMode, workshop } from '../workshop.svelte';
  import SessionDrawer from './SessionDrawer.svelte';

  let expanded = $derived(rail.expanded);
  /** A view with its own list (Pro automations) shows it here instead of the chats. */
  let panel = $derived(findView(router.current)?.rail);
  let nav: HTMLElement | undefined = $state();
  let menu: HTMLElement | undefined = $state();
  /** The menu does not fit in its half of the sidebar: the arrow shows the rest (ADR 0064). */
  let overflows = $state(false);

  let top = $derived(menuEntries(settings.value.expert));
  let bottom = $derived(visibleViews(settings.value.expert).filter((v) => v.bottom && !v.hidden));

  /** Height of whole entries that fit in half the sidebar: no entry is cut in half. */
  let fit = $state<number | null>(null);

  $effect(() => {
    if (!menu || !nav || !expanded) return;
    const list = menu;
    const rail = nav;
    const measure = () => {
      const first = list.firstElementChild as HTMLElement | null;
      if (!first) return;
      const gap = parseFloat(getComputedStyle(list).rowGap) || 0;
      const step = first.offsetHeight + gap;
      const count = Math.max(1, Math.floor((rail.clientHeight / 2 + gap) / step));
      fit = count * step - gap;
      overflows = list.scrollHeight > fit + 1;
    };
    const observer = new ResizeObserver(measure);
    observer.observe(rail);
    observer.observe(list);
    measure();
    return () => observer.disconnect();
  });

  function key(entry: MenuEntry): string {
    return entry.kind === 'view' ? `v:${entry.view.id}` : `m:${entry.mode.id}`;
  }

  function label(entry: MenuEntry): string {
    return entry.kind === 'view' ? t(entry.view.labelKey) : t(`workshop.modes.${entry.mode.id}`);
  }

  /** Alt+1…9 switches the Workshop mode (PRD §9.3 V2); numbers follow the modes in the menu. */
  function modeKey(id: string): string | undefined {
    const i = visibleModes(settings.value.expert).findIndex((m) => m.id === id);
    return i >= 0 && i < 9 ? `Alt+${i + 1}` : undefined;
  }

  function open(entry: MenuEntry): void {
    if (entry.kind === 'view') router.go(entry.view.id);
    else openMode(entry.mode.id);
  }

  // Roving focus with arrow keys across all rail buttons.
  function onKeydown(event: KeyboardEvent) {
    if (!nav) return;
    const buttons = Array.from(nav.querySelectorAll<HTMLButtonElement>('button[data-nav]'));
    const index = buttons.indexOf(document.activeElement as HTMLButtonElement);
    if (index < 0) return;
    let next = index;
    if (event.key === 'ArrowDown') next = (index + 1) % buttons.length;
    else if (event.key === 'ArrowUp') next = (index - 1 + buttons.length) % buttons.length;
    else if (event.key === 'Home') next = 0;
    else if (event.key === 'End') next = buttons.length - 1;
    else return;
    event.preventDefault();
    buttons[next]?.focus();
  }
</script>

{#snippet item(entry: MenuEntry)}
  {@const active = entryActive(entry, router.current, workshop.mode)}
  {@const text = label(entry)}
  {@const Icon = entry.kind === 'view' ? entry.view.icon : entry.mode.icon}
  <li>
    <button
      type="button"
      data-nav
      class="rail-item"
      class:active
      aria-current={active ? 'page' : undefined}
      aria-label={expanded ? undefined : text}
      data-tip={expanded ? undefined : text}
      aria-keyshortcuts={entry.kind === 'mode' ? modeKey(entry.mode.id) : undefined}
      onclick={() => open(entry)}
      onkeydown={onKeydown}
    >
      <!-- Phosphor icons (the modes) fill when active; Lucide ones (the views) take no weight. -->
      {#if entry.kind === 'mode' && Icon}<Icon size={20} weight={active ? 'fill' : 'regular'} aria-hidden="true" />
      {:else if Icon}<Icon size={20} aria-hidden="true" />{/if}
      {#if expanded}<span class="label">{text}</span>{/if}
    </button>
  </li>
{/snippet}

<nav class="rail" class:expanded aria-label={t('nav.label')} bind:this={nav}>
  <ul
    class="group menu"
    class:open={rail.menuOpen}
    id="rail-menu"
    bind:this={menu}
    style:max-height={expanded && !rail.menuOpen && fit !== null ? `${fit}px` : undefined}
  >
    {#each top as entry (key(entry))}{@render item(entry)}{/each}
  </ul>
  {#if expanded && (overflows || rail.menuOpen)}
    <button
      type="button"
      class="more"
      class:open={rail.menuOpen}
      aria-expanded={rail.menuOpen}
      aria-controls="rail-menu"
      aria-label={rail.menuOpen ? t('nav.less') : t('nav.more')}
      title={rail.menuOpen ? t('nav.less') : t('nav.more')}
      onclick={() => rail.toggleMenu()}
    >
      <ChevronDown size={18} aria-hidden="true" />
    </button>
  {/if}
  {#if expanded}
    <div class="sessions">
      {#if panel}{#key panel}<ViewHost load={panel} />{/key}{:else}<SessionDrawer />{/if}
    </div>
  {/if}
  <ul class="group bottom">
    {#each bottom as view (view.id)}{@render item({ kind: 'view', view })}{/each}
    <li>
      <button
        type="button"
        class="rail-item toggle"
        aria-expanded={expanded}
        aria-label={expanded ? t('nav.collapse') : t('nav.expand')}
        data-tip={expanded ? undefined : t('nav.expand')}
        onclick={() => rail.toggle()}
      >
        {#if expanded}
          <ChevronsLeft size={18} aria-hidden="true" />
          <span class="label">{t('nav.collapse')}</span>
        {:else}
          <ChevronsRight size={18} aria-hidden="true" />
        {/if}
      </button>
    </li>
  </ul>
</nav>

<style>
  .rail {
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    flex-shrink: 0;
    width: var(--rail-w);
    padding: var(--space-2);
    border-right: 1px solid var(--border);
    background: var(--surface);
    transition: width var(--dur-mid) var(--ease);
    overflow-y: auto;
    overflow-x: visible;
  }

  /* expanded: the chat list fills the space between the views and Settings */
  .rail.expanded {
    justify-content: flex-start;
    overflow-y: hidden;
  }

  /* expanded: the menu takes at most half the height, the chats the rest;
     the arrow under it shows the whole menu (ADR 0064) */
  .rail.expanded .menu {
    flex: 0 1 auto;
    max-height: 50%;
    min-height: 0;
    overflow: hidden;
  }

  .rail.expanded .menu.open {
    max-height: none;
    overflow-y: auto;
  }

  .more {
    display: flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
    width: 100%;
    height: 24px;
    margin-top: var(--space-1);
    border: 0;
    border-radius: var(--radius-s);
    background: transparent;
    color: var(--text-faint);
  }

  .more:hover {
    background: var(--surface-2);
    color: var(--text);
  }

  .more :global(svg) {
    transition: transform var(--dur-mid) var(--ease);
  }

  .more.open :global(svg) {
    transform: rotate(180deg);
  }

  .sessions {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-height: 120px;
    margin: var(--space-2) calc(-1 * var(--space-2)) 0;
    overflow-y: auto;
    border-top: 1px solid var(--border);
  }

  .rail.expanded .bottom {
    margin: 0 calc(-1 * var(--space-2));
    padding: var(--space-2) var(--space-2) 0;
    border-top: 1px solid var(--border);
  }

  .rail.expanded {
    width: var(--rail-w-expanded);
  }

  .group {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .rail-item {
    position: relative;
    display: flex;
    align-items: center;
    gap: var(--space-3);
    width: 100%;
    min-height: 42px;
    padding: 0 var(--space-3);
    border: 0;
    border-radius: var(--radius-m);
    background: transparent;
    color: var(--text-muted);
    text-align: left;
    white-space: nowrap;
  }

  .rail-item:hover {
    background: var(--surface-2);
    color: var(--text);
  }

  .rail-item.active {
    background: var(--surface-3);
    color: var(--text);
  }

  .rail-item.active::before {
    content: '';
    position: absolute;
    left: -8px;
    top: 10px;
    bottom: 10px;
    width: 3px;
    border-radius: 0 3px 3px 0;
    background: var(--accent);
  }

  .toggle {
    color: var(--text-faint);
  }

  .label {
    font-size: var(--text-m);
    overflow: hidden;
    text-overflow: ellipsis;
  }

  /* tooltip for the collapsed rail, shown on hover and keyboard focus */
  .rail-item[data-tip]:hover::after,
  .rail-item[data-tip]:focus-visible::after {
    content: attr(data-tip);
    position: fixed;
    margin-left: calc(var(--rail-w) - var(--space-2));
    padding: var(--space-1) var(--space-2);
    border-radius: var(--radius-s);
    background: var(--accent);
    color: var(--accent-contrast);
    font-size: var(--text-s);
    pointer-events: none;
    z-index: 20;
  }

  /* narrow window: the expanded sidebar slides over the content */
  @media (max-width: 640px) {
    .rail.expanded {
      position: relative;
      z-index: 20;
      margin-right: calc(var(--rail-w) - var(--rail-w-expanded));
      box-shadow: var(--shadow);
    }
  }
</style>
