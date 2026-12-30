<script lang="ts">
  import { studioIpc } from '../lib/ipc.studio';
  import Plus from '@lucide/svelte/icons/plus';
  import Upload from '@lucide/svelte/icons/upload';
  import Download from '@lucide/svelte/icons/download';
  import Plug from '@lucide/svelte/icons/plug';
  import Globe from '@lucide/svelte/icons/globe';
  import HardDrive from '@lucide/svelte/icons/hard-drive';
  import ChevronDown from '@lucide/svelte/icons/chevron-down';
  import RotateCw from '@lucide/svelte/icons/rotate-cw';
  import Pencil from '@lucide/svelte/icons/pencil';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import ScrollText from '@lucide/svelte/icons/scroll-text';
  import { t } from '../lib/i18n/index.svelte';
  import { inTauri, ipc, type McpServerConfig, type McpServerStatus, type ToolPolicy } from '../lib/ipc';
  import { isBuiltin, mcp } from '../lib/mcp.svelte';
  import { settings } from '../lib/settings.svelte';
  import { describeError } from '../lib/feedback';
  import McpServerForm from '../lib/components/McpServerForm.svelte';

  const POLICIES: ToolPolicy[] = ['ask', 'allow', 'block'];

  let form = $state<{ config: McpServerConfig | null } | null>(null);
  let open = $state<Record<number, boolean>>({});
  let logs = $state<Record<number, string | null>>({});
  let confirmDelete = $state<number | null>(null);
  let importOpen = $state(false);
  let importText = $state('');
  let exported = $state('');
  let message = $state<{ text: string; kind: 'ok' | 'error' } | null>(null);

  async function act(fn: () => Promise<unknown>, ok?: string) {
    message = null;
    try {
      await fn();
      if (ok) message = { text: ok, kind: 'ok' };
    } catch (e) {
      message = { text: describeError(e), kind: 'error' };
    }
    await mcp.load();
  }

  async function toggle(s: McpServerStatus, enabled: boolean) {
    await act(async () => mcp.put(await studioIpc.mcpSetEnabled(s.config.id, enabled)));
  }

  async function showLog(s: McpServerStatus) {
    const id = s.config.id;
    logs[id] = logs[id] != null ? null : await studioIpc.mcpLog(id, 200).catch((e) => describeError(e));
  }

  async function doImport() {
    await act(async () => {
      const added = await studioIpc.mcpImport(importText);
      importText = '';
      importOpen = false;
      message = { text: t('mcp.imported', { count: added.length }), kind: 'ok' };
    });
  }

  async function doExport() {
    await act(async () => {
      exported = await studioIpc.mcpExport();
    });
  }

  /** An enabled server that is not connected (yet) is not "off". */
  function stateLabel(s: McpServerStatus): string {
    if (s.state === 'disconnected' && s.config.enabled) return t('mcp.state.idle');
    return t(`mcp.state.${s.state}`);
  }
</script>

