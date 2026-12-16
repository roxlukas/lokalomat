<script lang="ts">
  import Cpu from 'phosphor-svelte/lib/CpuIcon';
  import Desktop from 'phosphor-svelte/lib/DesktopIcon';
  import Plus from 'phosphor-svelte/lib/PlusIcon';
  import Sparkle from 'phosphor-svelte/lib/SparkleIcon';
  import Trash from 'phosphor-svelte/lib/TrashIcon';
  import BrandMark from '../lib/components/BrandMark.svelte';
  import { PRO_URL } from '../lib/external';
  import { t } from '../lib/i18n/index.svelte';
  import { api, describe, inApp, type Computers } from './api';
  import MobileInspector from './MobileInspector.svelte';
  import { phone } from './phone.svelte';

  const SITE_URL = 'https://aitransformation.pl';

  /**
   * Settings: the paired computers (add, forget), the models on this phone,
   * a small Lokalomat Pro banner (only while no Pro computer is paired) and "About".
   */
  let {
    computers,
    onClose,
    onAdd,
    onModels,
    onChanged,
    canUsePhone,
  }: {
    computers: Computers;
    onClose: () => void;
    onAdd: () => void;
    onModels: () => void;
    /** A computer was forgotten: the app reloads its state. */
    onChanged: () => void | Promise<void>;
    canUsePhone: boolean;
  } = $props();

  let asking = $state<{ id: string; name: string } | null>(null);
  let error = $state('');
  let version = $state('');

  $effect(() => {
    if (!inApp) return;
    void import('@tauri-apps/api/app')
      .then((m) => m.getVersion())
      .then((v) => (version = v))
      .catch(() => {});
  });

  /** In the app links open in the system browser, not in the WebView. */
  async function openLink(e: MouseEvent, url: string) {
    if (!inApp) return;
    e.preventDefault();
    const { openUrl } = await import('@tauri-apps/plugin-opener');
    await openUrl(url).catch(() => undefined);
  }

  async function forget() {
    if (!asking) return;
    const { id } = asking;
    asking = null;
    error = '';
    try {
      await api.computerRemove(id);
      await onChanged();
    } catch (e) {
      error = describe(e);
    }
  }
</script>

