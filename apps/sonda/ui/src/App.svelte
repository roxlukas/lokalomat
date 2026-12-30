<script lang="ts">
  import { onMount } from 'svelte';
  import { t } from './lib/i18n';
  import { appVersion, openPage, runCheck } from './lib/ipc';
  import {
    STEPS,
    detailRows,
    missingModes,
    overallTone,
    reportText,
    runsHere,
    speedText,
    verdictTone,
    warningText,
    type Report,
    type Step,
  } from './lib/report';

  type Screen = 'start' | 'running' | 'result' | 'error';

  let screen = $state<Screen>('start');
  let step = $state<Step | null>(null);
  let report = $state<Report | null>(null);
  let copied = $state(false);
  let version = $state('');

  onMount(async () => {
    version = await appVersion().catch(() => '');
  });

  async function start() {
    screen = 'running';
    step = null;
    copied = false;
    try {
      report = await runCheck((s) => (step = s));
      screen = 'result';
    } catch {
      screen = 'error';
    }
  }

  async function copy() {
    if (!report) return;
    await navigator.clipboard.writeText(reportText(report, t, version));
    copied = true;
    setTimeout(() => (copied = false), 2000);
  }

  const stepIndex = $derived(step ? STEPS.indexOf(step) : -1);
  const rows = $derived(report ? detailRows(report, t) : null);
  const missing = $derived(report ? missingModes(report) : []);
</script>

