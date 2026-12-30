<script lang="ts">
  import { studioIpc, STUDIO_EVENTS } from '../ipc.studio';
  import Copy from '@lucide/svelte/icons/copy';
  import Plug from '@lucide/svelte/icons/plug';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import { getLocale, t } from '../i18n/index.svelte';
  import { EVENTS, inTauri, ipc, onEvent, type McpClient, type McpSetup, type ServerStatus } from '../ipc';
  import { describeError } from '../feedback';

  /** "MCP" tab (ADR 0034): connect Claude Code and other MCP programs, and the programs that may connect. */
  const TRANSPORTS = ['http', 'stdio'] as const;
  type Transport = (typeof TRANSPORTS)[number];

  let server = $state<ServerStatus | null>(null);
  let clients = $state<McpClient[]>([]);
  let keyId = $state('');
  let setup = $state<McpSetup | null>(null);
  let transport = $state<Transport>('http');
  let error = $state('');
  let info = $state('');
  let busy = $state(false);
  let copied = $state<string | null>(null);
  let confirmRevoke = $state<string | null>(null);

  const command = $derived(transport === 'stdio' ? (setup?.stdio_command ?? null) : (setup?.http_command ?? null));
  const json = $derived(transport === 'stdio' ? (setup?.stdio_json ?? null) : (setup?.http_json ?? null));

  /** The key stays out of what is shown (and out of screen shares); copying gives the real text. */
  function masked(text: string | null): string {
    return (text ?? '').replace(/lk-[a-f0-9]+\.[a-f0-9]+/g, 'lk-••••••••');
  }

  async function loadClients() {
    try {
      clients = await studioIpc.listMcpClients();
    } catch (e) {
      if (inTauri) error = describeError(e);
    }
  }

  async function loadSetup() {
    setup = null;
    if (!keyId) return;
    try {
      setup = await studioIpc.mcpSetup(keyId);
      if (transport === 'stdio' && !setup.bridge_path) transport = 'http';
      error = '';
    } catch (e) {
      error = describeError(e);
    }
  }

  $effect(() => {
    void (async () => {
      try {
        server = await ipc.getServer();
        keyId = server.keys.find((k) => k.id === keyId)?.id ?? server.keys[0]?.id ?? '';
      } catch (e) {
        if (inTauri) error = describeError(e);
      }
      await Promise.all([loadClients(), loadSetup()]);
    })();
    // The list follows programs that connect while the tab is open.
    const timer = setInterval(() => void loadClients(), 3000);
    let off: (() => void) | undefined;
    void onEvent<string>(STUDIO_EVENTS.mcpConsentClosed, () => void loadClients()).then((u) => (off = u));
    return () => {
      clearInterval(timer);
      off?.();
    };
  });

  function pickKey(id: string) {
    keyId = id;
    info = '';
    void loadSetup();
  }

  async function copy(text: string | null, what: string) {
    if (!text) return;
    try {
      await navigator.clipboard.writeText(text);
      copied = what;
      setTimeout(() => copied === what && (copied = null), 1500);
    } catch {
      error = t('server.copyFailed');
    }
  }

  async function addToClaude() {
    error = '';
    info = '';
    busy = true;
    try {
      await studioIpc.addToClaudeCode(keyId, transport);
      info = t('mcpAccess.added');
    } catch (e) {
      error = describeError(e);
    } finally {
      busy = false;
    }
  }

  async function revoke(client: McpClient) {
    try {
      clients = await studioIpc.revokeMcpClient(client.key_id, client.name);
      confirmRevoke = null;
    } catch (e) {
      error = describeError(e);
    }
  }

  function when(secs: number | null): string {
    if (!secs) return t('server.never');
    return new Intl.DateTimeFormat(getLocale(), { dateStyle: 'short', timeStyle: 'short' }).format(new Date(secs * 1000));
  }
</script>