<div class="settings" role="dialog" aria-modal="true" aria-labelledby="settings-title">
  <header>
    <h2 id="settings-title">{t('mobile.settings.title')}</h2>
    <button type="button" class="btn" onclick={onClose}>{t('common.close')}</button>
  </header>

  {#if error}<p class="note note-error" role="alert">{error}</p>{/if}

  {#if !phone.pro}
    <a class="pro" href={PRO_URL} target="_blank" rel="noopener" onclick={(e) => openLink(e, PRO_URL)}>
      <Sparkle size={20} aria-hidden="true" />
      <span class="pro-text">{t('mobile.settings.proText')}</span>
      <span class="pro-action">{t('mobile.settings.proAction')}</span>
    </a>
  {/if}

  <section aria-labelledby="computers-title">
    <h3 id="computers-title">{t('mobile.settings.computers')}</h3>
    {#each computers.list as c (c.id)}
      <div class="row">
        <Desktop size={22} aria-hidden="true" />
        <div class="what">
          <strong>{c.name}</strong>
          <span class="muted small">{c.address}</span>
        </div>
        <button
          type="button"
          class="icon-btn danger"
          aria-label={t('mobile.forget')}
          title={t('mobile.forget')}
          onclick={() => (asking = { id: c.id, name: c.name })}
        >
          <Trash size={20} aria-hidden="true" />
        </button>
      </div>
    {:else}
      <p class="muted small">{t('mobile.settings.noComputers')}</p>
    {/each}
    <button type="button" class="btn big" onclick={onAdd}>
      <Plus size={20} aria-hidden="true" />{t('mobile.settings.addComputer')}
    </button>
  </section>

  {#if canUsePhone}
    <section aria-labelledby="models-title">
      <h3 id="models-title">{t('mobile.settings.models')}</h3>
      <button type="button" class="btn big" onclick={onModels}>
        <Cpu size={20} aria-hidden="true" />{t('mobile.settings.manageModels')}
      </button>
    </section>

    <MobileInspector />
  {/if}

  <section aria-labelledby="look-title">
    <h3 id="look-title">{t('mobile.settings.look')}</h3>
    <label class="switch">
      <span>{t('settings.seasonal.title')}</span>
      <input type="checkbox" role="switch" checked={phone.seasonal} onchange={(e) => (phone.seasonal = e.currentTarget.checked)} />
    </label>
    <p class="muted small tip">{t('settings.seasonal.hint')}</p>
  </section>

  <section class="about" aria-labelledby="about-title">
    <h3 id="about-title">{t('mobile.settings.about')}</h3>
    <div class="about-head">
      <BrandMark size={28} pro={phone.pro} />
      <div>
        <strong>{t('mobile.settings.appName')}</strong>
        {#if version}<span class="muted small">{t('mobile.settings.version', { version })}</span>{/if}
      </div>
    </div>
    <p class="muted small">{t('mobile.settings.aboutApp')}</p>
    <p class="small">
      {t('mobile.settings.company')}<br />
      <a href={SITE_URL} target="_blank" rel="noopener" onclick={(e) => openLink(e, SITE_URL)}>{t('mobile.settings.site')}</a>
    </p>
    <p class="muted small">{t('mobile.settings.license')}</p>
  </section>
</div>

{#if asking}
  <div class="sheet-backdrop">
    <div class="sheet" role="alertdialog" aria-modal="true" aria-labelledby="forget-title" aria-describedby="forget-body">
      <h2 id="forget-title">{t('mobile.forgetConfirm.title', { name: asking.name })}</h2>
      <p id="forget-body" class="muted">{t('mobile.forgetConfirm.body')}</p>
      <div class="sheet-actions">
        <button type="button" class="btn" onclick={() => (asking = null)}>{t('common.cancel')}</button>
        <button type="button" class="btn btn-danger" onclick={forget}>{t('mobile.forgetConfirm.confirm')}</button>
      </div>
    </div>
  </div>
{/if}

<style>
  .settings {
    position: fixed;
    inset: 0;
    z-index: 25;
    display: grid;
    align-content: start;
    gap: var(--space-4);
    padding: 0 max(var(--space-4), var(--safe-right)) max(var(--space-6), var(--safe-bottom))
      max(var(--space-4), var(--safe-left));
    overflow-y: auto;
    background: var(--bg);
  }

  /* Stays on top while the long Inspector scrolls, so nothing slides under the status bar. */
  header {
    position: sticky;
    top: 0;
    z-index: 1;
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: max(var(--space-8), var(--safe-top)) 0 var(--space-2);
    background: var(--bg);
  }

  h2 {
    font-size: var(--text-l);
  }

  h3 {
    margin-bottom: var(--space-2);
    font-size: var(--text-m, 1rem);
  }

  section {
    display: grid;
    gap: var(--space-2);
  }

  .pro {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    min-height: 48px;
    padding: var(--space-2) var(--space-3);
    border: 1px solid var(--border);
    border-radius: var(--radius-m);
    background: var(--accent-soft);
    color: var(--text);
    font-size: var(--text-s);
    text-decoration: none;
  }

  .pro-text {
    flex: 1;
    min-width: 0;
  }

  .pro-action {
    flex: none;
    font-weight: 600;
    color: var(--accent);
  }

  .switch {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
    min-height: 48px;
    font-weight: 500;
  }

  .switch input {
    appearance: none;
    position: relative;
    flex: none;
    width: 44px;
    height: 24px;
    margin: 0;
    border-radius: var(--radius-pill);
    background: var(--border-strong);
    cursor: pointer;
    transition: background var(--dur-fast) var(--ease);
  }

  .switch input::after {
    content: '';
    position: absolute;
    top: 2px;
    left: 2px;
    width: 20px;
    height: 20px;
    border-radius: 50%;
    background: var(--surface);
    transition: transform var(--dur-fast) var(--ease);
  }

  .switch input:checked {
    background: var(--accent);
  }

  .switch input:checked::after {
    transform: translateX(20px);
  }

  .tip {
    margin: 0;
  }

  .about {
    padding-top: var(--space-4);
    border-top: 1px solid var(--border);
  }

  .about-head {
    display: flex;
    align-items: center;
    gap: var(--space-3);
  }

  .about-head div {
    display: grid;
  }

  .about p {
    margin: 0;
  }

  .row {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    padding: var(--space-3);
    border: 1px solid var(--border);
    border-radius: var(--radius-m);
    background: var(--surface);
  }

  .what {
    display: grid;
    flex: 1;
    min-width: 0;
  }

  .muted {
    color: var(--text-muted);
  }

  .small {
    font-size: var(--text-s);
  }

  .big {
    justify-content: center;
    width: 100%;
    min-height: 52px;
  }

  .icon-btn {
    min-width: 48px;
    min-height: 48px;
  }

  .sheet-backdrop {
    position: fixed;
    inset: 0;
    z-index: 40;
    display: flex;
    align-items: flex-end;
    background: color-mix(in srgb, var(--bg) 60%, transparent);
  }

  .sheet {
    display: grid;
    gap: var(--space-3);
    width: 100%;
    max-width: var(--column);
    margin-inline: auto;
    padding: var(--space-5) var(--space-4) max(var(--space-6), var(--safe-bottom));
    border-top: 1px solid var(--border);
    border-radius: var(--radius-l) var(--radius-l) 0 0;
    background: var(--surface);
  }

  .sheet h2 {
    font-size: var(--text-l);
  }

  .sheet-actions {
    display: flex;
    justify-content: flex-end;
    gap: var(--space-2);
  }

  /* Tablets (ADR 0061): a centred column. */
  @media (min-width: 600px) {
    .settings {
      padding-inline: max(var(--space-4), var(--safe-left), calc((100% - var(--column)) / 2));
    }
  }
</style>
