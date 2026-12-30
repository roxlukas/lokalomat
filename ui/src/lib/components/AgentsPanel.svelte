<script lang="ts">
  import { studioIpc, STUDIO_EVENTS } from '../ipc.studio';
  import Bot from '@lucide/svelte/icons/bot';
  import Download from '@lucide/svelte/icons/download';
  import Play from '@lucide/svelte/icons/play';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import FolderOpen from '@lucide/svelte/icons/folder-open';
  import { open as openDialog } from '@tauri-apps/plugin-dialog';
  import { getLocale, t } from '../i18n/index.svelte';
  import { EVENTS, inTauri, ipc, onEvent, type AgentStatus, type AgentView } from '../ipc';
  import { describeError } from '../feedback';
  import { chatModelOptions } from '../chat.svelte';
  import { hardware, models } from '../stores.svelte';
  import { readLocal, writeLocal } from '../storage';
  import ProgressBar from './ProgressBar.svelte';

  /** "Agenci" (ADR 0026): third-party agents that use the local server. */
  let agents = $state<AgentView[]>([]);
  let error = $state('');
  let busy = $state<string | null>(null);
  let note = $state<{ id: string; text: string } | null>(null);
  let confirmRemove = $state<string | null>(null);
  let model = $state<string>(readLocal<string>('lokalsi.agents-model', ''));
  let folder = $state<string>(readLocal<string>('lokalsi.agents-folder', ''));

  // Agents call tools, so only models that support them are offered.
  let options = $derived(chatModelOptions(models.list).filter((o) => o.tools));
  let chosen = $derived(options.find((o) => `${o.modelId}/${o.variantId}` === model) ?? null);

  $effect(() => writeLocal('lokalsi.agents-model', model));
  $effect(() => writeLocal('lokalsi.agents-folder', folder));

  async function refresh() {
    try {
      agents = await studioIpc.listAgents();
    } catch (e) {
      if (inTauri) error = describeError(e);
    }
  }

  $effect(() => {
    void refresh();
    const sub = onEvent<AgentStatus>(STUDIO_EVENTS.agentsChanged, (s) => {
      const a = agents.find((x) => x.id === s.id);
      if (a) a.status = s;
    });
    return () => void sub.then((off) => off());
  });

  async function act(id: string, fn: () => Promise<unknown>) {
    error = '';
    note = null;
    busy = id;
    try {
      await fn();
    } catch (e) {
      error = describeError(e);
    } finally {
      busy = null;
      await refresh();
    }
  }

  async function pickFolder() {
    const dir = await openDialog({ directory: true, multiple: false }).catch(() => null);
    if (typeof dir === 'string') folder = dir;
  }

  function start(a: AgentView) {
    void act(a.id, async () => {
      const panel = await studioIpc.startAgent(a.id, chosen ? { modelId: chosen.modelId, variantId: chosen.variantId } : null, folder || null);
      note = { id: a.id, text: t(panel ? 'agents.startedPanel' : 'agents.started', { name: a.name }) };
    });
  }

  function pct(p: [number, number] | null): number | null {
    return p && p[1] ? p[0] / p[1] : null;
  }
</script>

