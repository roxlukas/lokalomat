<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import ChatCircle from 'phosphor-svelte/lib/ChatCircleIcon';
  import Microphone from 'phosphor-svelte/lib/MicrophoneIcon';
  import SpeakerHigh from 'phosphor-svelte/lib/SpeakerHighIcon';
  import PaintBrush from 'phosphor-svelte/lib/PaintBrushIcon';
  import SquaresFour from 'phosphor-svelte/lib/SquaresFourIcon';
  import MusicNotes from 'phosphor-svelte/lib/MusicNotesIcon';
  import Scales from 'phosphor-svelte/lib/ScalesIcon';
  import Stop from 'phosphor-svelte/lib/StopIcon';
  import Gear from 'phosphor-svelte/lib/GearSixIcon';
  import WifiHigh from 'phosphor-svelte/lib/WifiHighIcon';
  import Globe from 'phosphor-svelte/lib/GlobeIcon';
  import Plug from 'phosphor-svelte/lib/PlugIcon';
  import ConsentCard from './ConsentCard.svelte';
  import { consent } from './consent.svelte';
  import { callComputerTool, computerTools, forgetComputerTools, mcpOpenAi } from './mcp';
  import WifiSlash from 'phosphor-svelte/lib/WifiSlashIcon';
  import Copy from 'phosphor-svelte/lib/CopyIcon';
  import BrandMark from '../lib/components/BrandMark.svelte';
  import { t } from '../lib/i18n/index.svelte';
  import { clock, encodeWav, toMono } from '../lib/media';
  import { readLocal, writeLocal } from '../lib/storage';
  import { chatCancel, chatWithTools, type WireTurn } from './chat';
  import AnswerBody from './AnswerBody.svelte';
  import { openAiTools, runTool, type ToolName } from './tools';
  import { api, describe, isOffline, toBase64, type Computers, type MobileStatus, type Transcription, type Turn } from './api';
  import { chats } from './chats.svelte';
  import AnswerActions from './AnswerActions.svelte';
  import ChatComposer from './ChatComposer.svelte';
  import ImageSquare from 'phosphor-svelte/lib/ImageSquareIcon';
  import StoredImage from '../lib/components/StoredImage.svelte';
  import { IMAGE_TYPES, MAX_IMAGES, imageFiles, prepareImage } from '../lib/images';
  import { keepImage, readImage, withImages } from './images';
  import { follow } from './follow';
  import ChatList from './ChatList.svelte';
  import MobileChatBar from './MobileChatBar.svelte';
  import { layout } from './layout.svelte';
  import MobileDecision from './MobileDecision.svelte';
  import MobileGallery from './MobileGallery.svelte';
  import MobileLocalChat from './MobileLocalChat.svelte';
  import MobileSettings from './MobileSettings.svelte';
  import MobileWelcome from './MobileWelcome.svelte';
  import MobileImage from './MobileImage.svelte';
  import MobileMusic from './MobileMusic.svelte';
  import MobileVoice from './MobileVoice.svelte';
  import { local } from './local';
  import { phone, type Reuse } from './phone.svelte';
  import ModelPicker from './ModelPicker.svelte';
  import PairScreen from './PairScreen.svelte';
  import { allArtifacts, focusNote, marker, plainText, plainTurns, type Artifact } from '../lib/artifacts/artifacts';
  import { source } from './source.svelte';
  import { MAX_SHARED_CHARS, share, sharedQuestion, takeShared, type SharedItem, type SharedQuestion } from './share.svelte';
  import AnswerExtras from './AnswerExtras.svelte';
  import { pictureMaker } from './imageTool';
  import { endTool, hasAnswer, settleTools, startTool } from './toolPills';
  import StatusPill from '../lib/components/StatusPill.svelte';
  import type { ChatPhase } from '../lib/toolUse';

  const WEB_KEY = 'lokalsi.mobile.web';
  const TABS = ['chat', 'record', 'voice', 'image', 'music', 'decision', 'gallery'] as const;
  type Tab = (typeof TABS)[number];
  const ICONS = { chat: ChatCircle, record: Microphone, voice: SpeakerHigh, image: PaintBrush, music: MusicNotes, decision: Scales, gallery: SquaresFour };
  /** The computer offers these only in Expert mode (ADR 0027): the tab shows when it does. */
  const EXPERT_TABS: Tab[] = ['decision'];
  /** The same lists as on the computer (transcription and the voice Inspector). */
  const STT_LANGUAGES = ['auto', 'pl', 'en', 'de', 'uk', 'fr', 'es'] as const;
  /** The tab of each kind the Gallery can "use again". */
  const REUSE_TAB: Record<Reuse['kind'], Tab> = { image: 'image', tts: 'voice', music: 'music' };

  let status = $state<MobileStatus | null>(null);
  let tab = $state<Tab>('chat');
  let modes = $state<string[]>([]);
  let error = $state('');
  let busy = $state(false);

  // chat (the list of chats is kept on the phone: chats.svelte.ts)
  let input = $state('');
  /** The computer is writing an answer (the stop button shows). */
  let answering = $state(false);
  /** The status pill (ADR 0071); null while the answer is written or a tool runs (it has its own pill). */
  let phase = $state<ChatPhase | null>(null);
  /** Stops a tool of the running answer (`chatCancel` stops only the computer's writing). */
  let stopTools = new AbortController();
  /** The globe button: the computer's model may read web pages through the phone (ADR 0051). */
  let web = $state(readLocal<boolean>(WEB_KEY, false) === true);
  /** The document the user opened last: the model gets its text for edits. */
  let focusId = $state<number | null>(null);
  const everyArtifact = $derived(allArtifacts(chats.messages));
  // record
  let recorder: MediaRecorder | null = null;
  let recording = $state(false);
  let transcript = $state<Transcription | null>(null);
  let copied = $state(false);
  let language = $state('auto');
  // model chosen per mode ("" = the computer's default)
  let chatModel = $state('');
  /** The computer's chat model sees images (ADR 0054); otherwise no image controls. */
  let chatVision = $state(false);
  /** Images waiting to go with the next question, as `data:` URIs. */
  let attachments = $state<string[]>([]);
  let picker = $state<HTMLInputElement>();
  $effect(() => {
    if (!chatVision && attachments.length) attachments = [];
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
  let sttModel = $state('');

  // connection to the computer: null = not checked yet
  const CHECK_EVERY_MS = 15_000;
  let online = $state<boolean | null>(null);
  let timer: ReturnType<typeof setInterval> | undefined;
  /** The pairing screen (settings, "Dodaj komputer", or the welcome screen). */
  let pairing = $state(false);
  let settings = $state(false);
  /** Every paired computer; the dropdown and the settings list show them. */
  let computers = $state<Computers>({ active: null, list: [] });
  /** The first-start choice was made (or the phone was already paired). */
  const ONBOARDED_KEY = 'lokalsi.mobile.onboarded';
  let onboarded = $state(readLocal<boolean>(ONBOARDED_KEY, false));
  let welcome = $derived(status !== null && !status.paired && source.localAvailable && !onboarded);

  /** Where the chat runs now: this phone or the paired computer (ADR 0038). */
  let where = $derived(source.current(status?.paired === true));
  let onPhone = $derived(where === 'local');

  onMount(async () => {
    source.localAvailable = await local.available();
    status = await api.status().catch(() => ({ paired: false, id: null, computer_name: null, address: null }));
    await refreshComputers();
    if (status.paired) finishOnboarding();
    if (status.paired && where === 'computer') void connect();
    document.addEventListener('visibilitychange', onVisibility);
    void checkShared();
  });

  /**
   * "Podsumuj w lokalnym AI" (ADR 0054): the phone's own model answers when it has one
   * (one that sees, for an image), else the paired computer; with neither, the list of
   * models opens and the item waits there.
   */
  async function checkShared() {
    const item = await takeShared().catch(() => null);
    if (!item) return;
    settings = false;
    pairing = false;
    tab = 'chat';
    const ready = source.localAvailable ? ((await local.models().catch(() => null))?.models.filter((m) => m.installed) ?? []) : [];
    const here = item.kind === 'image' ? ready.some((m) => m.vision) : ready.length > 0;
    if (status?.paired && !here) {
      source.set('computer');
      void connect();
    } else if (source.localAvailable) {
      finishOnboarding();
      source.set('local');
      stopChecks();
    } else {
      return;
    }
    share.pending = item;
  }

  // The computer answers the shared item once it can be reached.
  $effect(() => {
    if (share.pending && !onPhone && tab === 'chat' && online === true && !answering && !busy) {
      const item = share.take();
      if (item) void shareToComputer(item);
    }
  });

  async function shareToComputer(item: SharedItem) {
    chats.startNew();
    error = '';
    answering = true;
    phase = item.kind === 'url' ? 'reading' : 'waiting';
    let question: SharedQuestion;
    try {
      question = await sharedQuestion(item, MAX_SHARED_CHARS);
    } catch (e) {
      error = item.kind === 'url' ? t('mobile.share.pageFailed') : describe(e);
      return;
    } finally {
      answering = false;
      phase = null;
    }
    await send(question);
  }

  onDestroy(() => {
    stopChecks();
    document.removeEventListener('visibilitychange', onVisibility);
  });

  async function connect() {
    await check();
    startChecks();
  }

  /** Asks the computer for its info; updates the connection icon and modes. */
  async function check() {
    try {
      const info = await api.info();
      modes = info.modes;
      phone.images = info.modes.includes('image');
      phone.expert = info.expert === true;
      phone.pro = info.pro === true;
      phone.free = info.free === true;
      if (!visible(tab) || locked(tab)) tab = 'chat';
      if (online === false) error = '';
      if (online !== true) {
        phone.link++;
        forgetComputerTools();
        void computerTools().then((tools) => (phone.tools = tools));
      }
      online = true;
    } catch (e) {
      if (isOffline(e)) online = false;
      else error = describe(e);
    }
  }

  // Checks only while the app is on screen (no battery use in the background).
  function startChecks() {
    stopChecks();
    if (document.visibilityState === 'visible') timer = setInterval(() => void check(), CHECK_EVERY_MS);
  }

  function stopChecks() {
    if (timer) clearInterval(timer);
    timer = undefined;
  }

  function onVisibility() {
    if (document.visibilityState === 'visible') void checkShared();
    // The launcher icon follows the edition; switched in the background so it never interrupts work.
    if (document.visibilityState === 'hidden') void api.launcherIcon(status?.paired === true && phone.pro).catch(() => {});
    if (!status?.paired || onPhone) return;
    if (document.visibilityState === 'visible') {
      void check();
      startChecks();
    } else {
      stopChecks();
    }
  }

  async function run(fn: () => Promise<void>) {
    error = '';
    busy = true;
    try {
      await fn();
      online = true;
    } catch (e) {
      if (isOffline(e)) online = false;
      error = describe(e);
    } finally {
      busy = false;
    }
  }

  async function refreshComputers() {
    computers = await api.computers().catch(() => ({ active: null, list: [] }));
    // No computer left: back to the free (purple) mark.
    if (computers.list.length === 0) phone.pro = false;
  }

  function finishOnboarding() {
    onboarded = true;
    writeLocal(ONBOARDED_KEY, true);
  }

  async function paired(s: MobileStatus) {
    status = s;
    pairing = false;
    finishOnboarding();
    source.set('computer');
    chats.startNew();
    online = null;
    await refreshComputers();
    void connect();
  }

  /** The dropdown: "local" or the id of a paired computer. */
  async function pickSource(e: Event) {
    const value = (e.currentTarget as HTMLSelectElement).value;
    error = '';
    if (value === 'local') {
      source.set('local');
      // Nothing to ask the computer while the chat runs on the phone.
      stopChecks();
      return;
    }
    source.set('computer');
    if (value !== status?.id) {
      stopChecks();
      chats.startNew();
      online = null;
      modes = [];
      phone.images = false;
      status = await api.computerSelect(value).catch(() => status);
      await refreshComputers();
    }
    void connect();
  }

  /** A computer was forgotten in the settings: reload what depends on it. */
  async function computersChanged() {
    phone.tools = [];
    phone.images = false;
    forgetComputerTools();
    status = await api.status();
    await refreshComputers();
    chats.startNew();
    online = null;
    stopChecks();
    if (!status.paired) {
      if (source.localAvailable) source.set('local');
    } else if (where === 'computer') {
      void connect();
    }
  }

  /** "Manage models" was opened from the chat with the computer: going back returns there. */
  let modelsFromComputer = false;

  function openModels() {
    modelsFromComputer = !onPhone && status?.paired === true;
    settings = false;
    source.set('local');
    source.openModels = true;
    stopChecks();
  }

  function modelsClosed() {
    if (!modelsFromComputer) return;
    modelsFromComputer = false;
    if (!status?.paired) return;
    source.set('computer');
    void connect();
  }

  /** Sends what is typed, or `shared`: the first question of a shared item (ADR 0054). */
  async function send(shared?: SharedQuestion) {
    const images = shared ? shared.images : attachments;
    // An image alone goes with a short question.
    const text = shared ? shared.text : input.trim() || (images.length ? t('chat.image.describe') : '');
    if (!text || busy) return;
    let kept: string[] = [];
    try {
      kept = await Promise.all(images.map(keepImage));
    } catch (err) {
      error = describe(err);
      return;
    }
    if (!shared) {
      input = '';
      attachments = [];
    }
    chats.messages = [
      ...chats.messages,
      { role: 'user', content: text, ...(shared ? { label: shared.label } : {}), ...(kept.length ? { images: kept } : {}) },
    ];
    chats.save();
    const id = chats.currentId;
    answering = true;
    phase = 'waiting';
    const stop = (stopTools = new AbortController());
    const asked: Turn[] = [...chats.messages];
    // The answer's bubble is empty until the first piece arrives.
    chats.messages = [...asked, { role: 'assistant', content: '' }];
    const answer = asked.length;
    // A shared item wants a plain summary, not a document (ADR 0054): no tools for it.
    const names: ToolName[] = shared ? [] : ['artifact_create', 'artifact_edit', ...(web ? (['web_fetch'] as const) : []), ...(phone.images && phone.imagesOn ? (['image_create'] as const) : [])];
    // The computer's MCP tools (Pro, ADR 0051) when the plug button is on.
    const mcp = !shared && phone.toolsOn ? await computerTools() : [];
    const note = focusNote(asked, focusId);
    const plain: WireTurn[] = [...(note ? [{ role: 'system' as const, content: note }] : []), ...plainTurns(asked)];
    // The newest images go along when the model sees them (ADR 0054).
    // A shared image goes even before the model list says it sees: the computer answers `no_vision` if not.
    const wire = chatVision || kept.length ? await withImages(plain, asked, note ? 1 : 0) : plain;
    // The user may have opened another chat meanwhile: pieces, documents and pictures belong to this one.
    const mine = () => (chats.currentId === id ? chats.messages[answer] : undefined);
    await run(async () => {
      try {
        await chatWithTools(
          wire,
          chatModel || null,
          (piece) => {
            phase = null;
            const bubble = mine();
            if (bubble) bubble.content += piece;
          },
          () => (phase = 'thinking'),
          {
            tools: [...openAiTools(names), ...mcpOpenAi(mcp)],
            signal: stop.signal,
            onCall: (call) => {
              phase = null;
              const bubble = mine();
              if (bubble) startTool(bubble, call);
            },
            onResult: (call, result) => {
              phase = 'thinking';
              const bubble = mine();
              if (bubble) endTool(bubble, call.id, result);
            },
            run: (call) =>
              runTool(call.name, call.arguments, {
                turns: () => $state.snapshot(chats.messages),
                addArtifact: (artifact: Artifact) => {
                  // The document goes with the answer; a marker keeps its place (ADR 0049).
                  const bubble = mine();
                  if (!bubble) return;
                  bubble.artifacts = [...(bubble.artifacts ?? []), artifact];
                  bubble.content += marker(bubble.artifacts.length - 1);
                  focusId = artifact.id ?? null;
                  chats.save();
                },
                makeImage: pictureMaker(mine, stop.signal, () => chats.save()),
                other: (name, args) => callComputerTool(mcp, name, args, (tool, a) => consent.ask(tool, a)),
              }),
          },
          (s) => (phase = s === 'preparing' || s === 'loading_model' || s === 'queued' ? s : 'thinking'),
        );
      } finally {
        if (chats.currentId === id) {
          const bubble = chats.messages[answer];
          if (bubble) settleTools(bubble);
          // An answer that never started leaves an empty bubble: drop it.
          if (!hasAnswer(bubble)) chats.messages = chats.messages.slice(0, answer);
          chats.save();
        }
        answering = false;
        phase = null;
      }
    });
  }

  function toggleWeb() {
    web = !web;
    writeLocal(WEB_KEY, web);
  }

  function stopChat() {
    consent.answer(false);
    stopTools.abort();
    void chatCancel().catch(() => undefined);
  }

  async function toggleRecording() {
    if (recording && recorder) {
      recorder.stop();
      return;
    }
    error = '';
    try {
      const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
      const chunks: Blob[] = [];
      recorder = new MediaRecorder(stream);
      recorder.ondataavailable = (e) => chunks.push(e.data);
      recorder.onstop = () => {
        recording = false;
        stream.getTracks().forEach((tr) => tr.stop());
        const blob = new Blob(chunks, { type: recorder?.mimeType || 'audio/webm' });
        // WebView records WebM/Opus, which the computer cannot decode: send WAV.
        void run(async () => {
          const ctx = new AudioContext();
          try {
            const audio = await ctx.decodeAudioData(await blob.arrayBuffer());
            const channels = Array.from({ length: audio.numberOfChannels }, (_, i) => audio.getChannelData(i));
            const wav = encodeWav(toMono(channels), audio.sampleRate);
            await sendAudio(new Blob([wav.slice().buffer], { type: 'audio/wav' }), 'wav');
          } finally {
            await ctx.close().catch(() => undefined);
          }
        });
      };
      recorder.start();
      recording = true;
    } catch {
      error = t('mobile.record.noMic');
    }
  }

  async function pickFile(e: Event) {
    const file = (e.currentTarget as HTMLInputElement).files?.[0];
    if (!file) return;
    const ext = file.name.split('.').pop()?.toLowerCase() ?? 'audio';
    await sendAudio(file, ext);
  }

  async function sendAudio(blob: Blob, ext: string) {
    transcript = null;
    copied = false;
    await run(async () => {
      const bytes = new Uint8Array(await blob.arrayBuffer());
      const result = await api.transcribe(toBase64(bytes), ext, language === 'auto' ? null : language, sttModel || null);
      transcript = result;
    });
  }

  async function copyTranscript() {
    if (!transcript) return;
    await navigator.clipboard
      .writeText(transcript.text)
      .then(() => (copied = true))
      .catch(() => undefined);
  }

  function choose(next: Tab) {
    tab = next;
    error = '';
  }

  /** "Użyj ponownie" in the Gallery: the screen of that mode takes the settings. */
  function reuse(r: Reuse) {
    phone.reuse = r;
    choose(REUSE_TAB[r.kind]);
  }

  function available(tab: Tab): boolean {
    const need = { chat: 'chat', record: 'stt', voice: 'tts', image: 'image', music: 'music', decision: 'decision', gallery: '' }[tab];
    return !need || modes.includes(need);
  }

  /** Tabs the free edition of the computer does not have: shown, but greyed out. */
  const PRO_TABS: Tab[] = ['record', 'voice', 'image', 'music', 'gallery'];

  function locked(tab: Tab): boolean {
    return phone.free && PRO_TABS.includes(tab);
  }

  function visible(tab: Tab): boolean {
    return !EXPERT_TABS.includes(tab) || modes.includes(tab);
  }

  let tabs = $derived(TABS.filter(visible));

  /** A wide screen keeps the chat list open on the left of the chat (ADR 0061). */
  let side = $derived(layout.wide && (onPhone || tab === 'chat'));
</script>

{#if status === null}
  <p class="center muted">{t('mobile.loading')}</p>
{:else if !status.paired && !source.localAvailable}
  <PairScreen onPaired={paired} />
{:else if welcome}
  <MobileWelcome
    onPhone={() => (finishOnboarding(), source.set('local'))}
    onComputer={() => (finishOnboarding(), (pairing = true))}
  />
  {#if pairing}
    <PairScreen overlay onPaired={paired} onClose={() => (pairing = false)} />
  {/if}
{:else}
  <div class="app" class:with-side={side}>
    <header>
      <div class="who">
        <label class="source">
          <span class="sr-only">{t('mobile.source.label')}</span>
          <select value={onPhone ? 'local' : (status.id ?? '')} onchange={pickSource}>
            {#if source.localAvailable}<option value="local">{t('mobile.source.local')}</option>{/if}
            {#each computers.list as c (c.id)}<option value={c.id}>{c.name}</option>{/each}
          </select>
        </label>
        {#if !onPhone && status.paired}
          {#if online === false}
            <span class="link offline small" role="status" title={t('mobile.link.offlineHint')}>
              <WifiSlash size={16} aria-hidden="true" />{t('mobile.link.offline')}
            </span>
          {:else}
            <span class="muted small address">{status.address}</span>
          {/if}
        {/if}
      </div>
      <div class="tools">
        {#if !onPhone && status.paired && online}
          <span class="link online" role="status" aria-label={t('mobile.link.online')} title={t('mobile.link.online')}>
            <WifiHigh size={18} aria-hidden="true" />
          </span>
        {/if}
        <button type="button" class="icon-btn" aria-label={t('mobile.settings.title')} title={t('mobile.settings.title')} onclick={() => (settings = true)}>
          <Gear size={22} aria-hidden="true" />
        </button>
      </div>
      <div class="brand">
        <BrandMark size={20} pro={phone.pro} />
        <span>{t('app.shortName')}</span>
      </div>
    </header>

    {#if side}
      <aside class="side" aria-labelledby="side-title">
        <h2 id="side-title">{t('mobile.chats.title')}</h2>
        <ChatList />
      </aside>
    {/if}

    {#if pairing}
      <PairScreen overlay onPaired={paired} onClose={() => (pairing = false)} />
    {/if}

    {#if settings}
      <MobileSettings
        {computers}
        canUsePhone={source.localAvailable}
        onClose={() => (settings = false)}
        onAdd={() => ((settings = false), (pairing = true))}
        onModels={openModels}
        onChanged={computersChanged}
      />
    {/if}

    <main class:solo={onPhone}>
      {#if onPhone}
        <MobileLocalChat onModelsClosed={modelsClosed} />
      {:else}
      {#if error}<p class="note note-error" role="alert">{error}</p>{/if}
      {#if online === false}
        <!-- the modes are unknown while the computer cannot be reached: say that, not "no model" -->
        <p class="note note-warn" role="status">{t('mobile.link.offlineHint')}</p>
      {:else if online && !available(tab)}
        <p class="note note-info">{t('mobile.modeMissing')}</p>
      {/if}

      {#if tab === 'chat'}
        <MobileChatBar {busy}><ModelPicker mode="chat" compact bind:value={chatModel} bind:vision={chatVision} /></MobileChatBar>
        <div class="chat-stream" aria-live="polite" use:follow>
          {#each chats.messages as m, i (i)}
            <!-- an empty reply is shown as the status line below, not as an empty bubble -->
            {#if m.role !== 'assistant' || hasAnswer(m)}
              <p class="who {m.role}">{m.role === 'user' ? t('chat.you') : (status.computer_name ?? t('mobile.pair.computer'))}</p>
              {#if m.role === 'assistant'}<AnswerExtras turn={m} part="tools" />{/if}
              <div class="msg {m.role}">
                {#if m.role === 'assistant'}<AnswerBody content={m.content} artifacts={m.artifacts} all={everyArtifact} onOpen={(a) => (focusId = a.id ?? null)} />{:else}{#if m.images?.length}<span class="msg-images">{#each m.images as img (img)}<StoredImage file={img} load={readImage} />{/each}</span>{/if}{m.label ?? m.content}{/if}
              </div>
              {#if m.role === 'assistant'}<AnswerExtras turn={m} part="images" />{/if}
              {#if m.role === 'assistant' && m.content && !(answering && i === chats.messages.length - 1)}<AnswerActions answer={plainText(m.content, m.artifacts)} where={status.computer_name ?? 'computer'} />{/if}
            {/if}
          {/each}
          <ConsentCard />
          {#if answering && phase && !consent.pending}<div class="chat-pills"><StatusPill {phase} /></div>{/if}
        </div>
        <ChatComposer
          bind:value={input}
          {answering}
          disabled={busy}
          stopLabel={t('mobile.chat.stop')}
          onSend={() => void send()}
          onStop={stopChat}
          images={attachments}
          onRemoveImage={(i) => (attachments = attachments.filter((_, j) => j !== i))}
        >
          {#snippet tools()}
            {#if chatVision}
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
          {/snippet}
        </ChatComposer>
      {:else if tab === 'record'}
        <div class="panel">
          <ModelPicker mode="stt" bind:value={sttModel} />
          <label class="field">
            <span class="small muted">{t('workshop.stt.language')}</span>
            <select bind:value={language}>
              {#each STT_LANGUAGES as l (l)}<option value={l}>{t(`workshop.stt.languages.${l}`)}</option>{/each}
            </select>
          </label>
          <button type="button" class="btn btn-primary big" class:rec={recording} onclick={toggleRecording} disabled={busy}>
            {#if recording}<Stop size={20} aria-hidden="true" />{t('mobile.record.stop')}{:else}<Microphone size={20} aria-hidden="true" />{t('mobile.record.start')}{/if}
          </button>
          <label class="file">
            <span class="small">{t('mobile.record.file')}</span>
            <input type="file" accept="audio/*,video/mp4" onchange={pickFile} disabled={busy} />
          </label>
          {#if busy}<p class="muted small">{t('mobile.working')}</p>{/if}
          {#if transcript}
            {#if transcript.segments.length > 1}
              <ol class="segments">
                {#each transcript.segments as s, i (i)}
                  <li><span class="time">{clock(s.start_ms)}</span>{s.text}</li>
                {/each}
              </ol>
            {:else}
              <p class="result">{transcript.text}</p>
            {/if}
            <button type="button" class="btn" onclick={copyTranscript} disabled={!transcript.text}>
              <Copy size={18} aria-hidden="true" />{copied ? t('mobile.record.copied') : t('mobile.record.copy')}
            </button>
          {/if}
        </div>
      {:else if tab === 'voice'}
        <MobileVoice />
      {:else if tab === 'image'}
        <MobileImage />
      {:else if tab === 'music'}
        <MobileMusic />
      {:else if tab === 'decision'}
        <MobileDecision />
      {:else}
        <MobileGallery onReuse={reuse} canReuse={(kind) => available(REUSE_TAB[kind])} />
      {/if}
      {/if}
    </main>

    {#if !onPhone && status.paired}
      <nav aria-label={t('mobile.modes')}>
        {#each tabs as id (id)}
          {@const Icon = ICONS[id]}
          <button
            type="button"
            class:active={tab === id}
            class:locked={locked(id)}
            disabled={locked(id)}
            title={locked(id) ? t('mobile.proOnly') : undefined}
            aria-current={tab === id ? 'page' : undefined}
            onclick={() => choose(id)}
          >
            <Icon size={20} weight={tab === id ? 'fill' : 'regular'} aria-hidden="true" />
            <span>{t(`mobile.tabs.${id}`)}</span>
          </button>
        {/each}
      </nav>
    {/if}
  </div>
{/if}

<style>
  .center {
    padding: var(--space-10);
    text-align: center;
  }

  .muted {
    color: var(--text-muted);
  }

  .small {
    font-size: var(--text-s);
  }

  .app {
    display: grid;
    grid-template-rows: auto 1fr auto;
    height: 100%;
  }

  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: var(--space-3) var(--space-4);
    border-bottom: 1px solid var(--border);
    background: var(--surface);
  }

  .who {
    display: grid;
    flex: 1;
    min-width: 0;
  }

  .brand {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    margin-left: var(--space-3);
    color: var(--accent);
  }

  .brand span {
    color: var(--text);
    font-family: var(--font-display);
    font-size: var(--text-m, 1rem);
    font-weight: 700;
    letter-spacing: -0.01em;
  }

  .address {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .link.offline {
    justify-self: start;
    margin-top: 2px;
  }

  .source select {
    max-width: 100%;
    font-weight: 600;
  }

  .tools {
    display: flex;
    align-items: center;
    gap: var(--space-2);
  }

  .link {
    display: inline-flex;
    align-items: center;
    gap: var(--space-1);
  }

  .link.online {
    color: var(--ok);
  }

  .link.offline {
    padding: 2px var(--space-2);
    border-radius: var(--radius-pill);
    background: var(--error-bg);
    color: var(--error);
    font-weight: 600;
  }

  main {
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    min-height: 0;
    padding: var(--space-3) var(--space-4);
    overflow-y: auto;
  }

  /* Chat (like Edge Gallery): only the conversation scrolls, the input stays at the bottom. */
  main:has(> :global(.chat-stream)) {
    overflow: hidden;
  }

  /* No tab bar below on the phone chat: keep the input clear of the system bar. */
  main.solo {
    padding-bottom: max(var(--space-3), var(--safe-bottom));
  }

  .panel {
    display: grid;
    gap: var(--space-3);
  }

  .field {
    display: grid;
    gap: var(--space-1);
  }

  .big {
    min-height: 56px;
    font-size: var(--text-l);
  }

  .rec {
    background: var(--error);
    border-color: var(--error);
  }

  .file {
    display: grid;
    gap: var(--space-1);
  }

  .result {
    padding: var(--space-3);
    border-radius: var(--radius-m);
    background: var(--surface);
    white-space: pre-wrap;
  }

  .segments {
    display: grid;
    gap: var(--space-2);
    max-height: 50vh;
    overflow-y: auto;
    margin: 0;
    padding: var(--space-3);
    border-radius: var(--radius-m);
    background: var(--surface);
    list-style: none;
  }

  .segments .time {
    margin-right: var(--space-2);
    color: var(--text-muted);
    font-family: var(--font-mono);
    font-size: var(--text-s);
  }

  /* A wide screen (ADR 0061): the chat list on the left, like Gemini on a tablet. */
  .app.with-side {
    grid-template-areas:
      'header header'
      'side main'
      'side nav';
    grid-template-columns: minmax(260px, 320px) minmax(0, 1fr);
  }

  .app.with-side > header {
    grid-area: header;
  }

  .app.with-side > main {
    grid-area: main;
  }

  .app.with-side > nav {
    grid-area: nav;
  }

  .side {
    grid-area: side;
    display: flex;
    flex-direction: column;
    gap: var(--space-3);
    min-height: 0;
    padding: var(--space-4) var(--space-3) max(var(--space-4), var(--safe-bottom));
    overflow-y: auto;
    border-right: 1px solid var(--border);
    background: var(--surface);
  }

  .side h2 {
    margin: 0 var(--space-1);
    color: var(--text-muted);
    font-size: var(--text-s);
    font-weight: 600;
  }

  /* From 600px (tablets): one centred column, not lines across the whole screen. */
  @media (min-width: 600px) {
    main > :global(*) {
      width: 100%;
      max-width: var(--column);
      margin-inline: auto;
    }

    /* The conversation scrolls at the edge of the screen; its text keeps to the column. */
    main > :global(.chat-stream) {
      max-width: none;
      padding-inline: max(0px, calc((100% - var(--column)) / 2));
    }
  }

  nav {
    display: grid;
    grid-auto-columns: minmax(0, 1fr);
    grid-auto-flow: column;
    border-top: 1px solid var(--border);
    background: var(--surface);
    padding-bottom: var(--safe-bottom);
  }

  nav button {
    display: grid;
    justify-items: center;
    gap: 2px;
    min-height: 56px;
    padding: var(--space-1) 2px;
    border: 0;
    background: none;
    color: var(--text-muted);
    font-size: var(--text-xs);
  }

  nav button span {
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  nav button.active {
    color: var(--accent);
  }

  nav button.locked {
    opacity: 0.4;
  }
</style>
