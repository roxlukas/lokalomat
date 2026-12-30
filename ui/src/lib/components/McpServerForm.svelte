<script lang="ts">
  import { studioIpc } from '../ipc.studio';
  import Plus from '@lucide/svelte/icons/plus';
  import X from '@lucide/svelte/icons/x';
  import FolderSearch from '@lucide/svelte/icons/folder-search';
  import PlugZap from '@lucide/svelte/icons/plug-zap';
  import Globe from '@lucide/svelte/icons/globe';
  import { open as openDialog } from '@tauri-apps/plugin-dialog';
  import { t } from '../i18n/index.svelte';
  import { inTauri, ipc, type KeyValue, type McpServerConfig, type McpTestResult } from '../ipc';
  import { BASIC_TEMPLATES, isBuiltin, joinArgs, splitArgs, TEMPLATES, template, type TemplateId } from '../mcp.svelte';
  import { settings } from '../settings.svelte';
  import { describeError } from '../feedback';

  let { initial, onSaved, onCancel }: { initial: McpServerConfig | null; onSaved: () => void; onCancel: () => void } = $props();

  // The form edits a copy of the value it was opened with.
  // svelte-ignore state_referenced_locally
  const start: McpServerConfig = structuredClone($state.snapshot(initial) ?? template('grafana-local'));
  const editing = start.id !== 0;
  let config = $state<McpServerConfig>(start);
  let chosen = $state<TemplateId | null>(editing ? null : 'grafana-local');
  let argsText = $state(start.transport.kind === 'stdio' ? joinArgs(start.transport.args) : '');
  let busy = $state(false);
  let test = $state<{ ok: McpTestResult } | { error: string } | null>(null);
  let error = $state('');

  let expert = $derived(settings.value.expert);
  let templates = $derived(expert ? TEMPLATES : BASIC_TEMPLATES);
  let builtin = $derived(isBuiltin(config));

  /** Simple fields for built-in servers map onto environment variables. */
  function envEntry(key: string) {
    return config.transport.kind === 'stdio' ? config.transport.env.find((e) => e.key === key) : undefined;
  }

  function choose(id: TemplateId) {
    chosen = id;
    config = template(id);
    argsText = '';
    test = null;
  }

  function sync() {
    if (config.transport.kind === 'stdio') config.transport.args = splitArgs(argsText);
  }

  async function pickExe() {
    const path = await openDialog({ multiple: false, directory: false, title: t('mcp.form.pickExe') });
    if (typeof path === 'string' && config.transport.kind === 'stdio') config.transport.command = path;
  }

  function addPair(list: KeyValue[]) {
    list.push({ key: '', value: '', secret: false });
  }

  async function runTest() {
    sync();
    busy = true;
    test = null;
    try {
      test = { ok: await studioIpc.mcpTest($state.snapshot(config)) };
    } catch (e) {
      test = { error: describeError(e) };
    } finally {
      busy = false;
    }
  }

  async function save(e: SubmitEvent) {
    e.preventDefault();
    sync();
    busy = true;
    error = '';
    try {
      await studioIpc.mcpSave($state.snapshot(config));
      onSaved();
    } catch (err) {
      error = describeError(err);
    } finally {
      busy = false;
    }
  }
</script>

