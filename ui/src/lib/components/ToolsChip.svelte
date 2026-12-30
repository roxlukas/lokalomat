<script lang="ts">
  import Wrench from '@lucide/svelte/icons/wrench';
  import { t } from '../i18n/index.svelte';
  import { mcp } from '../mcp.svelte';
  import { router } from '../router.svelte';

  /** "Tools on" chip in the chat bar: which MCP programs the model may use. */
  let { model }: { model?: { tools?: boolean } } = $props();
  let noTools = $derived(model ? !model.tools : false);
</script>

{#if mcp.enabled.length}
  <button
    type="button"
    class="tools-chip"
    class:off={noTools}
    onclick={() => router.go('tools')}
    title={noTools ? t('chat.tools.modelCannot') : mcp.enabled.map((s) => s.config.name).join(', ')}
  >
    <Wrench size={14} aria-hidden="true" />{noTools ? t('chat.tools.off') : t('chat.tools.active', { count: mcp.enabled.length })}
  </button>
{/if}