<section aria-labelledby="agents-title">
  <h2 id="agents-title">{t('agents.title')}</h2>
  <p class="muted small">{t('agents.body')}</p>
  <div class="row">
    <label class="inline">
      <span class="muted small">{t('agents.model')}</span>
      <select bind:value={model} title={t('agents.modelTip')}>
        <option value="">{t('chat.defaultModel')}</option>
        {#each options as o (`${o.modelId}/${o.variantId}`)}<option value={`${o.modelId}/${o.variantId}`}>{o.label}</option>{/each}
      </select>
    </label>
    <button type="button" class="btn small" onclick={pickFolder} disabled={!inTauri} title={folder || t('agents.folderDefault')}>
      <FolderOpen size={14} aria-hidden="true" />{folder ? folder.split(/[\\/]/).pop() : t('agents.folder')}
    </button>
  </div>
  {#if options.length === 0}
    <p class="note note-warn small">{t('agents.needModel')}</p>
  {/if}
  {#if hardware.view?.budget?.kind === 'cpu'}
    <p class="note note-warn small">{t('agents.cpuSlow')}</p>
  {/if}
  {#if error}<p class="note note-error" role="alert">{error}</p>{/if}
</section>

<ul class="agents">
  {#each agents as a (a.id)}
    <li class="card">
      <header>
        <Bot size={20} aria-hidden="true" />
        <div class="title">
          <h3>{a.name}</h3>
          <span class="muted small">{a.publisher} · {a.license.name}{a.status.installed && a.status.version ? ` · ${a.status.version}` : ''}</span>
        </div>
        {#if !a.license.open_source}<span class="badge warn">{t('agents.closedSource')}</span>{/if}
      </header>
      <p>{getLocale() === 'en' ? a.description_en : a.description_pl}</p>
      {#if a.needs.account}<p class="note note-warn small">{t('agents.account')}</p>{/if}
      {#if a.needs.min_context > 32768}<p class="note note-info small">{t('agents.bigContext')}</p>{/if}
      {#if a.needs.user_settings}<p class="note note-info small">{t('agents.userSettings')}</p>{/if}
      {#if a.status.installing}
        <ProgressBar value={pct(a.status.progress)} label={t('agents.installing')} />
        <p class="muted small">{t('agents.installing')}</p>
      {:else if a.status.error}
        <p class="note note-error small" title={a.status.error}>{t('agents.failed')}</p>
      {/if}
      <div class="actions">
        {#if a.status.installed}
          <button type="button" class="btn btn-primary small" disabled={busy !== null || !inTauri || options.length === 0} onclick={() => start(a)}>
            <Play size={14} aria-hidden="true" />{t('agents.start')}
          </button>
          {#if confirmRemove === a.id}
            <button type="button" class="btn small btn-danger" onclick={() => act(a.id, () => studioIpc.uninstallAgent(a.id)).then(() => (confirmRemove = null))}>{t('agents.confirmRemove')}</button>
          {:else}
            <button type="button" class="btn small danger" aria-label={t('agents.remove')} title={t('agents.remove')} onclick={() => (confirmRemove = a.id)}>
              <Trash2 size={14} aria-hidden="true" />
            </button>
          {/if}
        {:else}
          <button type="button" class="btn small" disabled={busy !== null || a.status.installing || !inTauri} onclick={() => act(a.id, () => studioIpc.installAgent(a.id))}>
            <Download size={14} aria-hidden="true" />{t('agents.install')}
          </button>
        {/if}
        <a class="muted small" href={a.homepage} target="_blank" rel="noreferrer noopener">{t('agents.homepage')}</a>
      </div>
      {#if note?.id === a.id}<p class="muted small" role="status">{note.text}</p>{/if}
    </li>
  {/each}
</ul>

<style>
  section,
  .card {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    padding: var(--space-5);
    border: 1px solid var(--border);
    border-radius: var(--radius-l);
    background: var(--surface);
  }

  h2 {
    font-size: var(--text-m);
  }

  h3 {
    font-size: var(--text-m);
  }

  .muted {
    color: var(--text-muted);
  }

  .small {
    font-size: var(--text-s);
  }

  .row,
  .inline,
  .actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2);
  }

  .inline select {
    max-width: 280px;
    min-height: 30px;
  }

  .agents {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(320px, 1fr));
    gap: var(--space-3);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  header {
    display: flex;
    gap: var(--space-2);
    align-items: center;
  }

  .title {
    display: grid;
    flex: 1;
  }

  .badge.warn {
    padding: 1px 8px;
    border-radius: var(--radius-pill);
    background: var(--warn-bg);
    color: var(--warn);
    font-size: var(--text-xs);
    font-weight: 600;
  }

  .btn.small {
    min-height: 28px;
    padding: 0 var(--space-2);
    font-size: var(--text-s);
  }
</style>
