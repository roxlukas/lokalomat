<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import ArrowLeft from 'phosphor-svelte/lib/ArrowLeftIcon';
  import CaretDown from 'phosphor-svelte/lib/CaretDownIcon';
  import ChartBar from 'phosphor-svelte/lib/ChartBarIcon';
  import Check from 'phosphor-svelte/lib/CheckIcon';
  import Cpu from 'phosphor-svelte/lib/CpuIcon';
  import DownloadSimple from 'phosphor-svelte/lib/DownloadSimpleIcon';
  import Globe from 'phosphor-svelte/lib/GlobeIcon';
  import ImageSquare from 'phosphor-svelte/lib/ImageSquareIcon';
  import StoredImage from '../lib/components/StoredImage.svelte';
  import { IMAGE_TYPES, MAX_IMAGES, imageFiles, prepareImage } from '../lib/images';
  import { keepImage, readImage, withoutImages } from './images';
  import PaintBrush from 'phosphor-svelte/lib/PaintBrushIcon';
  import Plug from 'phosphor-svelte/lib/PlugIcon';
  import ConsentCard from './ConsentCard.svelte';
  import { consent } from './consent.svelte';
  import { callComputerTool, computerTools, mcpSpecs } from './mcp';
  import { phone } from './phone.svelte';
  import Trash from 'phosphor-svelte/lib/TrashIcon';
  import { getLocale, t } from '../lib/i18n/index.svelte';
  import { readLocal, writeLocal } from '../lib/storage';
  import { api, describe, type Artifact } from './api';
  import { chats } from './chats.svelte';
  import AnswerActions from './AnswerActions.svelte';
  import AnswerBody from './AnswerBody.svelte';
  import { allArtifacts, focusNote, marker, plainText } from '../lib/artifacts/artifacts';
  import { RAW_TOOL_CALL, webChars } from './tools';
  import ChatComposer from './ChatComposer.svelte';
  import { follow } from './follow';
  import MobileChatBar from './MobileChatBar.svelte';
  import { source } from './source.svelte';
  import AnswerExtras from './AnswerExtras.svelte';
  import { pictureMaker } from './imageTool';
  import { endTool, hasAnswer, settleTools, startTool } from './toolPills';
  import StatusPill from '../lib/components/StatusPill.svelte';
  import type { ChatPhase } from '../lib/toolUse';
  import StatsPanel from './StatsPanel.svelte';
  import { viewStats, type StatsView } from './stats';
  import { ThinkFilter } from './think';
  import { chooseTools, gigabytes, local, percent, type PhoneModel, type PhoneModels, type Progress } from './local';
  import { engineKey, readFacts, readPhoneParams, rememberFacts } from './localParams';
  import { share, sharedQuestion, type SharedItem, type SharedQuestion } from './share.svelte';

  /** Chat with a model that runs on the phone itself (ADR 0038): no computer, no network. */
  const CHOSEN_KEY = 'lokalsi.mobile.local.model';
  const STATS_KEY = 'lokalsi.mobile.local.stats';
  const WEB_KEY = 'lokalsi.mobile.local.web';

  /** `onModelsClosed`: the user left the list of models for the chat (back button or the chat list). */
  let { onModelsClosed }: { onModelsClosed?: () => void } = $props();

  let info = $state<PhoneModels | null>(null);
  let chosen = $state(readLocal<string>(CHOSEN_KEY, ''));
  let loadedId = '';
  let managing = $state(false);
  let input = $state('');
  let error = $state('');
  /** The status pill (ADR 0071); null while the answer is written or a tool runs (it has its own pill). */
  let phase = $state<ChatPhase | null>(null);
  /** Stops a picture the computer makes for the running answer. */
  let stopTools = new AbortController();
  let busy = $state(false);
  let progress = $state<Record<string, Progress>>({});
  /** Deleting takes two taps: the first asks, the second deletes. */
  let confirmDelete = $state('');
  /** The stats panel above the input (its button sits in the input box). */
  let showStats = $state(readLocal<boolean>(STATS_KEY, false) === true);
  /** How the last answer went; kept for this screen only. */
  let lastStats = $state<StatsView | null>(null);
  /** The globe button: the model may read web pages (ADR 0050); off until the user turns it on. */
  let web = $state(readLocal<boolean>(WEB_KEY, false) === true);
  /** The document the user opened last in this chat: the model gets its text for edits. */
  let focusId = $state<number | null>(null);
  /** Every document of the open chat, all versions, for the viewer. */
  const everyArtifact = $derived(allArtifacts(chats.messages));
  /** Seconds each answer of the open chat took, by message index (not saved). */
  let took = $state<Record<number, number>>({});

  // Another chat was opened: the times belong to the old one.
  $effect(() => {
    void chats.currentId;
    took = {};
    focusId = null;
  });

  const installed = $derived(info?.models.filter((m) => m.installed) ?? []);
  const current = $derived(installed.find((m) => m.id === chosen) ?? installed[0]);
  /** Whether the image part failed to load last time, by model id (then no image controls). */
  let noVision = $state<Record<string, boolean>>(
    Object.fromEntries(Object.entries(readFacts()).map(([id, f]) => [id, f.vision === false])),
  );
  /** The chosen model reads images (ADR 0054); otherwise there are no image controls. */
  const vision = $derived(!!current?.vision && !noVision[current.id]);
  /** Images waiting to go with the next question, as `data:` URIs. */
  let attachments = $state<string[]>([]);
  let picker = $state<HTMLInputElement>();
  $effect(() => {
    if (!vision && attachments.length) attachments = [];
  });

  async function pickImages(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    const files = imageFiles(input.files).slice(0, MAX_IMAGES - attachments.length);
    input.value = '';
    try {
      const uris = await Promise.all(files.map((f) => prepareImage(f)));
      attachments = [...attachments, ...uris].slice(0, MAX_IMAGES);
    } catch (err) {
      error = describe(err);
    }
  }

  onMount(refresh);
  // The computer's MCP tools (ADR 0051), when a Pro computer is paired and reachable.
  onMount(() => {
    if (!phone.tools.length) void computerTools().then((tools) => (phone.tools = tools));
    // Pictures come from the paired computer too (ADR 0071); not paired or away: no button.
    if (!phone.images) void api.info().then((i) => (phone.images = i.modes.includes('image')), () => undefined);
  });

  // A download started before this screen opened (it runs on in the background):
  // follow it through the list until it ends.
  $effect(() => {
    const away = info?.models.some((m) => m.downloading && !progress[m.id]);
    if (!away) return;
    const timer = setInterval(() => void refresh(), 2000);
    return () => clearInterval(timer);
  });

  // Settings, "Manage models": open the list (this screen may already be on display).
  $effect(() => {
    if (source.openModels) {
      source.openModels = false;
      managing = true;
      void refresh();
    }
  });

  // A chat picked or started from the list (side panel or drawer): back to the chat.
  let seenPick = chats.picked;
  $effect(() => {
    const picked = chats.picked;
    if (picked === seenPick) return;
    seenPick = picked;
    if (managing && current) closeModels();
  });

  /** Leaves the list of models for the chat. */
  function closeModels() {
    managing = false;
    onModelsClosed?.();
  }

  // The loaded model takes a few GB of memory: free it when this screen goes away.
  onDestroy(() => {
    stopTools.abort();
    void local.cancel().catch(() => undefined);
    void local.unload().catch(() => undefined);
  });

  async function refresh() {
    try {
      info = await local.models();
      const ready = info.models.filter((m) => m.installed);
      if (!ready.some((m) => m.id === chosen)) chosen = ready[0]?.id ?? '';
      // Nothing to chat with yet: start on the list of models.
      if (ready.length === 0) managing = true;
    } catch (e) {
      error = describe(e);
    }
  }

  function description(m: PhoneModel): string {
    return getLocale() === 'pl' ? m.description_pl : m.description_en;
  }

  function use(m: PhoneModel) {
    chosen = m.id;
    writeLocal(CHOSEN_KEY, m.id);
    managing = false;
  }

  async function download(m: PhoneModel) {
    error = '';
    progress[m.id] = { downloaded: m.partial_bytes, total: m.size };
    // The notification keeps the download going with the screen locked (ADR 0048).
    await local.askNotifications();
    try {
      await local.download(m.id, (p) => (progress[m.id] = p), {
        title: t('mobile.local.notifyTitle', { name: m.name }),
        cancel: t('common.cancel'),
        channel: t('mobile.local.notifyChannel'),
      });
      await refresh();
      const fresh = info?.models.find((x) => x.id === m.id);
      if (fresh?.installed && installed.length <= 1) use(fresh);
    } catch (e) {
      const code = typeof e === 'object' && e && 'code' in e ? String((e as { code: string }).code) : '';
      // The user cancelled: not an error.
      if (code !== 'download_cancelled') error = describe(e);
      await refresh();
    } finally {
      delete progress[m.id];
    }
  }

  async function remove(m: PhoneModel) {
    error = '';
    if (confirmDelete !== m.id) {
      confirmDelete = m.id;
      return;
    }
    confirmDelete = '';
    try {
      if (loadedId.startsWith(`${m.id}|`)) {
        await local.unload();
        loadedId = '';
      }
      await local.remove(m.id);
      await refresh();
    } catch (e) {
      error = describe(e);
    }
  }

  // Something shared with "Podsumuj w lokalnym AI" (ADR 0054) once a model is ready.
  $effect(() => {
    if (share.pending && info && current && !managing && !busy) {
      const item = share.take();
      if (item) void runShared(item);
    }
  });

  /** A shared link, text or image: a new chat that starts with it. */
  async function runShared(item: SharedItem) {
    error = '';
    if (item.kind === 'image' && !vision) {
      const seeing = installed.find((m) => m.vision && !noVision[m.id]);
      if (!seeing) {
        error = t('mobile.errors.no_vision');
        return;
      }
      use(seeing);
    }
    chats.startNew();
    busy = true;
    if (item.kind === 'url') phase = 'reading';
    let question: SharedQuestion;
    try {
      question = await sharedQuestion(item, webChars(readPhoneParams().context_tokens));
    } catch (e) {
      error = item.kind === 'url' ? t('mobile.share.pageFailed') : describe(e);
      return;
    } finally {
      busy = false;
      phase = null;
    }
    await send(question);
  }

  /** Sends what is typed, or `shared`: the first question of a shared item. */
  async function send(shared?: SharedQuestion) {
    const images = shared ? shared.images : attachments;
    // An image alone goes with a short question.
    const text = shared ? shared.text : input.trim() || (images.length ? t('chat.image.describe') : '');
    if (!text || busy || !current) return;
    error = '';
    let kept: string[] = [];
    try {
      kept = await Promise.all(images.map(keepImage));
    } catch (e) {
      error = describe(e);
      return;
    }
    if (!shared) {
      input = '';
      attachments = [];
    }
    busy = true;
    const history = $state.snapshot(chats.messages);
    chats.messages = [
      ...chats.messages,
      { role: 'user', content: text, ...(shared ? { label: shared.label } : {}), ...(kept.length ? { images: kept } : {}) },
      { role: 'assistant', content: '' },
    ];
    chats.save();
    const answer = chats.messages.length - 1;
    const stop = (stopTools = new AbortController());
    try {
      // Inspector values (ADR 0047): backend, threads and context need the model loaded again.
      const params = readPhoneParams();
      const wanted = `${current.id}|${engineKey(params)}`;
      if (loadedId !== wanted) {
        phase = 'loading_model';
        loadedId = '';
        const facts = await local.load(current.id, params, current.vision ?? false);
        rememberFacts(current.id, facts);
        // The image part did not start on this phone: text only from now on.
        if (current.vision) noVision[current.id] = facts.vision === false;
        loadedId = wanted;
      }
      phase = 'thinking';
      // Reasoning (`<think>…</think>`) stays hidden; the spinner shows meanwhile.
      const filter = new ThinkFilter(current.thinks ?? false);
      /** The answer ran out of room inside a tool call: the runtime gave its raw text. */
      let cutCall = false;
      const show = (piece: string) => {
        const bubble = chats.messages[answer];
        if (!bubble || !piece || cutCall) return;
        const raw = piece.indexOf(RAW_TOOL_CALL);
        if (raw !== -1) {
          cutCall = true;
          piece = piece.slice(0, raw);
        }
        bubble.content += piece;
      };
      // A shared item's summary shows in the chat, never as a document (ADR 0054).
      const names = chooseTools(params, web, !!shared, phone.images && phone.imagesOn);
      // The computer's MCP tools (Pro, ADR 0051) when the plug button is on; none with a JSON schema.
      const mcp = !shared && phone.toolsOn && !params.json_schema?.trim() ? await computerTools() : [];
      const { cancelled, stats } = await local.generate(
        text,
        // A model that reads text only gets the chat without its images.
        vision ? history : withoutImages(history),
        (piece) => {
          show(filter.push(piece));
          phase = filter.thinking ? 'thinking' : null;
        },
        () => (phase = 'thinking'),
        params,
        {
          names,
          extraSpecs: mcpSpecs(mcp),
          // The model gets the text of one document, so it can change it with artifact_edit.
          note: names.includes('artifact_edit') ? focusNote(history, focusId) : '',
          onCall: (call) => {
            phase = null;
            const bubble = chats.messages[answer];
            if (bubble) startTool(bubble, call);
          },
          onResult: (call, result) => {
            phase = 'thinking';
            const bubble = chats.messages[answer];
            if (bubble) endTool(bubble, call.id, result);
          },
          context: {
            webChars: webChars(params.context_tokens),
            turns: () => $state.snapshot(chats.messages),
            addArtifact: (artifact: Artifact) => {
              // The document goes with the answer; a marker keeps its place in the text (ADR 0049).
              const bubble = chats.messages[answer];
              if (!bubble) return;
              bubble.artifacts = [...(bubble.artifacts ?? []), artifact];
              bubble.content += marker(bubble.artifacts.length - 1);
              focusId = artifact.id ?? null;
              chats.save();
            },
            makeImage: pictureMaker(() => chats.messages[answer], stop.signal, () => chats.save()),
            other: (name, args) => callComputerTool(mcp, name, args, (tool, a) => consent.ask(tool, a)),
          },
        },
        vision ? kept : [],
      );
      if (!cancelled) show(filter.finish());
      if (cutCall) error = t('mobile.local.toolCut');
      if (stats) {
        lastStats = viewStats(stats, params.context_tokens ?? readFacts()[current.id]?.maxContext ?? null);
        took[answer] = stats.totalMs / 1000;
      }
    } catch (e) {
      error = describe(e);
    } finally {
      phase = null;
      busy = false;
      const bubble = chats.messages[answer];
      if (bubble) settleTools(bubble);
      // A reply that never started leaves an empty bubble: drop it.
      if (!hasAnswer(bubble)) chats.messages = chats.messages.slice(0, answer);
      chats.save();
    }
  }

  function stop() {
    consent.answer(false);
    stopTools.abort();
    void local.cancel().catch(() => undefined);
  }

  function toggleWeb() {
    web = !web;
    writeLocal(WEB_KEY, web);
  }

  function toggleStats() {
    showStats = !showStats;
    writeLocal(STATS_KEY, showStats);
  }