<section aria-labelledby="mcp-add">
  <h2 id="mcp-add">{t('mcpAccess.add')}</h2>
  <p class="muted small">{t('mcpAccess.addBody')}</p>
  {#if server && !server.enabled}
    <p class="note note-warn small" role="status">{t('mcpAccess.serverOff')}</p>
  {/if}
  {#if !server || server.keys.length === 0}
    <p class="muted small">{t('mcpAccess.noKeys')}</p>
  {:else}
    <label class="inline">
      <span class="muted small">{t('mcpAccess.key')}</span>
      <select value={keyId} onchange={(e) => pickKey(e.currentTarget.value)}>
        {#each server.keys as k (k.id)}
          <option value={k.id}>{k.name}</option>
        {/each}
      </select>
    </label>
    <div class="chip-group" role="radiogroup" aria-label={t('mcpAccess.how')}>
      {#each TRANSPORTS as tr (tr)}
        <button
          type="button"
          role="radio"
          aria-checked={transport === tr}
          class="chip"
          class:active={transport === tr}
          disabled={tr === 'stdio' && !setup?.bridge_path}
          title={tr === 'stdio' && !setup?.bridge_path ? t('mcpAccess.noBridge') : undefined}
          onclick={() => (transport = tr)}>{t(`mcpAccess.transports.${tr}`)}</button>
      {/each}
    </div>
    <p class="muted small">{t(`mcpAccess.transportHint.${transport}`)}</p>
    {#if command}<pre><code>{masked(command)}</code></pre>{/if}
    <div class="actions">
      <button type="button" class="btn btn-primary" disabled={busy || !inTauri || !setup?.claude_found || !command} onclick={addToClaude}>
        <Plug size={14} aria-hidden="true" />{t('mcpAccess.addClaude')}
      </button>
      <button type="button" class="btn" disabled={!command} onclick={() => copy(command, 'command')}>
        <Copy size={14} aria-hidden="true" />{copied === 'command' ? t('jobs.copied') : t('mcpAccess.copyCommand')}
      </button>
    </div>
    {#if setup && !setup.claude_found}<p class="muted small">{t('mcpAccess.claudeMissing')}</p>{/if}
    {#if info}<p class="note small" role="status">{info}</p>{/if}
  {/if}
</section>

{#if json}
  <section aria-labelledby="mcp-other">
    <h2 id="mcp-other">{t('mcpAccess.other')}</h2>
    <p class="muted small">{t('mcpAccess.otherBody')}</p>
    <pre><code>{masked(json)}</code></pre>
    <div class="actions">
      <button type="button" class="btn small" onclick={() => copy(json, 'json')}>
        <Copy size={14} aria-hidden="true" />{copied === 'json' ? t('jobs.copied') : t('mcpAccess.copyJson')}
      </button>
    </div>
  </section>
{/if}

<section aria-labelledby="mcp-clients">
  <h2 id="mcp-clients">{t('mcpAccess.clients')}</h2>
  <p class="muted small">{t('mcpAccess.clientsBody')}</p>
  {#if clients.length === 0}
    <p class="muted small">{t('mcpAccess.noClients')}</p>
  {:else}
    <ul class="clients">
      {#each clients as c (`${c.key_id}/${c.name}`)}
        <li>
          <div class="client-text">
            <strong>{c.name}{#if c.version}<span class="muted"> {c.version}</span>{/if}</strong>
            <span class="muted small">{t('mcpAccess.clientMeta', { key: c.key_name, allowed: when(c.allowed_at), seen: when(c.last_seen_at) })}</span>
          </div>
          {#if confirmRevoke === `${c.key_id}/${c.name}`}
            <button type="button" class="btn small btn-danger" onclick={() => revoke(c)}>{t('mcpAccess.confirmRevoke')}</button>
          {:else}
            <button type="button" class="btn small danger" aria-label={t('mcpAccess.revoke')} title={t('mcpAccess.revoke')} onclick={() => (confirmRevoke = `${c.key_id}/${c.name}`)}>
              <Trash2 size={14} aria-hidden="true" />
            </button>
          {/if}
        </li>
      {/each}
    </ul>
    <p class="muted small">{t('mcpAccess.revokeNote')}</p>
  {/if}
</section>

{#if error}<p class="note note-error" role="alert">{error}</p>{/if}

<style>
  section {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
  }

  h2 {
    margin: 0;
    font-size: var(--text-m, 1rem);
  }

  p {
    margin: 0;
  }

  .inline {
    display: flex;
    align-items: center;
    gap: var(--space-2);
  }

  .chip-group {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2);
  }

  .chip {
    padding: var(--space-1) var(--space-3);
    border: 1px solid var(--border);
    border-radius: 999px;
    background: var(--surface);
    color: var(--text);
    cursor: pointer;
  }

  .chip.active {
    border-color: var(--accent);
    background: var(--accent-soft, var(--surface));
  }

  .chip:disabled {
    opacity: 0.5;
    cursor: not-allowed;
  }

  pre {
    margin: 0;
    padding: var(--space-3);
    border: 1px solid var(--border);
    border-radius: var(--radius-m);
    background: var(--surface-2, var(--surface));
    overflow-x: auto;
    white-space: pre-wrap;
    word-break: break-all;
    font-size: 0.85em;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2);
    align-items: center;
  }

  .clients {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .clients li {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    padding: var(--space-2) var(--space-3);
    border: 1px solid var(--border);
    border-radius: var(--radius-m);
  }

  .client-text {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-width: 0;
  }
</style>
