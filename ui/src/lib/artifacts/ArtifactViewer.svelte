<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import CaretLeft from 'phosphor-svelte/lib/CaretLeftIcon';
  import CaretRight from 'phosphor-svelte/lib/CaretRightIcon';
  import Code from 'phosphor-svelte/lib/CodeIcon';
  import DownloadSimple from 'phosphor-svelte/lib/DownloadSimpleIcon';
  import Eye from 'phosphor-svelte/lib/EyeIcon';
  import Play from 'phosphor-svelte/lib/PlayIcon';
  import Stop from 'phosphor-svelte/lib/StopIcon';
  import X from 'phosphor-svelte/lib/XIcon';
  import ArrowsOut from 'phosphor-svelte/lib/ArrowsOutIcon';
  import ArrowsIn from 'phosphor-svelte/lib/ArrowsInIcon';
  import { t } from '../i18n/index.svelte';
  import { renderMarkdown } from '../markdown';
  import { fileName, toHtml, toMarkdown, type Artifact, type ArtifactActions, type ArtifactFormat } from './artifacts';
  import { hasProgram, needsInternet, runnableHtml } from './runnable';

  /**
   * An artifact on the full screen (ADR 0049). Markdown is a white document page;
   * HTML is shown as the page it is, in a sandbox without scripts (model output is untrusted).
   * "Uruchom" hands a page with scripts to a sealed player outside the app (ADR 0073).
   * `versions` (oldest first) are all versions of the document: arrows step through them (ADR 0050).
   * `docked` (the computer, ADR 0051): a panel beside the chat; `onFull` switches it to the
   * whole window and back.
   */
  let {
    artifact,
    versions = [],
    actions = {},
    onClose,
    docked = false,
    onFull,
  }: {
    artifact: Artifact;
    versions?: Artifact[];
    actions?: ArtifactActions;
    onClose: () => void;
    docked?: boolean;
    onFull?: () => void;
  } = $props();

  /** The version picked with the arrows; null = the one whose chip was tapped. */
  let picked = $state<number | null>(null);
  const list = $derived(versions.length ? versions : [artifact]);
  const shown = $derived((picked !== null ? list[picked] : undefined) ?? artifact);
  const position = $derived(Math.max(0, list.findIndex((v) => (v.version ?? 1) === (shown.version ?? 1))));

  let raw = $state(false);
  let menu = $state(false);
  let note = $state('');

  /** Only where a sealed player exists; never a fallback that runs scripts in here. */
  const program = $derived(!!actions.run && shown.type === 'html' && hasProgram(shown.content));
  const online = $derived(program && needsInternet(shown.content));
  let running = $state(false);

  /** One yes = this version, once: the next look at the document asks again. */
  async function run() {
    if (!actions.run || running) return;
    note = '';
    running = true;
    try {
      await actions.run(t('mobile.artifact.runTitle', { title: shown.title }), runnableHtml(shown.content));
    } catch (e) {
      note = actions.describe ? actions.describe(e) : String(e);
    } finally {
      running = false;
    }
  }

  function stop() {
    if (running) void actions.stop?.();
  }

  /** Another version is another program. */
  function pick(index: number) {
    stop();
    picked = index;
  }

  onDestroy(stop);

  const formats: ArtifactFormat[] = ['html', 'md', 'pdf'];

  onMount(() => {
    const key = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return;
      if (menu) menu = false;
      else if (!docked && onFull) onFull();
      else if (!docked) onClose();
    };
    window.addEventListener('keydown', key);
    return () => window.removeEventListener('keydown', key);
  });

  function label(f: ArtifactFormat): string {
    const name = t(`mobile.artifact.formats.${f}`);
    return f === shown.type ? t('mobile.artifact.original', { format: name }) : name;
  }

  async function download(format: ArtifactFormat) {
    menu = false;
    note = '';
    try {
      if (format === 'pdf') {
        await (actions.printPdf ?? printInPage)(shown.title, toHtml(shown));
        return;
      }
      const text = format === 'html' ? toHtml(shown) : toMarkdown(shown);
      const name = fileName(shown, format);
      if (!actions.saveText) {
        const url = URL.createObjectURL(new Blob([text], { type: format === 'html' ? 'text/html' : 'text/markdown' }));
        const a = Object.assign(document.createElement('a'), { href: url, download: name });
        a.click();
        URL.revokeObjectURL(url);
        return;
      }
      if (await actions.saveText(name, text)) note = t('jobs.saved');
    } catch (e) {
      note = actions.describe ? actions.describe(e) : String(e);
    }
  }

  /**
   * PDF without a native print path (the computer, a browser): the page in a hidden,
   * script-less frame and the webview's print dialog, where "Save as PDF" makes the file.
   */
  function printInPage(title: string, html: string): Promise<void> {
    const frame = document.createElement('iframe');
    frame.setAttribute('sandbox', 'allow-modals allow-same-origin');
    frame.title = title;
    frame.style.cssText = 'position:fixed;width:0;height:0;border:0;opacity:0';
    frame.srcdoc = html;
    return new Promise((resolve) => {
      frame.onload = () => {
        frame.contentWindow?.print();
        setTimeout(() => {
          frame.remove();
          resolve();
        }, 1000);
      };
      document.body.appendChild(frame);
    });
  }
