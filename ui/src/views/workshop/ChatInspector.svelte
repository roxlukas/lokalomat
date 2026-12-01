<script lang="ts">
  import Braces from '@lucide/svelte/icons/braces';
  import Brain from '@lucide/svelte/icons/brain';
  import EllipsisVertical from '@lucide/svelte/icons/ellipsis-vertical';
  import MessageSquareText from '@lucide/svelte/icons/message-square-text';
  import NotebookPen from '@lucide/svelte/icons/notebook-pen';
  import Package from '@lucide/svelte/icons/package';
  import Plus from '@lucide/svelte/icons/plus';
  import Rabbit from '@lucide/svelte/icons/rabbit';
  import RotateCcw from '@lucide/svelte/icons/rotate-ccw';
  import SlidersHorizontal from '@lucide/svelte/icons/sliders-horizontal';
  import Wrench from '@lucide/svelte/icons/wrench';
  import X from '@lucide/svelte/icons/x';
  import { untrack } from 'svelte';
  import InspectorSection from '../../lib/components/InspectorSection.svelte';
  import ParamSlider from '../../lib/components/ParamSlider.svelte';
  import { chat, effectiveChatModel } from '../../lib/chat.svelte';
  import { estimateTokens } from '../../lib/contextRing';
  import { logToApp } from '../../lib/errors';
  import { describeError } from '../../lib/feedback';
  import { t } from '../../lib/i18n/index.svelte';
  import {
    AUTO_MODEL_PARAMS,
    errorMessage,
    ipc,
    type ContextOverflow,
    type DraftCandidate,
    type ModelParams,
    type ParamPreset,
  } from '../../lib/ipc';
  import {
    cpuThreadsMax,
    fromPreset,
    GPU_LAYERS_ALL,
    gpuFromSlider,
    gpuSliderValue,
    isAuto,
    MAX_TOKENS_MAX,
    MAX_TOKENS_START,
    PARAM_SPECS,
    parseCount,
    parseSchema,
    REASONING_BUDGET_MAX,
    REASONING_BUDGET_START,
    RESPONSE_STYLES,
    sameValues,
    styleOf,
    withStop,
    withStyle,
    withValue,
    type ParamKey,
    type ResponseStyle,
  } from '../../lib/modelParams';
  import { settings } from '../../lib/settings.svelte';
  import { models } from '../../lib/stores.svelte';

  /** Inspector section of the chat mode (ADR 0036, 0044): defaults of the model the next message goes to. */
  const model = $derived(effectiveChatModel(models.list, chat.model));
  const expert = $derived(settings.value.expert);
  let params = $state<ModelParams>({ ...AUTO_MODEL_PARAMS });
  let error = $state('');
  /** Layers of the model (GGUF), the top of the GPU slider; null = unknown. */
  let layers = $state<number | null>(null);
  const style = $derived(styleOf(params));

  // Text fields keep their own draft so saving does not reset the caret.
  let promptDraft = $state('');
  let schemaDraft = $state('');
  let schemaError = $state(false);
  let stopDraft = $state('');

  let presets = $state<ParamPreset[]>([]);
  const preset = $derived(presets.find((p) => p.id === params.preset_id) ?? null);
  const presetChanged = $derived(preset !== null && !sameValues(fromPreset(preset), params));
  /** Inline name field: a new preset or renaming the selected one. */
  let naming = $state<'new' | 'rename' | null>(null);
  let presetName = $state('');
  let confirmDelete = $state(false);
  let presetMenu: HTMLDetailsElement | undefined = $state();

  let drafts = $state<DraftCandidate[]>([]);
  const threadsMax = cpuThreadsMax();

  let editor: HTMLDialogElement | undefined = $state();

  let notes = $state('');
  let notesTimer: ReturnType<typeof setTimeout> | undefined;
  let notesSession: number | null = null;
  let notesDirty = false;

  const OVERFLOW: readonly ContextOverflow[] = ['stop_at_limit', 'truncate_middle', 'rolling_window'];

  $effect(() => {
    const m = model;
    const withDrafts = settings.value.expert;
    // Only the model (and the mode) start a reload; the values set here must not.
    untrack(() => {
      params = { ...AUTO_MODEL_PARAMS };
      layers = null;
      drafts = [];
      error = '';
      fill(params);
    });
    if (!m) return;
    let live = true;
    ipc
      .getModelLayers(m.modelId, m.variantId)
      .then((n) => {
        if (live) layers = n;
      })
      .catch((e) => logToApp('warn', `get_model_layers failed: ${errorMessage(e)}`));
    ipc
      .getModelParams(m.modelId, m.variantId)
      .then((p) => {
        if (!live) return;
        params = { ...AUTO_MODEL_PARAMS, ...p };
        fill(params);
      })
      .catch((e) => {
        if (live) error = describeError(e);
      });
    if (withDrafts) {
      ipc
        .listDraftModels(m.modelId, m.variantId)
        .then((list) => {
          if (live) drafts = list;
        })
        .catch((e) => logToApp('warn', `list_draft_models failed: ${errorMessage(e)}`));
    }
    return () => {
      live = false;
    };
  });

  $effect(() => {
    if (!settings.value.expert) return;
    void loadPresets();
  });

  // Notes follow the open conversation.
  $effect(() => {
    const id = chat.currentId;
    untrack(() => {
      flushNotes();
      notes = '';
    });
    notesSession = id;
    if (id === null) return;
    let live = true;
    ipc
      .getSessionNotes(id)
      .then((n) => {
        if (live) notes = n;
      })
      .catch((e) => logToApp('warn', `get_session_notes failed: ${errorMessage(e)}`));
    return () => {
      live = false;
      // Leaving the conversation or closing the Inspector keeps what was typed.
      flushNotes();
    };
  });

  /** Text fields from saved values. */
  function fill(p: ModelParams) {
    promptDraft = p.system_prompt ?? '';
    schemaDraft = p.json_schema ? JSON.stringify(p.json_schema, null, 2) : '';
    schemaError = false;
  }

  async function loadPresets() {
    try {
      presets = await ipc.listParamPresets();
    } catch (e) {
      logToApp('warn', `list_param_presets failed: ${errorMessage(e)}`);
    }
  }

  async function save(next: ModelParams) {
    const m = model;
    if (!m) return;
    const previous = params;
    params = next;
    error = '';
    try {
      params = { ...AUTO_MODEL_PARAMS, ...(await ipc.setModelParams(m.modelId, m.variantId, next)) };
    } catch (e) {
      params = previous;
      error = describeError(e);
      logToApp('warn', `set_model_params failed: ${errorMessage(e)}`);
    }
  }

  function chooseStyle(s: ResponseStyle) {
    void save(withStyle(params, s));
  }

  function setValue(key: ParamKey, value: number | null) {
    void save(withValue(params, key, value));
  }

  function preview(key: ParamKey, value: number | null) {
    params = withValue(params, key, value);
  }

  // --- system prompt ---

  function savePrompt() {
    const text = promptDraft.trim() ? promptDraft : null;
    if (text !== params.system_prompt) void save({ ...params, system_prompt: text });
  }

  function openEditor() {
    editor?.showModal();
  }

  function promptKeys(e: KeyboardEvent) {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'e') {
      e.preventDefault();
      openEditor();
    }
  }

  // --- presets ---

  function choosePreset(value: string) {
    confirmDelete = false;
    if (!value) {
      void save({ ...params, preset_id: null });
      return;
    }
    const p = presets.find((x) => String(x.id) === value);
    if (p) {
      void save(fromPreset(p));
      fill(fromPreset(p));
    }
  }

  function startNaming(mode: 'new' | 'rename') {
    naming = mode;
    presetName = mode === 'rename' ? (preset?.name ?? '') : '';
    confirmDelete = false;
    if (presetMenu) presetMenu.open = false;
  }

  async function submitName() {
    const name = presetName.trim();
    if (!name) return;
    error = '';
    try {
      if (naming === 'rename' && preset) {
        await ipc.renameParamPreset(preset.id, name);
      } else {
        const created = await ipc.createParamPreset(name, params);
        await save({ ...params, preset_id: created.id });
      }
      naming = null;
      await loadPresets();
    } catch (e) {
      error = describeError(e);
      logToApp('warn', `preset save failed: ${errorMessage(e)}`);
    }
  }

  async function updatePreset() {
    if (!preset) return;
    if (presetMenu) presetMenu.open = false;
    try {
      await ipc.updateParamPreset(preset.id, params);
      await loadPresets();
    } catch (e) {
      error = describeError(e);
      logToApp('warn', `update_param_preset failed: ${errorMessage(e)}`);
    }
  }

  async function deletePreset() {
    if (!preset) return;
    if (!confirmDelete) {
      confirmDelete = true;
      return;
    }
    confirmDelete = false;
    if (presetMenu) presetMenu.open = false;
    try {
      await ipc.deleteParamPreset(preset.id);
      await save({ ...params, preset_id: null });
      await loadPresets();
    } catch (e) {
      error = describeError(e);
      logToApp('warn', `delete_param_preset failed: ${errorMessage(e)}`);
    }
  }

  // --- settings ---

  function addStop() {
    const next = withStop(params, stopDraft);
    stopDraft = '';
    if (next !== params) void save(next);
  }

  function removeStop(s: string) {
    void save({ ...params, stop: params.stop.filter((x) => x !== s) });
  }

  // --- structured output ---

  function setStructured(on: boolean) {
    if (!on) {
      void save({ ...params, json_schema: null });
      return;
    }
    if (!schemaDraft.trim()) schemaDraft = '{\n  "type": "object",\n  "properties": {}\n}';
    saveSchema();
  }

  function saveSchema() {
    try {
      const schema = parseSchema(schemaDraft);
      schemaError = false;
      if (JSON.stringify(schema) !== JSON.stringify(params.json_schema)) void save({ ...params, json_schema: schema });
    } catch {
      schemaError = true;
    }
  }

  // --- speculative decoding ---

  function chooseDraft(value: string) {
    const d = drafts.find((c) => `${c.model_id}/${c.variant_id}` === value);
    void save({ ...params, draft: d ? { model_id: d.model_id, variant_id: d.variant_id } : null });
  }

  const draftValue = $derived(params.draft ? `${params.draft.model_id}/${params.draft.variant_id}` : '');
  /** The saved draft is no longer offered (removed or another vocabulary). */
  const draftMissing = $derived(params.draft !== null && !drafts.some((d) => `${d.model_id}/${d.variant_id}` === draftValue));

  // --- notes ---

  function notesInput() {
    notesDirty = true;
    clearTimeout(notesTimer);
    notesTimer = setTimeout(flushNotes, 600);
  }

  /** Saves typed notes now (after a pause, on leaving the field or the conversation). */
  function flushNotes() {
    clearTimeout(notesTimer);
    notesTimer = undefined;
    const id = notesSession;
    if (id === null || !notesDirty) return;
    notesDirty = false;
    const text = notes;
    ipc.setSessionNotes(id, text).catch((e) => logToApp('warn', `set_session_notes failed: ${errorMessage(e)}`));
  }

  /** Short label of the GPU setting next to its name. */
  function gpuLabel(n: number, total: number | null): string {
    if (n === 0) return t('inspector.chat.gpuNone');
    if (n >= GPU_LAYERS_ALL || (total !== null && n >= total)) return t('inspector.chat.gpuAll');
    return total === null ? String(n) : t('inspector.chat.gpuOf', { n, total });
  }

  function slider(key: ParamKey) {
    return {
      id: key,
      label: t(`inspector.chat.${key}`),
      tip: t(`inspector.chat.${key}Tip`),
      value: params[key],
      spec: PARAM_SPECS[key],
      onpreview: (v: number | null) => preview(key, v),
      onsave: (v: number | null) => setValue(key, v),
    };
  }