<main>
  <header>
    <h1>{t('app.title')}</h1>
    <p class="muted">{t('app.tagline')}</p>
  </header>

  {#if screen === 'start' || screen === 'error'}
    <section class="card center">
      {#if screen === 'error'}
        <p class="tone-error" role="alert">{t('error.failed')}</p>
      {/if}
      <button class="btn btn-primary big" onclick={start}>{t('start.button')}</button>
      <p class="muted small">{t('start.note')}</p>
    </section>
  {:else if screen === 'running'}
    <section class="card" aria-live="polite">
      <h2>{t('progress.title')}</h2>
      <ol class="steps">
        {#each STEPS as s, i (s)}
          <li class:done={i < stepIndex} class:active={i === stepIndex}>
            <span class="dot" aria-hidden="true"></span>{t(`steps.${s}`)}
          </li>
        {/each}
      </ol>
    </section>
  {:else if report && rows}
    <section class="card overall tone-{overallTone(report.overall)}" data-testid="overall">
      <p class="overall-line">{t(`overall.${report.overall}`)}</p>
      {#if runsHere(report.overall) && missing.length}
        <p>{t('overall.missing', { modes: missing.map((m) => t(`mode.${m}`)).join(', ') })}</p>
      {/if}
    </section>

    {#if report.warnings.length}
      <section class="warnings">
        {#each report.warnings as w, i (i)}
          <p class="warning">{warningText(w, t)}</p>
        {/each}
      </section>
    {/if}

    <section class="card">
      <ul class="modes">
        {#each report.modes as m (m.mode)}
          {@const speed = speedText(m.speed, t)}
          <li>
            <div class="mode-name">{t(`mode.${m.mode}`)}</div>
            <span class="chip tone-{verdictTone(m.verdict)}">{t(`verdict.${m.verdict}`)}</span>
            <div class="reason muted" title={m.model ? `${m.model} ${m.variant ?? ''}${speed ? ` · ${speed}` : ''}` : undefined}>
              {t(`reason.${m.reason}`)}
            </div>
          </li>
        {/each}
      </ul>
    </section>

    <div class="actions">
      {#if runsHere(report.overall)}
        <button class="btn btn-primary" onclick={openPage}>{t('actions.get')}</button>
      {/if}
      <button class="btn" onclick={copy}>{copied ? t('actions.copied') : t('actions.copy')}</button>
      <button class="btn" onclick={start}>{t('actions.again')}</button>
    </div>

    <details class="card">
      <summary>{t('details.title')}</summary>
      <h3>{t('details.computer')}</h3>
      <dl>
        {#each rows.computer as [k, v] (k)}<dt>{k}</dt><dd>{v}</dd>{/each}
      </dl>
      <h3>{t('details.measured')}</h3>
      <dl>
        {#each rows.measured as [k, v] (k)}<dt>{k}</dt><dd>{v}</dd>{/each}
      </dl>
      <ul class="models muted small">
        {#each report.modes as m (m.mode)}
          {#if m.model}
            {@const speed = speedText(m.speed, t)}
            <li>{t(`mode.${m.mode}`)}: {t('details.model', { model: `${m.model} ${m.variant ?? ''}`.trim() })}{speed ? ` · ${speed}` : ''}</li>
          {/if}
        {/each}
      </ul>
    </details>
  {/if}

  {#if version}<footer class="muted small">{t('app.title')} {version}</footer>{/if}
</main>

<style>
  main {
    height: 100%;
    overflow-y: auto;
    max-width: 680px;
    margin: 0 auto;
    padding: var(--space-6) var(--space-4);
    display: flex;
    flex-direction: column;
    gap: var(--space-4);
  }
  header {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
  }
  .card {
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: var(--radius-l);
    padding: var(--space-5);
  }
  .center {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--space-3);
    text-align: center;
  }
  .big {
    font-size: var(--text-l);
    padding: var(--space-3) var(--space-8);
  }
  .muted {
    color: var(--text-muted);
  }
  .small {
    font-size: var(--text-s);
  }
  .steps {
    list-style: none;
    margin: var(--space-4) 0 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
  }
  .steps li {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    color: var(--text-faint);
  }
  .steps li.done,
  .steps li.active {
    color: var(--text);
  }
  .dot {
    width: 10px;
    height: 10px;
    border-radius: var(--radius-pill);
    border: 2px solid var(--border-strong);
  }
  .done .dot {
    background: var(--ok);
    border-color: var(--ok);
  }
  .active .dot {
    border-color: var(--accent);
    animation: pulse 1s var(--ease) infinite alternate;
  }
  @keyframes pulse {
    to {
      background: var(--accent);
    }
  }
  .overall {
    display: flex;
    flex-direction: column;
    gap: var(--space-1);
  }
  .overall-line {
    font-size: var(--text-xl);
    font-weight: 600;
  }
  .overall.tone-ok {
    background: var(--ok-bg);
    border-color: var(--ok);
  }
  .overall.tone-error {
    background: var(--error-bg);
    border-color: var(--error);
  }
  .modes {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
  }
  .modes li {
    display: grid;
    grid-template-columns: minmax(140px, 1fr) auto;
    grid-template-areas: 'name chip' 'reason reason';
    align-items: center;
    gap: var(--space-1) var(--space-3);
  }
  .mode-name {
    grid-area: name;
    font-weight: 600;
  }
  .chip {
    grid-area: chip;
    justify-self: end;
    border-radius: var(--radius-pill);
    padding: 2px var(--space-3);
    font-size: var(--text-s);
    font-weight: 600;
  }
  .reason {
    grid-area: reason;
    font-size: var(--text-s);
  }
  .chip.tone-ok {
    background: var(--ok-bg);
    color: var(--ok);
  }
  .chip.tone-warn {
    background: var(--warn-bg);
    color: var(--warn);
  }
  .chip.tone-error {
    background: var(--error-bg);
    color: var(--error);
  }
  .tone-error[role='alert'] {
    color: var(--error);
  }
  .warnings {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
  }
  .warning {
    background: var(--warn-bg);
    color: var(--warn);
    border-radius: var(--radius-m);
    padding: var(--space-2) var(--space-3);
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2);
  }
  summary {
    cursor: pointer;
    font-weight: 600;
  }
  h3 {
    margin: var(--space-4) 0 var(--space-2);
    font-size: var(--text-m);
  }
  dl {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: var(--space-1) var(--space-4);
    margin: 0;
  }
  dt {
    color: var(--text-muted);
  }
  dd {
    margin: 0;
  }
  .models {
    margin: var(--space-4) 0 0;
    padding-left: var(--space-4);
  }
  footer {
    text-align: center;
    margin-top: auto;
  }
</style>