</script>

<div
  class="viewer"
  class:docked
  role={docked ? 'complementary' : 'dialog'}
  aria-modal={docked ? undefined : true}
  aria-labelledby="artifact-title"
>
  <header>
    <h2 id="artifact-title">{shown.title}</h2>
    <button
      type="button"
      class="icon"
      aria-pressed={raw}
      aria-label={raw ? t('mobile.artifact.render') : t('mobile.artifact.raw')}
      title={raw ? t('mobile.artifact.render') : t('mobile.artifact.raw')}
      onclick={() => (raw = !raw)}
    >
      {#if raw}<Eye size={24} aria-hidden="true" />{:else}<Code size={24} aria-hidden="true" />{/if}
    </button>
    <div class="menu-wrap">
      <button
        type="button"
        class="icon"
        aria-haspopup="menu"
        aria-expanded={menu}
        aria-label={t('mobile.artifact.download')}
        title={t('mobile.artifact.download')}
        onclick={() => (menu = !menu)}
      >
        <DownloadSimple size={24} aria-hidden="true" />
      </button>
      {#if menu}
        <div class="menu" role="menu">
          {#each formats as f (f)}
            <button type="button" role="menuitem" onclick={() => void download(f)}>{label(f)}</button>
          {/each}
        </div>
      {/if}
    </div>
    {#if onFull}
      <button
        type="button"
        class="icon"
        aria-label={docked ? t('mobile.artifact.fullScreen') : t('mobile.artifact.beside')}
        title={docked ? t('mobile.artifact.fullScreen') : t('mobile.artifact.beside')}
        onclick={onFull}
      >
        {#if docked}<ArrowsOut size={22} aria-hidden="true" />{:else}<ArrowsIn size={22} aria-hidden="true" />{/if}
      </button>
    {/if}
    <button type="button" class="icon" aria-label={t('common.close')} title={t('common.close')} onclick={onClose}>
      <X size={24} aria-hidden="true" />
    </button>
  </header>
  {#if list.length > 1}
    <nav class="versions" aria-label={t('mobile.artifact.versions')}>
      <button type="button" class="icon" disabled={position === 0} aria-label={t('mobile.artifact.older')} title={t('mobile.artifact.older')} onclick={() => pick(position - 1)}>
        <CaretLeft size={22} aria-hidden="true" />
      </button>
      <span>{t('mobile.artifact.version', { n: position + 1, total: list.length })}</span>
      <button type="button" class="icon" disabled={position >= list.length - 1} aria-label={t('mobile.artifact.newer')} title={t('mobile.artifact.newer')} onclick={() => pick(position + 1)}>
        <CaretRight size={22} aria-hidden="true" />
      </button>
    </nav>
  {/if}
  {#if note}<p class="note small" role="status">{note}</p>{/if}
  {#if program}
    <div class="program">
      <p class="small" role="status">
        {running ? t('mobile.artifact.running') : online ? t('mobile.artifact.needsInternet') : t('mobile.artifact.hasProgram')}
      </p>
      {#if running}
        <button type="button" class="btn" onclick={stop}><Stop size={18} aria-hidden="true" />{t('mobile.artifact.stop')}</button>
      {:else}
        <button type="button" class="btn btn-primary" title={t('mobile.artifact.runHint')} onclick={() => void run()}>
          <Play size={18} aria-hidden="true" />{t('mobile.artifact.run')}
        </button>
      {/if}
    </div>
  {/if}

  <div class="body">
    {#if raw}
      <pre class="raw">{shown.content}</pre>
    {:else if shown.type === 'md'}
      <article class="doc">
        <!-- eslint-disable-next-line svelte/no-at-html-tags -- sanitised by renderMarkdown (DOMPurify) -->
        {@html renderMarkdown(shown.content)}
      </article>
    {:else}
      <!-- No sandbox flags: no scripts, no forms, no navigation of the app, its own origin. -->
      <iframe title={shown.title} sandbox="" srcdoc={shown.content}></iframe>
    {/if}
  </div>
</div>

<style>
  .viewer {
    position: fixed;
    inset: 0;
    z-index: 50;
    display: flex;
    flex-direction: column;
    background: var(--bg);
    padding-top: var(--safe-top, env(safe-area-inset-top, 0px));
    padding-bottom: var(--safe-bottom, env(safe-area-inset-bottom, 0px));
  }

  /* Beside the chat on the computer: a column, not an overlay. */
  .viewer.docked {
    position: relative;
    inset: auto;
    z-index: auto;
    height: 100%;
    min-width: 0;
    border-left: 1px solid var(--border);
    padding: 0;
  }

  .versions {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: var(--space-2);
    padding: var(--space-1) var(--space-2);
    border-bottom: 1px solid var(--border);
    color: var(--text-muted);
    font-size: var(--text-s);
  }

  .versions .icon:disabled {
    opacity: 0.35;
  }

  header {
    display: flex;
    align-items: center;
    gap: var(--space-1);
    padding: var(--space-1) var(--space-2);
    border-bottom: 1px solid var(--border);
  }

  h2 {
    flex: 1;
    min-width: 0;
    margin: 0;
    overflow: hidden;
    font-size: var(--text-m, 1rem);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 44px;
    height: 44px;
    padding: 0;
    border: 0;
    border-radius: var(--radius-pill);
    background: none;
    color: var(--text);
  }

  .icon:active,
  .icon[aria-pressed='true'],
  .icon[aria-expanded='true'] {
    background: var(--surface-2);
  }

  .menu-wrap {
    position: relative;
  }

  .menu {
    position: absolute;
    top: 100%;
    right: 0;
    z-index: 1;
    display: grid;
    min-width: 12rem;
    padding: var(--space-1);
    border: 1px solid var(--border);
    border-radius: var(--radius-m);
    background: var(--surface);
    box-shadow: var(--shadow);
  }

  .menu button {
    min-height: 44px;
    padding: 0 var(--space-3);
    border: 0;
    border-radius: var(--radius-s);
    background: none;
    color: var(--text);
    text-align: left;
  }

  .menu button:active {
    background: var(--surface-2);
  }

  .note {
    margin: var(--space-2);
  }

  .program {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
    padding: var(--space-2) var(--space-3);
    border-bottom: 1px solid var(--border);
    background: var(--surface);
  }

  .program p {
    margin: 0;
    color: var(--text-muted);
  }

  .program .btn {
    flex: none;
    min-height: 44px;
  }

  .small {
    font-size: var(--text-s);
  }

  .body {
    flex: 1;
    min-height: 0;
    overflow: auto;
  }

  .raw {
    margin: 0;
    padding: var(--space-3);
    font-family: var(--font-mono);
    font-size: var(--text-s);
    white-space: pre-wrap;
    word-break: break-word;
  }

  /* A Markdown artifact reads like a printed page: white, dark text, margins. */
  .doc {
    min-height: 100%;
    padding: 2rem 1.5rem 3rem;
    background: var(--paper);
    color: var(--paper-text);
    font-size: 16px;
    line-height: 1.6;
  }

  .doc :global(pre) {
    overflow-x: auto;
    padding: 0.75rem;
    border-radius: var(--radius-s);
    background: var(--paper-code);
    color: var(--paper-text);
  }

  .doc :global(a) {
    color: var(--paper-link);
  }

  .doc :global(table) {
    border-collapse: collapse;
  }

  .doc :global(th),
  .doc :global(td) {
    padding: 0.35rem 0.6rem;
    border: 1px solid var(--paper-border);
  }

  .doc :global(blockquote) {
    margin: 0;
    padding-left: 1rem;
    border-left: 3px solid var(--paper-border);
    color: var(--paper-muted);
  }

  iframe {
    display: block;
    width: 100%;
    height: 100%;
    border: 0;
    background: var(--paper);
  }
</style>
