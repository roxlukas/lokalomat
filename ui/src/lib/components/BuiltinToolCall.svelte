<script lang="ts">
  import Globe from '@lucide/svelte/icons/globe';
  import FileText from '@lucide/svelte/icons/file-text';
  import PenLine from '@lucide/svelte/icons/pen-line';
  import { t } from '../i18n/index.svelte';
  import type { ToolCallRecord } from '../ipc';

  /** One line for a built-in tool of the chat (ADR 0051): reading a page, making a document. */
  let { call }: { call: ToolCallRecord } = $props();

  const Icon = $derived(call.function_name === 'web_fetch' ? Globe : call.function_name === 'artifact_edit' ? PenLine : FileText);
  const state = $derived(call.status === 'pending' || call.status === 'running' ? 'running' : call.status === 'done' ? 'done' : 'error');
  /** The page's host only; the full address goes to the tooltip. */
  const url = $derived.by(() => {
    if (call.function_name !== 'web_fetch') return '';
    try {
      const raw = String((JSON.parse(call.arguments || '{}') as { url?: unknown }).url ?? '');
      return raw;
    } catch {
      return '';
    }
  });
  const host = $derived.by(() => {
    try {
      return new URL(/^[a-z]+:\/\//i.test(url) ? url : `https://${url}`).host;
    } catch {
      return url;
    }
  });
</script>

<p class="tool tool-{state}" title={url || undefined}>
  <Icon size={14} aria-hidden="true" />
  <span>{t(`chat.tool.${call.function_name}.${state}`, { host })}</span>
</p>

<style>
  .tool {
    display: inline-flex;
    align-items: center;
    gap: var(--space-1);
    color: var(--text-muted);
    font-size: var(--text-s);
  }

  .tool-running {
    color: var(--busy);
  }

  .tool-error {
    color: var(--error);
  }
</style>
