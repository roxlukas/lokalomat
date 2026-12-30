<script lang="ts">
  import { studioIpc } from '../ipc.studio';
  import Wrench from '@lucide/svelte/icons/wrench';
  import Globe from '@lucide/svelte/icons/globe';
  import { t } from '../i18n/index.svelte';
  import { ipc, type ToolCallRecord } from '../ipc';
  import { describeError } from '../feedback';

  let { call }: { call: ToolCallRecord } = $props();
  let busy = $state(false);
  let error = $state('');

  let args = $derived.by(() => {
    try {
      return JSON.stringify(JSON.parse(call.arguments || '{}'), null, 2);
    } catch {
      return call.arguments;
    }
  });

  async function decide(allow: boolean, remember: boolean) {
    busy = true;
    error = '';
    try {
      await studioIpc.chatToolDecision(call.id, allow, remember);
    } catch (e) {
      error = describeError(e);
    } finally {
      busy = false;
    }
  }
</script>

<div class="call status-{call.status}" role="group" aria-label={t('chat.tools.call', { tool: call.tool })}>
  <div class="line">
    <Wrench size={14} aria-hidden="true" />
    <span class="name"><strong>{call.tool}</strong>{#if call.server_name}<span class="muted"> · {call.server_name}</span>{/if}</span>
    {#if call.remote}<Globe size={12} aria-label={t('mcp.sendsData')} />{/if}
    <span class="status">{t(`chat.tools.status.${call.status}`)}{#if call.duration_ms != null} · {(call.duration_ms / 1000).toFixed(1)} s{/if}</span>
  </div>

  {#if call.status === 'pending'}
    <p class="ask">{t('chat.tools.ask', { tool: call.tool })}</p>
    {#if call.remote}<p class="warn">{t('mcp.remoteWarning')}</p>{/if}
  {/if}

  <details>
    <summary>{t('chat.tools.arguments')}</summary>
    <pre>{args}</pre>
  </details>
  {#if call.result}
    <details>
      <summary>{t('chat.tools.result')}</summary>
      <pre>{call.result}</pre>
    </details>
  {/if}

  {#if call.status === 'pending'}
    <div class="actions">
      <button type="button" class="btn small btn-primary" disabled={busy} onclick={() => decide(true, false)}>{t('chat.tools.allow')}</button>
      <button type="button" class="btn small" disabled={busy} onclick={() => decide(true, true)}>{t('chat.tools.always')}</button>
      <button type="button" class="btn small" disabled={busy} onclick={() => decide(false, false)}>{t('chat.tools.deny')}</button>
    </div>
  {/if}
  {#if error}<p class="warn" role="alert">{error}</p>{/if}
</div>

<style>
  .call {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
    padding: var(--space-2) var(--space-3);
    border: 1px solid var(--border);
    border-left: 3px solid var(--accent);
    border-radius: var(--radius-m);
    background: var(--bg);
    font-size: var(--text-s);
  }

  .status-pending {
    border-color: var(--accent);
    background: var(--accent-soft);
  }

  .status-error,
  .status-denied {
    border-left-color: var(--error);
  }

  .status-done {
    border-left-color: var(--ok);
  }

  .line {
    display: flex;
    align-items: center;
    gap: var(--space-2);
  }

  .name {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }

  .muted {
    color: var(--text-muted);
  }

  .status {
    color: var(--text-muted);
    font-size: var(--text-xs);
    white-space: nowrap;
  }

  .ask {
    font-weight: 600;
  }

  .warn {
    color: var(--warn);
    font-size: var(--text-xs);
  }

  details summary {
    cursor: pointer;
    color: var(--text-muted);
    font-size: var(--text-xs);
  }

  pre {
    max-height: 220px;
    margin: var(--space-1) 0 0;
    padding: var(--space-2);
    border-radius: var(--radius-s);
    background: var(--surface);
    font-size: var(--text-xs);
    white-space: pre-wrap;
    overflow: auto;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2);
    margin-top: var(--space-1);
  }

  .btn.small {
    min-height: 28px;
    padding: 0 var(--space-3);
    font-size: var(--text-s);
  }
</style>