</script>

{#if managing || !current}
  <section class="models" aria-labelledby="models-title">
    {#if current}
      <button type="button" class="btn back" onclick={closeModels}>
        <ArrowLeft size={20} aria-hidden="true" />{t('mobile.local.backToChat')}
      </button>
    {/if}
    <h2 id="models-title">{t('mobile.local.chooseTitle')}</h2>
    <p class="muted small">{t('mobile.local.chooseBody')}</p>
    {#if share.pending}<p class="note note-info">{t('mobile.share.needModel')}</p>{/if}
    {#if error}<p class="note note-error" role="alert">{error}</p>{/if}
    {#each info?.models ?? [] as m (m.id)}
      {@const p = progress[m.id] ?? (m.downloading ? { downloaded: m.partial_bytes, total: m.size } : undefined)}
      <article class="card" class:active={current?.id === m.id}>
        <div class="head">
          <strong>{m.name}</strong>
          {#if m.recommended}<span class="badge">{t('mobile.local.recommended')}</span>{/if}
        </div>
        <p class="small muted">{description(m)} · {gigabytes(m.size)}</p>
        {#if m.fit === 'low'}<p class="note note-warn small">{t('mobile.local.low')}</p>{/if}
        {#if p}
          <progress max="100" value={percent(p)} aria-label={t('mobile.local.downloading', { percent: percent(p) })}></progress>
          <p class="small muted">{t('mobile.local.downloading', { percent: percent(p) })}</p>
          <p class="small muted">{t('mobile.local.background')}</p>
          <button type="button" class="btn big" onclick={() => void local.cancelDownload(m.id)}>{t('common.cancel')}</button>
        {:else if m.installed}
          {#if current?.id === m.id}
            <p class="inuse"><Check size={18} aria-hidden="true" />{t('mobile.local.inUse')}</p>
          {:else}
            <button type="button" class="btn btn-primary big" onclick={() => use(m)}>{t('mobile.local.use')}</button>
          {/if}
          <button type="button" class="btn big {confirmDelete === m.id ? 'btn-danger' : 'danger'}" onclick={() => void remove(m)}>
            <Trash size={20} aria-hidden="true" />{confirmDelete === m.id ? t('mobile.local.deleteSure') : t('mobile.local.deleteFree', { size: gigabytes(m.size) })}
          </button>
        {:else}
          <p class="small muted">{t('mobile.local.wifi')}</p>
          <button type="button" class="btn btn-primary big" onclick={() => void download(m)}>
            <DownloadSimple size={20} aria-hidden="true" />{m.partial_bytes > 0 ? t('mobile.local.resume', { size: gigabytes(m.size - m.partial_bytes) }) : t('mobile.local.download', { size: gigabytes(m.size) })}
          </button>
        {/if}
      </article>
    {/each}
    {#if current}
      <button type="button" class="btn big" onclick={closeModels}>{t('common.close')}</button>
    {/if}
  </section>
{:else}
  <MobileChatBar {busy}>
    <button type="button" class="pill" onclick={() => (managing = true)} title={t('mobile.local.change')}>
      <Cpu size={20} aria-hidden="true" /><span class="name">{current.name}</span><CaretDown size={16} weight="bold" aria-hidden="true" />
    </button>
  </MobileChatBar>
  {#if error}<p class="note note-error" role="alert">{error}</p>{/if}
  <div class="chat-stream" aria-live="polite" use:follow>
    {#each chats.messages as m, i (i)}
      <!-- an empty reply is shown as the status line below, not as an empty bubble -->
      {#if m.role !== 'assistant' || hasAnswer(m)}
        <p class="who {m.role}">{m.role === 'user' ? t('chat.you') : current.name}</p>
        {#if m.role === 'assistant'}<AnswerExtras turn={m} part="tools" />{/if}
        <div class="msg {m.role}">
          {#if m.role === 'assistant'}<AnswerBody content={m.content} artifacts={m.artifacts} all={everyArtifact} onOpen={(a) => (focusId = a.id ?? null)} />{:else}{#if m.images?.length}<span class="msg-images">{#each m.images as img (img)}<StoredImage file={img} load={readImage} />{/each}</span>{/if}{m.label ?? m.content}{/if}
        </div>
        {#if m.role === 'assistant'}<AnswerExtras turn={m} part="images" />{/if}
        {#if m.role === 'assistant' && m.content && !(busy && i === chats.messages.length - 1)}
          <AnswerActions answer={plainText(m.content, m.artifacts)} model={current.name} where="phone" seconds={took[i] ?? null} />
        {/if}
      {/if}
    {/each}
    <ConsentCard />
    {#if phase && !consent.pending}<div class="chat-pills"><StatusPill {phase} /></div>{/if}
  </div>
  {#if showStats}<StatsPanel stats={lastStats} />{/if}
  <ChatComposer
    bind:value={input}
    answering={busy && phase !== 'loading_model'}
    disabled={busy}
    stopLabel={t('mobile.local.stop')}
    onSend={() => void send()}
    onStop={stop}
    images={attachments}
    onRemoveImage={(i) => (attachments = attachments.filter((_, j) => j !== i))}
  >
    {#snippet tools()}
      {#if vision}
        <button
          type="button"
          class="round"
          aria-label={t('chat.image.add')}
          title={t('chat.image.add')}
          disabled={attachments.length >= MAX_IMAGES}
          onclick={() => picker?.click()}
        >
          <ImageSquare size={24} aria-hidden="true" />
        </button>
        <input bind:this={picker} type="file" accept={IMAGE_TYPES.join(',')} multiple hidden onchange={pickImages} />
      {/if}
      {#if phone.tools.length}
        <button
          type="button"
          class="round"
          aria-pressed={phone.toolsOn}
          aria-label={t('mobile.computerTools')}
          title={t('mobile.computerTools')}
          onclick={() => (phone.toolsOn = !phone.toolsOn)}
        >
          <Plug size={24} aria-hidden="true" />
        </button>
      {/if}
      <button type="button" class="round" aria-pressed={web} aria-label={t('mobile.local.web')} title={t('mobile.local.web')} onclick={toggleWeb}>
        <Globe size={24} aria-hidden="true" />
      </button>
      {#if phone.images}
        <button
          type="button"
          class="round"
          aria-pressed={phone.imagesOn}
          aria-label={t('chat.pictures')}
          title={phone.imagesOn ? t('chat.picturesOn') : t('chat.picturesOff')}
          onclick={() => (phone.imagesOn = !phone.imagesOn)}
        >
          <PaintBrush size={24} aria-hidden="true" />
        </button>
      {/if}
      <button type="button" class="round" aria-pressed={showStats} aria-label={t('mobile.stats.toggle')} title={t('mobile.stats.toggle')} onclick={toggleStats}>
        <ChartBar size={24} aria-hidden="true" />
      </button>
    {/snippet}
  </ChatComposer>
{/if}

<style>
  .muted {
    color: var(--text-muted);
  }

  .small {
    font-size: var(--text-s);
  }

  .models {
    display: grid;
    gap: var(--space-3);
  }

  .back {
    justify-self: start;
  }

  .models h2 {
    font-size: var(--text-l);
  }

  .card {
    display: grid;
    gap: var(--space-2);
    padding: var(--space-3);
    border: 1px solid var(--border);
    border-radius: var(--radius-m);
    background: var(--surface);
  }

  .card.active {
    border-color: var(--accent);
  }

  .head,
  .row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
  }

  .big {
    justify-content: center;
    width: 100%;
    min-height: 52px;
    font-size: var(--text-m, 1rem);
  }

  .inuse {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    min-height: 52px;
    color: var(--ok);
    font-weight: 600;
  }

  .badge {
    padding: 2px var(--space-2);
    border-radius: var(--radius-pill);
    background: var(--accent-soft);
    color: var(--accent);
    font-size: var(--text-xs);
    font-weight: 600;
  }

  progress {
    width: 100%;
  }

  .card p,
  .models p {
    margin: 0;
  }

  .name {
    overflow: hidden;
    text-overflow: ellipsis;
  }
</style>
