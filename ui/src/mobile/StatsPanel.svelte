<script lang="ts">
  import Cpu from 'phosphor-svelte/lib/CpuIcon';
  import Graphics from 'phosphor-svelte/lib/GraphicsCardIcon';
  import { getLocale, t } from '../lib/i18n/index.svelte';
  import { decimal, type StatsView } from './stats';

  /** How the last answer of the on-phone model went (like Edge Gallery's stats, remixed). */
  let { stats }: { stats: StatsView | null } = $props();

  const num = (n: number, digits = 1) => decimal(n, getLocale(), digits);
  const whole = (n: number) => Math.round(n).toLocaleString(getLocale());
  const share = $derived(
    stats?.contextUsed && stats.contextMax ? Math.min(100, Math.max(1, Math.round((stats.contextUsed / stats.contextMax) * 100))) : 0,
  );
</script>

<section class="stats" aria-label={t('mobile.stats.title')}>
  {#if !stats}
    <p class="empty">{t('mobile.stats.empty')}</p>
  {:else}
    <header>
      {#if stats.backend}
        <span class="chip">
          {#if stats.backend === 'gpu'}<Graphics size={16} aria-hidden="true" />{:else}<Cpu size={16} aria-hidden="true" />{/if}
          {t(`mobile.stats.on.${stats.backend}`)}
        </span>
      {/if}
      <span class="took">{t('mobile.answer.seconds', { s: num(stats.totalS) })}</span>
    </header>
    <div class="cols">
      <div>
        <span class="label">{t('mobile.stats.speed')}</span>
        <span class="value">{stats.decodeTps === null ? '—' : num(stats.decodeTps)}<small>{t('mobile.stats.tps')}</small></span>
        {#if stats.firstS !== null}<span class="sub">{t('mobile.stats.first', { s: num(stats.firstS) })}</span>{/if}
        {#if stats.prefillTps !== null}<span class="sub">{t('mobile.stats.reading', { n: num(stats.prefillTps, 0) })}</span>{/if}
      </div>
      <div title={t('mobile.stats.inOutHint')}>
        <span class="label">{t('mobile.stats.tokens')}</span>
        <span class="value">{stats.inTokens === null ? '' : `${whole(stats.inTokens)} → `}{stats.outTokens === null ? '—' : whole(stats.outTokens)}</span>
        {#if stats.inTokens !== null && stats.outTokens !== null}
          <span class="sub">{t('mobile.stats.total', { n: whole(stats.inTokens + stats.outTokens) })}</span>
        {/if}
      </div>
      <div>
        <span class="label">{t('mobile.stats.memory')}</span>
        <span class="value">{stats.memoryGb === null ? '—' : num(stats.memoryGb)}<small>GB</small></span>
        {#if stats.memoryPct !== null}<span class="sub">{t('mobile.stats.ram', { p: stats.memoryPct })}</span>{/if}
      </div>
    </div>
    {#if stats.contextMax}
      <div class="context">
        <span class="label">{t('mobile.stats.context')}</span>
        <div class="bar" role="meter" aria-valuemin="0" aria-valuemax={stats.contextMax} aria-valuenow={stats.contextUsed ?? 0} aria-label={t('mobile.stats.context')}>
          <span style:width="{share}%"></span>
        </div>
        <span class="count">{stats.contextUsed === null ? '—' : whole(stats.contextUsed)} / {whole(stats.contextMax)}</span>
      </div>
    {/if}
  {/if}
</section>

<style>
  .stats {
    display: grid;
    gap: var(--space-3);
    padding: var(--space-3) var(--space-4);
    border: 1px solid var(--border);
    border-radius: var(--radius-xl);
    background: var(--surface-2);
    font-variant-numeric: tabular-nums;
  }

  .empty {
    margin: 0;
    color: var(--text-muted);
    font-size: var(--text-s);
  }

  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
  }

  .chip {
    display: inline-flex;
    align-items: center;
    gap: var(--space-1);
    padding: 2px var(--space-2);
    border-radius: var(--radius-pill);
    background: var(--accent-soft);
    color: var(--accent);
    font-size: var(--text-xs);
    font-weight: 600;
  }

  .took {
    color: var(--text-muted);
    font-size: var(--text-xs);
  }

  .cols {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: var(--space-3);
  }

  .cols > div {
    display: grid;
    align-content: start;
    gap: 2px;
    min-width: 0;
  }

  .label {
    color: var(--text-muted);
    font-size: var(--text-xs);
    font-weight: 600;
  }

  .value {
    overflow: hidden;
    color: var(--text);
    font-size: var(--text-l);
    font-weight: 700;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .value small {
    margin-left: 3px;
    color: var(--text-muted);
    font-size: var(--text-xs);
    font-weight: 600;
  }

  .sub {
    color: var(--text-faint);
    font-size: var(--text-xs);
  }

  .context {
    display: grid;
    grid-template-columns: auto 1fr auto;
    align-items: center;
    gap: var(--space-3);
  }

  .bar {
    height: 6px;
    overflow: hidden;
    border-radius: var(--radius-pill);
    background: var(--surface-3);
  }

  .bar span {
    display: block;
    height: 100%;
    border-radius: inherit;
    background: var(--accent);
  }

  .count {
    color: var(--text-muted);
    font-size: var(--text-xs);
    font-weight: 600;
  }
</style>
