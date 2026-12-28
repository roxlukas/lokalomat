<script lang="ts">
  import { onMount } from 'svelte';
  import Send from '@lucide/svelte/icons/send';
  import Globe from '@lucide/svelte/icons/globe';
  import ChartColumn from '@lucide/svelte/icons/chart-column';
  import ImagePlus from '@lucide/svelte/icons/image-plus';
  import Paintbrush from '@lucide/svelte/icons/paintbrush';
  import X from '@lucide/svelte/icons/x';
  import { IMAGE_TYPES, MAX_IMAGES, imageFiles } from '../../lib/images';
  import StatsPanel from '../../mobile/StatsPanel.svelte';
  import { latestAnswer, messageStats } from '../../lib/chatStats';
  import { readLocal, writeLocal } from '../../lib/storage';
  import ChatMessage from '../../lib/components/ChatMessage.svelte';
  import ContextRing from '../../lib/components/ContextRing.svelte';
  import SlotHost from '../../lib/components/SlotHost.svelte';
  import { chat, chatModelOptions, effectiveChatModel, engines } from '../../lib/chat.svelte';
  import { describeError } from '../../lib/feedback';
  import { t } from '../../lib/i18n/index.svelte';
  import { router } from '../../lib/router.svelte';
  import { models } from '../../lib/stores.svelte';
  import { settings } from '../../lib/settings.svelte';
  import { estimateTokens, latestUsage, ringState } from '../../lib/contextRing';
  import { workshop } from '../../lib/workshop.svelte';

  /** The chat mode: messages in the output area, model choice in the top bar. */
  let options = $derived(chatModelOptions(models.list));
  let selected = $derived(
    options.find((o) => o.modelId === chat.model?.modelId && o.variantId === chat.model?.variantId) ?? null,
  );
  // Plug and play: a missing engine installs itself, chat only needs a model.
  let engineInstall = $derived(engines.llama?.state === 'installing' ? engines.llama.install_progress : null);
  // Context window use (ADR 0041): the newest answer, else the loaded model's window.
  let ring = $derived(
    ringState(latestUsage(chat.messages), engines.llama?.loaded?.ctx ?? null, estimateTokens(workshop.prompt)),
  );
  // Floating stats of the newest answer, like the phone's (ADR 0053).
  const STATS_KEY = 'lokalsi.chat-stats';
  let showStats = $state(readLocal<boolean>(STATS_KEY, false) === true);
  let stats = $derived.by(() => {
    const m = latestAnswer(chat.messages);
    return m ? messageStats(m, engines.llama?.installed?.backend ?? null) : null;
  });

  function toggleStats() {
    showStats = !showStats;
    writeLocal(STATS_KEY, showStats);
  }

  // Images (ADR 0054): the model the message goes to must see them.
  let target = $derived(effectiveChatModel(models.list, chat.model));
  let vision = $derived(target?.vision === true);
  // Without a model that can see, the chat has no image controls at all (owner, 2026-12-04).
  let vlm = $derived(vision || target?.visionMissing === true);
  $effect(() => {
    if (!vlm && chat.attachments.length) chat.attachments = [];
  });
  let picker = $state<HTMLInputElement>();
  // The picture button (ADR 0071) follows the installed models.
  $effect(() => {
    void models.list;
    void chat.loadTools();
  });

  let canSend = $derived(
    options.length > 0 && (workshop.prompt.trim().length > 0 || chat.attachments.length > 0) && !chat.active,
  );

  async function attach(files: File[]) {
    if (!files.length) return;
    if (!vision) {
      workshop.error = t(target?.visionMissing ? 'chat.image.needDownload' : 'errors.no_vision');
      return;
    }
    try {
      const left = await chat.attach(files);
      workshop.error = left > 0 ? t('chat.image.tooMany', { max: MAX_IMAGES }) : '';
    } catch (err) {
      workshop.error = describeError(err);
    }
  }

  function picked(e: Event) {
    const input = e.currentTarget as HTMLInputElement;
    void attach(imageFiles(input.files));
    input.value = '';
  }

  async function send() {
    const text = workshop.prompt;
    // An image alone is sent with a short question.
    const outgoing = text.trim() || (chat.attachments.length ? t('chat.image.describe') : text);
    workshop.prompt = '';
    workshop.stick = true;
    try {
      // A saved model that is no longer installed is not sent: the default answers, as the picker shows.
      await chat.send(outgoing, selected ? { modelId: selected.modelId, variantId: selected.variantId } : null);
    } catch (err) {
      workshop.prompt = text;
      workshop.error = describeError(err);
    }
  }

  function chooseModel(value: string) {
    const o = options.find((x) => `${x.modelId}/${x.variantId}` === value);
    chat.setModel(o ? { modelId: o.modelId, variantId: o.variantId } : null);
  }

  onMount(() => {
    workshop.attach('chat', {
      output,
      top,
      controls,
      get hasOutput() {
        return chat.messages.length > 0;
      },
      get scrollKey() {
        return `${chat.messages.length}:${chat.messages.at(-1)?.content.length ?? 0}`;
      },
      get canSend() {
        return canSend;
      },
      send,
      get placeholder() {
        return t('workshop.inputPlaceholder');
      },
      get submitLabel() {
        return t('workshop.send');
      },
      submitIcon: Send,
      tools,
      get pasteImages() {
        return vlm ? (files: File[]) => void attach(files) : undefined;
      },
      get stop() {
        const active = chat.active;
        return active ? { label: t('chat.stop'), run: () => chat.cancel(active.id) } : undefined;
      },
    });
    return () => workshop.detach('chat');
  });
