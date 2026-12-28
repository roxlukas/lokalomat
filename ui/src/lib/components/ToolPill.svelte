<script lang="ts">
  import Globe from '@lucide/svelte/icons/globe';
  import FileText from '@lucide/svelte/icons/file-text';
  import PenLine from '@lucide/svelte/icons/pen-line';
  import Paintbrush from '@lucide/svelte/icons/paintbrush';
  import Plug from '@lucide/svelte/icons/plug';
  import CircleAlert from '@lucide/svelte/icons/circle-alert';
  import { t } from '../i18n/index.svelte';
  import { pillText, type ToolUse } from '../toolUse';

  /** One tool the model used in the answer (ADR 0071); the address or description is the tooltip. */
  let { use }: { use: ToolUse } = $props();

  const ICONS: Record<string, typeof Globe> = {
    web_fetch: Globe,
    artifact_create: FileText,
    artifact_edit: PenLine,
    image_create: Paintbrush,
  };
  const Icon = $derived(use.state === 'error' ? CircleAlert : (ICONS[use.name] ?? Plug));
  const text = $derived(pillText(use));
</script>

<span class="chat-pill {use.state}" title={use.detail || undefined}>
  <Icon size={14} aria-hidden="true" />
  <span class="label">{t(text.key, text.params)}</span>
</span>
