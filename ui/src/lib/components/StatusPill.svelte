<script lang="ts">
  import { t } from '../i18n/index.svelte';
  import type { ChatPhase } from '../toolUse';

  /** What the app does while the model does not write yet (ADR 0071). */
  let { phase }: { phase: ChatPhase } = $props();
</script>

<span class="chat-pill running" role="status">
  <span class="dot" aria-hidden="true"></span>
  <span class="label">{t(`chat.phase.${phase}`)}</span>
</span>
