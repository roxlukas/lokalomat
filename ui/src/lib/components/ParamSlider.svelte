<script lang="ts">
  import { t } from '../i18n/index.svelte';
  import type { ParamSpec } from '../modelParams';

  /** One numeric Inspector value: a slider with a number field and "Auto" (ADR 0036, 0044). */
  let {
    id,
    label,
    tip,
    value,
    spec,
    max = spec.max,
    disabled = false,
    onpreview,
    onsave,
  }: {
    id: string;
    label: string;
    /** Technical detail shown as a tooltip. */
    tip: string;
    /** `null` = Auto. */
    value: number | null;
    spec: ParamSpec;
    max?: number;
    disabled?: boolean;
    /** While dragging: show the value without saving it. */
    onpreview: (value: number | null) => void;
    onsave: (value: number | null) => void;
  } = $props();

  const shown = $derived(value ?? spec.start);

  function fromField(text: string) {
    const n = Number(text);
    if (text.trim() !== '' && Number.isFinite(n)) onsave(n);
  }
</script>

<div class="param">
  <div class="head">
    <label for={`param-${id}`} title={tip}>{label}</label>
    <input
      class="number"
      type="number"
      aria-label={label}
      min={spec.min}
      {max}
      step={spec.step}
      value={spec.integer ? shown : shown.toFixed(2)}
      disabled={disabled || value === null}
      onchange={(e) => fromField(e.currentTarget.value)}
    />
    <label class="auto">
      <input type="checkbox" checked={value === null} {disabled} onchange={(e) => onsave(e.currentTarget.checked ? null : spec.start)} />
      {t('inspector.auto')}
    </label>
  </div>
  <input
    id={`param-${id}`}
    type="range"
    min={spec.min}
    {max}
    step={spec.step}
    value={shown}
    disabled={disabled || value === null}
    oninput={(e) => onpreview(Number(e.currentTarget.value))}
    onchange={(e) => onsave(Number(e.currentTarget.value))}
  />
</div>

<style>
  .head {
    display: flex;
    align-items: center;
    gap: var(--space-2);
  }

  .head > label:first-child {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    font-weight: 500;
    white-space: nowrap;
    text-overflow: ellipsis;
    cursor: help;
  }

  .number {
    width: 76px;
    min-height: 30px;
    padding: 0 var(--space-2);
    border-radius: var(--radius-s);
    font-family: var(--font-mono);
    font-size: var(--text-s);
    text-align: right;
  }

  .auto {
    display: inline-flex;
    align-items: center;
    gap: var(--space-1);
    color: var(--text-muted);
    font-size: var(--text-s);
  }

  input[type='range'] {
    width: 100%;
    margin: var(--space-1) 0 0;
    accent-color: var(--accent);
  }

  input[type='range']:disabled {
    opacity: 0.4;
  }
</style>