{#snippet pairs(list: KeyValue[], label: string)}
  <fieldset class="pairs">
    <legend>{label}</legend>
    {#each list as pair, i (i)}
      <div class="pair">
        <input aria-label={t('mcp.form.key')} placeholder={t('mcp.form.key')} bind:value={pair.key} spellcheck="false" />
        <input
          aria-label={t('mcp.form.value')}
          type={pair.secret ? 'password' : 'text'}
          placeholder={pair.secret && editing ? t('mcp.form.secretKept') : t('mcp.form.value')}
          bind:value={pair.value}
          spellcheck="false"
          autocomplete="off"
        />
        <label class="secret"><input type="checkbox" bind:checked={pair.secret} />{t('mcp.form.secret')}</label>
        <button type="button" class="icon-btn sm danger" aria-label={t('mcp.form.remove')} onclick={() => list.splice(i, 1)}><X size={14} aria-hidden="true" /></button>
      </div>
    {/each}
    <button type="button" class="btn small" onclick={() => addPair(list)}><Plus size={14} aria-hidden="true" />{t('mcp.form.add')}</button>
  </fieldset>
{/snippet}

<form class="form" onsubmit={save}>
  <h2>{editing ? t('mcp.form.editTitle') : t('mcp.form.addTitle')}</h2>

  {#if !editing}
    <div class="templates" role="radiogroup" aria-label={t('mcp.form.template')}>
      {#each templates as id (id)}
        <button type="button" role="radio" aria-checked={chosen === id} class="chip" class:active={chosen === id} onclick={() => choose(id)}>
          {t(`mcp.templates.${id}`)}
        </button>
      {/each}
    </div>
  {/if}

  <label class="field">
    <span>{t('mcp.form.name')}</span>
    <input bind:value={config.name} required />
  </label>

  {#if builtin}
    <p class="note note-info">{t('mcp.form.builtinNote')}</p>
    {@const url = envEntry('GRAFANA_URL')}
    {@const token = envEntry('GRAFANA_SERVICE_ACCOUNT_TOKEN')}
    {#if url}
      <label class="field">
        <span>{t('mcp.form.grafanaUrl')}</span>
        <input bind:value={url.value} required spellcheck="false" placeholder="https://grafana.example.com" />
      </label>
    {/if}
    {#if token}
      <label class="field">
        <span>{t('mcp.form.grafanaToken')}</span>
        <input
          type="password"
          bind:value={token.value}
          autocomplete="off"
          spellcheck="false"
          required={!editing}
          placeholder={editing ? t('mcp.form.secretKept') : 'glsa_…'}
        />
      </label>
    {/if}
    {#if expert && config.transport.kind === 'stdio'}
      <label class="field">
        <span>{t('mcp.form.args')}</span>
        <input bind:value={argsText} spellcheck="false" placeholder="-t stdio" />
      </label>
      {@render pairs(config.transport.env, t('mcp.form.env'))}
    {/if}
  {:else if config.transport.kind === 'stdio'}
    <label class="field">
      <span>{t('mcp.form.command')}</span>
      <span class="row">
        <input bind:value={config.transport.command} required spellcheck="false" placeholder="mcp-grafana.exe" />
        {#if inTauri}<button type="button" class="btn" onclick={pickExe}><FolderSearch size={16} aria-hidden="true" />{t('mcp.form.browse')}</button>{/if}
      </span>
    </label>
    <label class="field">
      <span>{t('mcp.form.args')}</span>
      <input bind:value={argsText} spellcheck="false" placeholder="-t stdio" />
    </label>
    {@render pairs(config.transport.env, t('mcp.form.env'))}
  {:else}
    <p class="note note-warn"><Globe size={14} aria-hidden="true" /> {t('mcp.remoteWarning')}</p>
    <label class="field">
      <span>{t('mcp.form.url')}</span>
      <input bind:value={config.transport.url} required spellcheck="false" placeholder="https://…/mcp" />
    </label>
    <label class="field">
      <span>{t('mcp.form.bearer')}</span>
      <input
        type="password"
        autocomplete="off"
        value={config.transport.bearer ?? ''}
        placeholder={editing && config.transport.bearer !== null ? t('mcp.form.secretKept') : ''}
        oninput={(e) => config.transport.kind === 'http' && (config.transport.bearer = e.currentTarget.value || (editing ? '' : null))}
      />
    </label>
    {@render pairs(config.transport.headers, t('mcp.form.headers'))}
  {/if}

  {#if test}
    {#if 'ok' in test}
      <div class="note note-ok" role="status">
        <strong>{t('mcp.form.testOk', { name: test.ok.server_name || config.name, version: test.ok.server_version, count: test.ok.tools.length })}</strong>
        <p class="tools">{test.ok.tools.map((x) => x.name).join(', ')}</p>
      </div>
    {:else}
      <p class="note note-error" role="alert">{test.error}</p>
    {/if}
  {/if}
  {#if error}<p class="note note-error" role="alert">{error}</p>{/if}

  <div class="actions">
    <button type="button" class="btn" onclick={runTest} disabled={busy || !inTauri}><PlugZap size={16} aria-hidden="true" />{t('mcp.form.test')}</button>
    <span class="spacer"></span>
    <button type="button" class="btn" onclick={onCancel}>{t('common.cancel')}</button>
    <button type="submit" class="btn btn-primary" disabled={busy || !inTauri}>{t('mcp.form.save')}</button>
  </div>
</form>

<style>
  .form {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    padding: var(--space-5);
    border: 1px solid var(--accent);
    border-radius: var(--radius-l);
    background: var(--surface);
  }

  h2 {
    font-size: var(--text-l);
  }

  .templates {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2);
  }

  .chip {
    padding: 3px var(--space-3);
    border: 1px solid var(--border);
    border-radius: var(--radius-pill);
    background: var(--surface);
    font-size: var(--text-s);
  }

  .chip.active {
    border-color: var(--accent);
    background: var(--accent);
    color: var(--accent-contrast);
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: var(--text-s);
  }

  .field > span:first-child,
  legend {
    font-weight: 600;
  }

  .row {
    display: flex;
    gap: var(--space-2);
  }

  .row input:not([type='checkbox']) {
    flex: 1;
  }

  input:not([type='checkbox']) {
    flex: none;
    min-width: 0;
    font-family: var(--font-mono);
    font-size: var(--text-s);
  }

  .pairs {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    margin: 0;
    padding: 0;
    border: 0;
    font-size: var(--text-s);
  }

  .pair {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1.4fr) auto auto;
    gap: var(--space-2);
    align-items: center;
  }

  .secret {
    display: flex;
    gap: 4px;
    align-items: center;
    white-space: nowrap;
  }

  .pairs .btn,
  .btn.small {
    align-self: flex-start;
    min-height: 30px;
    font-size: var(--text-s);
  }

  .icon-btn.sm {
    width: 28px;
    height: 28px;
  }

  .tools {
    margin-top: 4px;
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    overflow-wrap: anywhere;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2);
  }

  .spacer {
    flex: 1;
  }

  .note {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
</style>