<div class="view">
  <header class="top">
    <h1>{t('views.tools.title')}</h1>
    <div class="actions">
      {#if settings.value.expert}
        <button type="button" class="btn" onclick={() => (importOpen = !importOpen)} disabled={!inTauri}><Upload size={16} aria-hidden="true" />{t('mcp.import')}</button>
        <button type="button" class="btn" onclick={doExport} disabled={!inTauri || mcp.list.length === 0}><Download size={16} aria-hidden="true" />{t('mcp.export')}</button>
      {/if}
      <button type="button" class="btn btn-primary" onclick={() => (form = { config: null })} disabled={form !== null}><Plus size={16} aria-hidden="true" />{t('mcp.add')}</button>
    </div>
  </header>
  <p class="muted">{t('mcp.intro')}</p>
  {#if !inTauri}<p class="note note-info">{t('settings.desktopOnly')}</p>{/if}
  <div aria-live="polite">
    {#if message}<p class="note" class:note-ok={message.kind === 'ok'} class:note-error={message.kind === 'error'}>{message.text}</p>{/if}
  </div>

  {#if importOpen}
    <div class="card">
      <label class="field">
        <span>{t('mcp.importHint')}</span>
        <textarea rows="6" bind:value={importText} spellcheck="false" placeholder={'{ "mcpServers": { … } }'}></textarea>
      </label>
      <div class="actions"><button type="button" class="btn btn-primary" onclick={doImport} disabled={!importText.trim()}>{t('mcp.importDo')}</button></div>
    </div>
  {/if}
  {#if exported}
    <div class="card">
      <p class="muted small">{t('mcp.exportHint')}</p>
      <!-- svelte-ignore a11y_no_noninteractive_tabindex (scrollable region must be reachable by keyboard) -->
      <pre class="log" tabindex="0">{exported}</pre>
      <div class="actions"><button type="button" class="btn" onclick={() => navigator.clipboard.writeText(exported)}>{t('chat.copy')}</button><button type="button" class="btn" onclick={() => (exported = '')}>{t('common.close')}</button></div>
    </div>
  {/if}

  {#if form}
    <McpServerForm initial={form.config} onSaved={() => ((form = null), void mcp.load())} onCancel={() => (form = null)} />
  {/if}

  {#if mcp.loaded && mcp.list.length === 0 && !form}
    <div class="empty">
      <Plug size={28} aria-hidden="true" />
      <p>{t('mcp.empty')}</p>
    </div>
  {/if}

  {#each mcp.list as s (s.config.id)}
    {@const id = s.config.id}
    <article class="card server" class:open={open[id]}>
      <div class="head">
        <button type="button" class="toggle" aria-expanded={!!open[id]} onclick={() => (open[id] = !open[id])}>
          <ChevronDown size={16} aria-hidden="true" class="chev" />
          {#if s.remote}<Globe size={18} aria-hidden="true" />{:else}<HardDrive size={18} aria-hidden="true" />{/if}
          <span class="title">
            <strong>{s.config.name}</strong>
            <span class="muted small">
              {s.remote ? t('mcp.remote') : t('mcp.local')}{#if isBuiltin(s.config)} · {t('mcp.builtin')}{/if}{#if s.server_version && settings.value.expert} · {s.server_name} {s.server_version}{/if}
              {#if s.state === 'connected'} · {t('mcp.toolCount', { count: s.tools.length })}{/if}
            </span>
          </span>
        </button>
        {#if s.remote}<span class="badge warn" title={t('mcp.remoteWarning')}>{t('mcp.sendsData')}</span>{/if}
        <span class="state state-{s.state}">{stateLabel(s)}</span>
        <label class="switch" title={s.config.enabled ? t('mcp.disable') : t('mcp.enable')}>
          <input type="checkbox" role="switch" checked={s.config.enabled} onchange={(e) => toggle(s, e.currentTarget.checked)} aria-label={t('mcp.enableServer', { name: s.config.name })} />
          <span aria-hidden="true"></span>
        </label>
      </div>
      {#if s.error}<p class="note note-error">{s.error}</p>{/if}

      {#if open[id]}
        <div class="body">
          {#if s.tools.length}
            <table>
              <caption class="sr-only">{t('mcp.toolsOf', { name: s.config.name })}</caption>
              <thead><tr><th scope="col">{t('mcp.tool')}</th><th scope="col">{t('mcp.policy')}</th></tr></thead>
              <tbody>
                {#each s.tools as tool (tool.name)}
                  <tr>
                    <th scope="row"><code>{tool.name}</code>{#if tool.description}<span class="muted small desc">{tool.description}</span>{/if}</th>
                    <td>
                      <select value={tool.policy} aria-label={t('mcp.policyFor', { tool: tool.name })} onchange={(e) => act(() => studioIpc.mcpSetPolicy(id, tool.name, e.currentTarget.value as ToolPolicy))}>
                        {#each POLICIES as p (p)}<option value={p}>{t(`mcp.policies.${p}`)}</option>{/each}
                      </select>
                    </td>
                  </tr>
                {/each}
              </tbody>
            </table>
          {:else}
            <p class="muted small">{s.config.enabled ? t('mcp.noTools') : t('mcp.enableToSee')}</p>
          {/if}
          <div class="actions">
            <button type="button" class="btn small" onclick={() => act(async () => mcp.put(await studioIpc.mcpReconnect(id)))} disabled={!s.config.enabled}><RotateCw size={14} aria-hidden="true" />{t('mcp.reconnect')}</button>
            <button type="button" class="btn small" onclick={() => (form = { config: s.config })}><Pencil size={14} aria-hidden="true" />{t('mcp.edit')}</button>
            {#if s.log_path && settings.value.expert}<button type="button" class="btn small" onclick={() => showLog(s)}><ScrollText size={14} aria-hidden="true" />{t('engines.logs')}</button>{/if}
            {#if confirmDelete === id}
              <button type="button" class="btn small btn-danger" onclick={() => act(() => studioIpc.mcpDelete(id))}>{t('mcp.confirmDelete')}</button>
              <button type="button" class="btn small" onclick={() => (confirmDelete = null)}>{t('common.cancel')}</button>
            {:else}
              <button type="button" class="btn small danger" onclick={() => (confirmDelete = id)}><Trash2 size={14} aria-hidden="true" />{t('mcp.delete')}</button>
            {/if}
          </div>
          {#if logs[id] != null}
            <!-- svelte-ignore a11y_no_noninteractive_tabindex (scrollable region must be reachable by keyboard) -->
            <pre class="log" tabindex="0">{logs[id] || t('settings.logging.previewEmpty')}</pre>
          {/if}
        </div>
      {/if}
    </article>
  {/each}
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

  .top {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
  }

  h1 {
    font-size: var(--text-2xl);
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2);
  }

  .muted {
    color: var(--text-muted);
  }

  .small {
    font-size: var(--text-s);
  }

  .card {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    padding: var(--space-3) var(--space-4);
    border: 1px solid var(--border);
    border-radius: var(--radius-l);
    background: var(--surface);
  }

  .head {
    display: flex;
    align-items: center;
    gap: var(--space-3);
  }

  .toggle {
    display: flex;
    flex: 1;
    align-items: center;
    gap: var(--space-2);
    min-width: 0;
    padding: var(--space-1) 0;
    border: 0;
    background: none;
    text-align: left;
  }

  .toggle :global(.chev) {
    flex: none;
    color: var(--text-muted);
    transition: transform var(--dur-fast) var(--ease);
  }

  .open .toggle :global(.chev) {
    transform: rotate(180deg);
  }

  .title {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .badge,
  .state {
    padding: 2px 10px;
    border-radius: var(--radius-pill);
    font-size: var(--text-xs);
    white-space: nowrap;
  }

  .badge.warn {
    background: var(--warn-bg);
    color: var(--warn);
  }

  .state {
    background: var(--surface-2);
    color: var(--text-muted);
  }

  .state-connected {
    background: var(--ok-bg);
    color: var(--ok);
  }

  .state-connecting {
    background: var(--busy-bg);
    color: var(--busy);
  }

  .state-error {
    background: var(--error-bg);
    color: var(--error);
  }

  .switch {
    position: relative;
    display: inline-block;
    width: 38px;
    height: 22px;
    flex: none;
  }

  .switch input {
    position: absolute;
    inset: 0;
    opacity: 0;
    margin: 0;
    cursor: pointer;
  }

  .switch span {
    position: absolute;
    inset: 0;
    border-radius: var(--radius-pill);
    background: var(--surface-3);
    pointer-events: none;
    transition: background var(--dur-fast) var(--ease);
  }

  .switch span::after {
    content: '';
    position: absolute;
    top: 3px;
    left: 3px;
    width: 16px;
    height: 16px;
    border-radius: 50%;
    background: var(--surface);
    box-shadow: 0 1px 2px rgb(0 0 0 / 0.3);
    transition: transform var(--dur-fast) var(--ease);
  }

  .switch input:checked + span {
    background: var(--accent);
  }

  .switch input:checked + span::after {
    transform: translateX(16px);
  }

  .switch input:focus-visible + span {
    outline: 2px solid var(--focus);
    outline-offset: 2px;
  }

  .body {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
  }

  table {
    width: 100%;
    border-collapse: collapse;
    font-size: var(--text-s);
  }

  th,
  td {
    padding: var(--space-2);
    border-top: 1px solid var(--border);
    text-align: left;
    vertical-align: top;
  }

  thead th {
    border-top: 0;
    color: var(--text-muted);
    font-weight: 500;
  }

  tbody th {
    font-weight: 400;
  }

  .desc {
    display: block;
    margin-top: 2px;
  }


  .btn.small {
    min-height: 30px;
    font-size: var(--text-s);
  }

  .log {
    max-height: 260px;
    margin: 0;
    padding: var(--space-3);
    border: 1px solid var(--border);
    border-radius: var(--radius-m);
    background: var(--bg);
    font-size: 11.5px;
    white-space: pre-wrap;
    overflow: auto;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: var(--text-s);
  }

  textarea {
    font-family: var(--font-mono);
    font-size: var(--text-s);
  }

  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--space-2);
    padding: var(--space-8) 0;
    color: var(--text-muted);
  }
</style>