</script>

{#snippet systemPrompt()}
  <InspectorSection id="system-prompt" title={t('inspector.chat.systemPrompt')} icon={MessageSquareText}>
    <div class="field">
      <div class="row">
        <label for="system-prompt" title={t('inspector.chat.systemPromptTip')}>{t('inspector.chat.systemPromptLabel')}</label>
        <button type="button" class="chip" onclick={openEditor} title="Ctrl+E">{t('inspector.chat.editor')}</button>
      </div>
      <textarea
        id="system-prompt"
        rows="5"
        placeholder={t('inspector.chat.systemPromptPlaceholder')}
        bind:value={promptDraft}
        onblur={savePrompt}
        onkeydown={promptKeys}
      ></textarea>
      <p class="hint small right">{t('inspector.chat.tokens', { n: estimateTokens(promptDraft) })}</p>
    </div>
  </InspectorSection>
{/snippet}

{#snippet conversationNotes()}
  <InspectorSection id="notes" title={t('inspector.chat.notes')} icon={NotebookPen} open={false}>
    {#if chat.currentId !== null}
      <textarea
        rows="5"
        aria-label={t('inspector.chat.notes')}
        placeholder={t('inspector.chat.notesPlaceholder')}
        bind:value={notes}
        oninput={notesInput}
        onblur={flushNotes}
      ></textarea>
      <p class="hint small">{t('inspector.chat.notesHint')}</p>
    {:else}
      <p class="hint small">{t('inspector.chat.notesNoChat')}</p>
    {/if}
  </InspectorSection>
{/snippet}

{#if model}
  <p class="model" title={model.label}>{model.label}</p>

  {#if expert}
    <InspectorSection id="preset" title={t('inspector.chat.preset')} icon={Package}>
      <select aria-label={t('inspector.chat.preset')} value={params.preset_id === null ? '' : String(params.preset_id)} onchange={(e) => choosePreset(e.currentTarget.value)}>
        <option value="">{t('inspector.chat.presetNone')}</option>
        {#each presets as p (p.id)}
          <option value={String(p.id)}>{p.id === params.preset_id && presetChanged ? t('inspector.chat.presetChanged', { name: p.name }) : p.name}</option>
        {/each}
      </select>
      {#if naming}
        <form class="row" onsubmit={(e) => (e.preventDefault(), void submitName())}>
          <!-- svelte-ignore a11y_autofocus -->
          <input
            class="grow"
            aria-label={t('inspector.chat.presetName')}
            placeholder={t('inspector.chat.presetName')}
            maxlength="80"
            autofocus
            bind:value={presetName}
            onkeydown={(e) => e.key === 'Escape' && (naming = null)}
          />
          <button type="submit" class="btn btn-primary" disabled={!presetName.trim()}>{t('inspector.chat.presetSave')}</button>
          <button type="button" class="icon-btn" aria-label={t('inspector.chat.cancel')} onclick={() => (naming = null)}><X size={16} aria-hidden="true" /></button>
        </form>
      {:else}
        <div class="row">
          <button type="button" class="btn grow" onclick={() => startNaming('new')}><Plus size={14} aria-hidden="true" />{t('inspector.chat.presetSaveAs')}</button>
          <details class="menu" bind:this={presetMenu}>
            <summary class="icon-btn" aria-label={t('inspector.chat.presetMenu')} title={t('inspector.chat.presetMenu')}><EllipsisVertical size={16} aria-hidden="true" /></summary>
            <div class="menu-list" role="menu">
              <button type="button" role="menuitem" disabled={!presetChanged} onclick={updatePreset}>{t('inspector.chat.presetUpdate')}</button>
              <button type="button" role="menuitem" disabled={!preset} onclick={() => startNaming('rename')}>{t('inspector.chat.presetRename')}</button>
              <button type="button" role="menuitem" class="danger" disabled={!preset} onclick={deletePreset}>
                {confirmDelete ? t('inspector.chat.presetDeleteConfirm') : t('inspector.chat.presetDelete')}
              </button>
            </div>
          </details>
        </div>
      {/if}
    </InspectorSection>
  {:else}
    <fieldset>
      <legend>{t('inspector.chat.style')}</legend>
      <div class="styles">
        {#each RESPONSE_STYLES as s (s)}
          <label class:checked={style === s}>
            <input type="radio" name="response-style" value={s} checked={style === s} onchange={() => chooseStyle(s)} />
            {t(`inspector.chat.styles.${s}`)}
          </label>
        {/each}
      </div>
      {#if style === null}<p class="hint">{t('inspector.chat.custom')}</p>{/if}
    </fieldset>
  {/if}

  {@render systemPrompt()}

  {#if expert}
    <InspectorSection id="reasoning" title={t('inspector.chat.reasoning')} icon={Brain}>
      <div class="row">
        <label class="check grow" title={t('inspector.chat.reasoningBudgetTip')}>
          <input
            type="checkbox"
            checked={params.reasoning_budget !== null}
            onchange={(e) => save({ ...params, reasoning_budget: e.currentTarget.checked ? REASONING_BUDGET_START : null })}
          />
          {t('inspector.chat.reasoningBudget')}
        </label>
        {#if params.reasoning_budget !== null}
          <input
            class="number"
            type="number"
            min="0"
            max={REASONING_BUDGET_MAX}
            step="128"
            aria-label={t('inspector.chat.reasoningBudget')}
            value={params.reasoning_budget}
            onchange={(e) => {
              const n = parseCount(e.currentTarget.value, 0, REASONING_BUDGET_MAX);
              if (n !== null) void save({ ...params, reasoning_budget: n });
            }}
          />
        {:else}
          <span class="muted">{t('inspector.chat.unrestricted')}</span>
        {/if}
      </div>
    </InspectorSection>

    <InspectorSection id="settings" title={t('inspector.chat.settings')} icon={Wrench}>
      <ParamSlider {...slider('temperature')} />

      <div class="row">
        <label class="check grow" title={t('inspector.chat.maxTokensTip')}>
          <input
            type="checkbox"
            checked={params.max_tokens !== null}
            onchange={(e) => save({ ...params, max_tokens: e.currentTarget.checked ? MAX_TOKENS_START : null })}
          />
          {t('inspector.chat.maxTokens')}
        </label>
        {#if params.max_tokens !== null}
          <input
            class="number"
            type="number"
            min="1"
            max={MAX_TOKENS_MAX}
            step="128"
            aria-label={t('inspector.chat.maxTokens')}
            value={params.max_tokens}
            onchange={(e) => {
              const n = parseCount(e.currentTarget.value, 1, MAX_TOKENS_MAX);
              if (n !== null) void save({ ...params, max_tokens: n });
            }}
          />
        {/if}
      </div>

      <div class="row">
        <label class="grow" for="context-overflow" title={t('inspector.chat.overflowTip')}>{t('inspector.chat.overflow')}</label>
        <select
          id="context-overflow"
          value={params.context_overflow ?? 'stop_at_limit'}
          onchange={(e) => {
            const v = e.currentTarget.value as ContextOverflow;
            void save({ ...params, context_overflow: v === 'stop_at_limit' ? null : v });
          }}
        >
          {#each OVERFLOW as o (o)}
            <option value={o}>{t(`inspector.chat.overflows.${o}`)}</option>
          {/each}
        </select>
      </div>

      <div class="field">
        <div class="row">
          <label class="grow" for="stop-strings" title={t('inspector.chat.stopTip')}>{t('inspector.chat.stop')}</label>
          <input
            id="stop-strings"
            class="stop-input"
            placeholder={t('inspector.chat.stopPlaceholder')}
            maxlength="200"
            bind:value={stopDraft}
            onkeydown={(e) => {
              if (e.key === 'Enter') {
                e.preventDefault();
                addStop();
              }
            }}
          />
        </div>
        {#if params.stop.length}
          <ul class="chips">
            {#each params.stop as s (s)}
              <li>
                <code>{JSON.stringify(s).slice(1, -1)}</code>
                <button type="button" class="chip-x" aria-label={t('inspector.chat.stopRemove', { text: s })} onclick={() => removeStop(s)}><X size={12} aria-hidden="true" /></button>
              </li>
            {/each}
          </ul>
        {/if}
      </div>

      <ParamSlider {...slider('cpu_threads')} max={threadsMax} />

      <div class="param">
        <div class="head">
          <label for="param-gpu" title={t('inspector.chat.gpuTip')}>{t('inspector.chat.gpu')}</label>
          <label class="auto">
            <input
              type="checkbox"
              checked={params.gpu_layers === null}
              onchange={(e) => save({ ...params, gpu_layers: e.currentTarget.checked ? null : GPU_LAYERS_ALL })}
            />
            {t('inspector.auto')}
          </label>
        </div>
        {#if layers !== null}
          <input
            id="param-gpu"
            type="range"
            min="0"
            max={layers}
            step="1"
            value={gpuSliderValue(params.gpu_layers, layers)}
            disabled={params.gpu_layers === null}
            oninput={(e) => (params = { ...params, gpu_layers: gpuFromSlider(Number(e.currentTarget.value), layers ?? 0) })}
            onchange={(e) => save({ ...params, gpu_layers: gpuFromSlider(Number(e.currentTarget.value), layers ?? 0) })}
          />
        {:else}
          <select
            id="param-gpu"
            value={String(params.gpu_layers ?? GPU_LAYERS_ALL)}
            disabled={params.gpu_layers === null}
            onchange={(e) => save({ ...params, gpu_layers: Number(e.currentTarget.value) })}
          >
            <option value={String(GPU_LAYERS_ALL)}>{t('inspector.chat.gpuAll')}</option>
            <option value="0">{t('inspector.chat.gpuNone')}</option>
          </select>
        {/if}
        {#if params.gpu_layers !== null}<output class="gpu-value" for="param-gpu">{gpuLabel(params.gpu_layers, layers)}</output>{/if}
      </div>
      <p class="hint small">{t('inspector.chat.reloadHint')}</p>
    </InspectorSection>

    <InspectorSection id="sampling" title={t('inspector.chat.sampling')} icon={SlidersHorizontal}>
      <ParamSlider {...slider('top_k')} />
      <ParamSlider {...slider('repeat_penalty')} />
      <ParamSlider {...slider('presence_penalty')} />
      <ParamSlider {...slider('top_p')} />
      <ParamSlider {...slider('min_p')} />
    </InspectorSection>

    <InspectorSection id="structured" title={t('inspector.chat.structured')} icon={Braces} open={false}>
      <label class="switch">
        <span title={t('inspector.chat.structuredTip')}>{t('inspector.chat.structured')}</span>
        <input type="checkbox" role="switch" checked={params.json_schema !== null} onchange={(e) => setStructured(e.currentTarget.checked)} />
      </label>
      {#if params.json_schema !== null || schemaError}
        <textarea
          class="code"
          rows="8"
          spellcheck="false"
          aria-label={t('inspector.chat.schema')}
          aria-invalid={schemaError}
          bind:value={schemaDraft}
          onblur={saveSchema}
        ></textarea>
        {#if schemaError}<p class="note note-error small" role="alert">{t('inspector.chat.schemaInvalid')}</p>{/if}
        <p class="hint small">{t('inspector.chat.structuredHint')}</p>
      {/if}
    </InspectorSection>

    <InspectorSection id="speculative" title={t('inspector.chat.speculative')} icon={Rabbit} open={false}>
      <div class="field">
        <label for="draft-model" title={t('inspector.chat.draftTip')}>{t('inspector.chat.draftModel')}</label>
        <select id="draft-model" value={draftValue} onchange={(e) => chooseDraft(e.currentTarget.value)}>
          <option value="">{t('inspector.chat.draftNone')}</option>
          {#each drafts as d (`${d.model_id}/${d.variant_id}`)}
            <option value={`${d.model_id}/${d.variant_id}`}>{d.name}</option>
          {/each}
          {#if draftMissing && params.draft}
            <option value={draftValue}>{t('inspector.chat.draftGone', { name: params.draft.model_id })}</option>
          {/if}
        </select>
        {#if !drafts.length}<p class="hint small">{t('inspector.chat.draftEmpty')}</p>{/if}
      </div>
      <ParamSlider {...slider('draft_p_min')} disabled={!params.draft} />
      <ParamSlider {...slider('draft_min')} disabled={!params.draft} />
      <ParamSlider {...slider('draft_max')} disabled={!params.draft} />
      <label class="switch">
        <span title={t('inspector.chat.showDraftTip')}>{t('inspector.chat.showDraft')}</span>
        <input
          type="checkbox"
          role="switch"
          checked={params.show_draft}
          disabled={!params.draft}
          onchange={(e) => save({ ...params, show_draft: e.currentTarget.checked })}
        />
      </label>
      <p class="hint small">{t('inspector.chat.reloadHint')}</p>
    </InspectorSection>
  {/if}

  {@render conversationNotes()}

  {#if expert}
    <button type="button" class="btn reset" disabled={isAuto(params)} onclick={() => (save({ ...AUTO_MODEL_PARAMS }), fill(AUTO_MODEL_PARAMS))}>
      <RotateCcw size={14} aria-hidden="true" />{t('inspector.reset')}
    </button>
  {/if}
  <p class="hint">{t('inspector.chat.scope')}</p>
  {#if error}<p class="note note-error" role="alert">{error}</p>{/if}

  <dialog class="editor" bind:this={editor} aria-label={t('inspector.chat.systemPrompt')} onclose={savePrompt}>
    <div class="editor-head">
      <h3>{t('inspector.chat.systemPrompt')}</h3>
      <button type="button" class="icon-btn" aria-label={t('inspector.chat.close')} onclick={() => editor?.close()}><X size={18} aria-hidden="true" /></button>
    </div>
    <textarea
      rows="20"
      aria-label={t('inspector.chat.systemPrompt')}
      placeholder={t('inspector.chat.systemPromptPlaceholder')}
      bind:value={promptDraft}
    ></textarea>
    <div class="editor-foot">
      <span class="hint small">{t('inspector.chat.tokens', { n: estimateTokens(promptDraft) })}</span>
      <button type="button" class="btn btn-primary" onclick={() => editor?.close()}>{t('inspector.chat.done')}</button>
    </div>
  </dialog>
{:else}
  <p class="hint">{t('inspector.chat.noModel')}</p>
{/if}

<style>
  .model {
    margin: var(--space-2) 0 var(--space-3);
    overflow: hidden;
    color: var(--text-muted);
    font-size: var(--text-s);
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  fieldset {
    margin: 0 0 var(--space-4);
    padding: 0;
    border: 0;
  }

  legend {
    margin-bottom: var(--space-2);
    font-weight: 600;
  }

  .styles {
    display: flex;
    padding: 3px;
    border: 1px solid var(--border);
    border-radius: var(--radius-m);
    background: var(--bg);
  }

  .styles label {
    flex: 1;
    padding: var(--space-1) var(--space-2);
    border-radius: var(--radius-s);
    font-size: var(--text-s);
    text-align: center;
    cursor: pointer;
  }

  .styles label.checked {
    background: var(--accent);
    color: var(--accent-contrast);
  }

  .styles input {
    position: absolute;
    opacity: 0;
    pointer-events: none;
  }

  .styles label:has(input:focus-visible) {
    outline: 2px solid var(--focus);
    outline-offset: 2px;
  }

  .row {
    display: flex;
    align-items: center;
    gap: var(--space-2);
  }

  .grow {
    flex: 1;
    min-width: 0;
  }

  .field {
    display: grid;
    gap: var(--space-2);
  }

  .field > label,
  .row > label:not(.check) {
    font-weight: 500;
    cursor: help;
  }

  .check {
    display: inline-flex;
    align-items: center;
    gap: var(--space-2);
    font-weight: 500;
  }

  select,
  textarea {
    width: 100%;
  }

  .row select {
    width: auto;
    max-width: 60%;
  }

  textarea {
    resize: vertical;
  }

  textarea.code {
    font-family: var(--font-mono);
    font-size: var(--text-s);
  }

  .number {
    width: 92px;
    min-height: 30px;
    padding: 0 var(--space-2);
    border-radius: var(--radius-s);
    font-family: var(--font-mono);
    font-size: var(--text-s);
    text-align: right;
  }

  .stop-input {
    width: 55%;
    min-height: 30px;
    font-size: var(--text-s);
  }

  .chip {
    padding: 2px var(--space-2);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-s);
    background: var(--surface);
    color: var(--text);
    font-size: var(--text-xs);
    cursor: pointer;
  }

  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-1);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .chips li {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 2px 2px 2px var(--space-2);
    border-radius: var(--radius-pill);
    background: var(--surface-2);
    font-size: var(--text-xs);
  }

  .chip-x {
    display: inline-grid;
    place-items: center;
    width: 18px;
    height: 18px;
    padding: 0;
    border: 0;
    border-radius: var(--radius-pill);
    background: none;
    color: var(--text-muted);
    cursor: pointer;
  }

  .chip-x:hover {
    background: var(--surface-3);
  }

  .switch {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
  }

  .switch span {
    cursor: help;
  }

  .switch input {
    appearance: none;
    position: relative;
    width: 36px;
    height: 20px;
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
    width: 16px;
    height: 16px;
    border-radius: 50%;
    background: var(--surface);
    transition: transform var(--dur-fast) var(--ease);
  }

  .switch input:checked {
    background: var(--accent);
  }

  .switch input:checked::after {
    transform: translateX(16px);
  }

  .switch input:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .menu {
    position: relative;
  }

  .menu summary {
    list-style: none;
    cursor: pointer;
  }

  .menu summary::-webkit-details-marker {
    display: none;
  }

  .menu-list {
    position: absolute;
    right: 0;
    z-index: 5;
    display: grid;
    min-width: 200px;
    padding: var(--space-1);
    border: 1px solid var(--border);
    border-radius: var(--radius-m);
    background: var(--surface);
    box-shadow: var(--shadow);
  }

  .menu-list button {
    padding: var(--space-2) var(--space-3);
    border: 0;
    border-radius: var(--radius-s);
    background: none;
    color: var(--text);
    font: inherit;
    font-size: var(--text-s);
    text-align: left;
    cursor: pointer;
  }

  .menu-list button:hover:not(:disabled) {
    background: var(--surface-2);
  }

  .menu-list button:disabled {
    color: var(--text-faint);
    cursor: not-allowed;
  }

  .menu-list button.danger:not(:disabled) {
    color: var(--error);
  }

  .head {
    display: flex;
    align-items: baseline;
    gap: var(--space-2);
  }

  .head > label:first-child {
    flex: 1;
    font-weight: 500;
    cursor: help;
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

  .gpu-value {
    display: block;
    font-size: var(--text-s);
  }

  .muted {
    color: var(--text-muted);
    font-size: var(--text-s);
  }

  .reset {
    justify-self: start;
    margin-top: var(--space-4);
  }

  .hint {
    margin-top: var(--space-3);
    color: var(--text-muted);
    font-size: var(--text-s);
  }

  .hint.small,
  .note.small {
    margin-top: 0;
    font-size: var(--text-xs);
  }

  .right {
    text-align: right;
  }

  .note {
    margin-top: var(--space-3);
  }

  .editor {
    width: min(760px, 92vw);
    padding: var(--space-5);
    border: 1px solid var(--border);
    border-radius: var(--radius-l);
    background: var(--surface);
    color: var(--text);
    box-shadow: var(--shadow);
  }

  .editor::backdrop {
    background: var(--overlay);
  }

  .editor-head,
  .editor-foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
  }

  .editor-head h3 {
    margin: 0;
    font-size: var(--text-l);
  }

  .editor textarea {
    margin: var(--space-3) 0;
    min-height: 50vh;
  }
</style>