</script>

{#snippet output()}
  <div class="messages" aria-live="polite">
    {#each chat.messages as m (m.id)}
      <ChatMessage message={m} onCancel={(id) => chat.cancel(id)} onOpen={(a) => (chat.focus = a.id ?? null)} />
    {/each}
  </div>
{/snippet}

{#snippet tools()}
  {#if vlm}
    <button
      type="button"
      class="round"
      aria-label={t('chat.image.add')}
      title={vision ? t('chat.image.add') : t('chat.image.needDownload')}
      disabled={!vision || chat.attachments.length >= MAX_IMAGES}
      onclick={() => picker?.click()}
    >
      <ImagePlus size={20} aria-hidden="true" />
    </button>
    <input bind:this={picker} type="file" accept={IMAGE_TYPES.join(',')} multiple hidden onchange={picked} />
  {/if}
  <button
    type="button"
    class="round"
    aria-pressed={chat.web}
    aria-label={t('chat.web')}
    title={chat.web ? t('chat.webOn') : t('chat.webOff')}
    onclick={() => chat.setWeb(!chat.web)}
  >
    <Globe size={20} aria-hidden="true" />
  </button>
  {#if chat.imageReady}
    <button
      type="button"
      class="round"
      aria-pressed={chat.image}
      aria-label={t('chat.pictures')}
      title={chat.image ? t('chat.picturesOn') : t('chat.picturesOff')}
      onclick={() => chat.setImage(!chat.image)}
    >
      <Paintbrush size={20} aria-hidden="true" />
    </button>
  {/if}
  <button type="button" class="round" aria-pressed={showStats} aria-label={t('mobile.stats.toggle')} title={t('mobile.stats.toggle')} onclick={toggleStats}>
    <ChartColumn size={20} aria-hidden="true" />
  </button>
  {#if ring}<ContextRing {ring} expert={settings.value.expert} />{/if}
{/snippet}

{#snippet top()}
  <!-- Pro adds the "tools on" chip here (MCP programs). -->
  <SlotHost name="chat-bar" props={{ model: selected ?? options[0] }} />
  {#if options.length}
    <label class="model">
      <span class="sr-only">{t('chat.model')}</span>
      <select value={selected ? `${selected.modelId}/${selected.variantId}` : ''} onchange={(e) => chooseModel(e.currentTarget.value)}>
        <option value="">{t('chat.defaultModel')}</option>
        {#each options as o (`${o.modelId}/${o.variantId}`)}
          <option value={`${o.modelId}/${o.variantId}`}>{o.label}</option>
        {/each}
      </select>
    </label>
  {/if}
{/snippet}

{#snippet controls()}
  {#if vlm && chat.attachments.length}
    <ul class="attachments" aria-label={t('chat.image.attached')}>
      {#each chat.attachments as uri, i (i)}
        <li>
          <img src={uri} alt={t('chat.image.alt', { n: i + 1 })} />
          <button type="button" class="remove" aria-label={t('chat.image.remove', { n: i + 1 })} onclick={() => chat.detach(i)}>
            <X size={14} aria-hidden="true" />
          </button>
        </li>
      {/each}
    </ul>
  {/if}
  {#if showStats}<div class="stats-float"><StatsPanel {stats} /></div>{/if}
  {#if engineInstall}
    <p class="note note-info setup" role="status">
      {t('chat.preparingEngine', { percent: engineInstall[1] ? Math.round((engineInstall[0] / engineInstall[1]) * 100) : 0 })}
    </p>
  {/if}
  {#if options.length === 0}
    <p class="note note-warn setup">
      {t('chat.needModel')}
      <button type="button" class="link" onclick={() => router.goModels('llm')}>{t('chat.goModels')}</button>
    </p>
  {/if}
{/snippet}
