<script lang="ts">
  import { t } from '../i18n/index.svelte';
  import { clock } from '../media';

  /**
   * Waveform of a recording (peaks 0–1). With `trim`, two sliders choose the
   * part to keep (PRD V6: "przycinanie próbki na fali"); `position` draws the
   * playhead and a click asks to seek there.
   */
  let {
    peaks,
    durationMs,
    start = $bindable(0),
    end = $bindable(0),
    trim = false,
    position = null,
    onSeek,
    onTrimEnd,
    label,
  }: {
    peaks: number[];
    durationMs: number;
    start?: number;
    end?: number;
    trim?: boolean;
    position?: number | null;
    onSeek?: (ms: number) => void;
    onTrimEnd?: () => void;
    label: string;
  } = $props();

  const H = 64;
  let bars = $derived(peaks.length || 1);
  let to = $derived(end || durationMs);
  let step = $derived(Math.max(100, Math.round(durationMs / 600 / 100) * 100));

  function seek(e: MouseEvent) {
    if (!onSeek || !durationMs) return;
    const box = (e.currentTarget as SVGElement).getBoundingClientRect();
    onSeek(Math.round(((e.clientX - box.left) / box.width) * durationMs));
  }

  function setStart(v: number) {
    start = Math.min(v, to - 1000);
  }

  function setEnd(v: number) {
    end = Math.max(v, start + 1000);
  }
</script>

<div class="wave">
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions (seeking is also possible with the player controls) -->
  <svg viewBox="0 0 {bars} {H}" preserveAspectRatio="none" role="img" aria-label={label} onclick={seek} class:seekable={onSeek}>
    {#if trim && durationMs}
      <rect class="kept" x={(start / durationMs) * bars} y="0" width={((to - start) / durationMs) * bars} height={H} />
    {/if}
    {#each peaks as p, i (i)}
      {@const h = Math.max(1, p * (H - 4))}
      {@const ms = (i / bars) * durationMs}
      <rect class="bar" class:out={trim && (ms < start || ms > to)} x={i + 0.15} y={(H - h) / 2} width="0.7" height={h} />
    {/each}
    {#if position != null && durationMs}
      <rect class="head" x={(position / durationMs) * bars} y="0" width={bars / 400} height={H} />
    {/if}
  </svg>
  {#if trim && durationMs}
    <div class="sliders">
      <label>
        <span>{t('voices.trimStart')} {clock(start)}</span>
        <input type="range" min="0" max={durationMs} {step} value={start}
          oninput={(e) => setStart(Number(e.currentTarget.value))} onchange={() => onTrimEnd?.()} />
      </label>
      <label>
        <span>{t('voices.trimEnd')} {clock(to)}</span>
        <input type="range" min="0" max={durationMs} {step} value={to}
          oninput={(e) => setEnd(Number(e.currentTarget.value))} onchange={() => onTrimEnd?.()} />
      </label>
    </div>
  {/if}
</div>

<style>
  .wave {
    display: grid;
    gap: var(--space-2);
  }

  svg {
    width: 100%;
    height: 64px;
    border-radius: var(--radius-s);
    background: var(--surface-2);
  }

  svg.seekable {
    cursor: pointer;
  }

  .bar {
    fill: var(--accent);
  }

  .bar.out {
    fill: var(--text-faint);
    opacity: 0.4;
  }

  .kept {
    fill: var(--accent-soft);
  }

  .head {
    fill: var(--text);
  }

  .sliders {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: var(--space-3);
    font-size: var(--text-s);
    color: var(--text-muted);
  }

  .sliders label {
    display: grid;
    gap: 2px;
  }

  .sliders span {
    font-variant-numeric: tabular-nums;
  }
</style>
