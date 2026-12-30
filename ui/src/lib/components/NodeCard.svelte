<script lang="ts">
  import X from '@lucide/svelte/icons/x';
  import { t } from '../i18n/index.svelte';
  import type { DecisionQuestion } from '../ipc';
  import DecisionQuestions from './DecisionQuestions.svelte';
  import { labelsOf, YES, NO } from '../decisions';
  import { modelOptions } from '../media';
  import { chatModelOptions } from '../chat.svelte';
  import { models } from '../stores.svelte';
  import { voices } from '../voices.svelte';
  import { TTS_LANGUAGES } from '../tts';
  import {
    EXPERT_KINDS,
    INPUT_KINDS,
    KIND_MODALITY,
    MAX_PROMPT_CHARS,
    OPERATION_KINDS,
    WIRABLE,
    connect,
    consumers,
    inputSockets,
    isInput,
    nodeIssues,
    outputSocket,
    patchParams,
    removeNode,
    setKind,
    sourceOptions,
    wireInto,
    wireIssuesInto,
    type Graph,
    type GraphNode,
    type Issue,
    type NodeKind,
    type NodeParams,
  } from '../automation';
  import { kindName, nodeName, socketName, typeName } from '../automationText';

  /** One node of an automation as a card: kind, sources, parameters, problems (ADR 0057). */
  let {
    graph,
    node,
    issues,
    expert,
    onchange,
  }: { graph: Graph; node: GraphNode; issues: Issue[]; expert: boolean; onchange: (g: Graph) => void } = $props();

  const STT_LANGUAGES = ['auto', 'pl', 'en', 'de', 'uk', 'fr', 'es'] as const;
  const ASPECTS = ['1:1', '3:4', '16:9'] as const;

  let own = $derived(nodeIssues(issues, node.id));
  let wireProblems = $derived(wireIssuesInto(graph, issues, node.id));
  /** Basic hides optional inputs (the chat image) until they are wired. */
  let sockets = $derived(inputSockets(node).filter((s) => expert || s.required || wireInto(graph, node.id, s.name)));
  let readers = $derived(consumers(graph, node.id));
  let out = $derived(outputSocket(node.kind));
  let p = $derived(node.params);
  let modality = $derived(KIND_MODALITY[node.kind]);
  let modelList = $derived(
    modality === undefined ? [] : modality === 'llm' ? chatModelOptions(models.list) : modelOptions(models.list, modality),
  );

  /** Kinds offered when changing this node; Basic keeps a kind it already has. */
  let kinds = $derived(
    (isInput(node.kind) ? INPUT_KINDS : OPERATION_KINDS).filter((k) => expert || !EXPERT_KINDS.includes(k) || k === node.kind),
  );

  function patch(values: Partial<NodeParams>) {
    onchange(patchParams(graph, node.id, values));
  }

  function setLabel(value: string) {
    onchange({ ...graph, nodes: graph.nodes.map((n) => (n.id === node.id ? { ...n, label: value.trim() ? value : null } : n)) });
  }

  function num(raw: string): number | null {
    if (raw.trim() === '') return null;
    const n = Number(raw);
    return Number.isFinite(n) ? n : null;
  }

  function toggleWired(param: string, on: boolean) {
    const wired = (p.wired ?? []).filter((w) => w !== param);
    patch({ wired: on ? [...wired, param] : wired });
  }

  function setSpeech(key: string, raw: string) {
    const speech = { ...(p.speech ?? {}) };
    const n = num(raw);
    if (n === null) delete speech[key];
    else speech[key] = n;
    patch({ speech });
  }

  function modelValue(): string {
    return p.model ? `${p.model.model_id}/${p.model.variant_id}` : '';
  }

  function setModel(value: string) {
    const [model_id, variant_id] = value.split('/');
    patch({ model: model_id && variant_id ? { model_id, variant_id } : null });
  }

  function answerLabel(label: string): string {
    return label === YES ? t('decisions.yes') : label === NO ? t('decisions.no') : label;
  }

  function setGate(answer: string) {
    patch({ gate: answer ? { answer, min_percent: p.gate?.min_percent ?? null } : null });
  }

  function setGateMin(raw: string) {
    if (!p.gate) return;
    const n = num(raw);
    patch({ gate: { ...p.gate, min_percent: n === null ? null : Math.max(0, Math.min(100, Math.round(n))) } });
  }

  function sourceOf(socket: string): string {
    return wireInto(graph, node.id, socket)?.from.node ?? '';
  }
</script>

<div class="card" class:bad={own.length > 0 || wireProblems.length > 0} data-node={node.id}>
  <div class="head">
    <label class="sr-only" for={`kind-${node.id}`}>{t('pipelines.mode')}</label>
    <select id={`kind-${node.id}`} value={node.kind} onchange={(e) => onchange(setKind(graph, node.id, e.currentTarget.value as NodeKind))}>
      {#each kinds as k (k)}<option value={k}>{kindName(k)}</option>{/each}
    </select>
    {#if out}<span class="muted small">→ {typeName(out.type)}</span>{/if}
    <span class="spacer"></span>
    <button type="button" class="icon-btn danger" aria-label={t('pipelines.removeStep')} title={t('pipelines.removeStep')}
      onclick={() => onchange(removeNode(graph, node.id))}><X size={14} aria-hidden="true" /></button>
  </div>

  {#if isInput(node.kind) || expert}
    <label class="field">
      <span class="small muted">{t('automations.label')}</span>
      <input type="text" value={node.label ?? ''} maxlength="40" placeholder={kindName(node.kind)}
        oninput={(e) => setLabel(e.currentTarget.value)} />
    </label>
  {/if}

  <!-- Sources: one choice per input socket ("Bierze z"). -->
  {#each sockets as s (s.name)}
    {@const options = sourceOptions(graph, node, s)}
    {@const problem = wireProblems.find((w) => w.socket === s.name)}
    <label class="field inline source" class:bad={problem}>
      <span class="small muted">{t('automations.takes', { what: socketName(node, s) })}</span>
      <select value={sourceOf(s.name)} onchange={(e) => onchange(connect(graph, e.currentTarget.value || null, node.id, s.name))}>
        <option value="">{s.required ? t('automations.pick') : t('automations.none')}</option>
        {#each options as o (o.id)}<option value={o.id}>{nodeName(graph, o)}</option>{/each}
      </select>
      {#if problem}<span class="small error">{t(`pipelines.issues.${problem.code}`)}</span>{/if}
    </label>
  {/each}

  <!-- Parameters, Basic first. -->
  {#if node.kind === 'input_text'}
    {#if expert}
      <label class="field">
        <span class="small muted">{t('automations.defaultText')}</span>
        <textarea rows="2" value={p.text ?? ''} oninput={(e) => patch({ text: e.currentTarget.value })}></textarea>
      </label>
    {/if}
  {:else if node.kind === 'input_number'}
    <div class="row">
      <label class="field inline">
        <span class="small muted">{t('automations.defaultNumber')}</span>
        <input type="number" value={p.number ?? ''} oninput={(e) => patch({ number: num(e.currentTarget.value) })} />
      </label>
      {#if expert}
        <label class="field inline">
          <span class="small muted">{t('automations.min')}</span>
          <input type="number" value={p.min ?? ''} oninput={(e) => patch({ min: num(e.currentTarget.value) })} />
        </label>
        <label class="field inline">
          <span class="small muted">{t('automations.max')}</span>
          <input type="number" value={p.max ?? ''} oninput={(e) => patch({ max: num(e.currentTarget.value) })} />
        </label>
      {/if}
    </div>
  {:else if node.kind === 'chat'}
    <label class="field">
      <span class="small muted">{t('pipelines.prompt')}</span>
      <textarea rows="4" value={p.prompt ?? ''} maxlength={MAX_PROMPT_CHARS}
        oninput={(e) => patch({ prompt: e.currentTarget.value })}></textarea>
      <span class="small muted" title={t('pipelines.promptTip')}>{t('automations.promptHint')}</span>
    </label>
  {:else if node.kind === 'transcribe'}
    <label class="field inline">
      <span class="small muted">{t('workshop.stt.language')}</span>
      <select value={p.language ?? 'auto'} onchange={(e) => patch({ language: e.currentTarget.value })}>
        {#each STT_LANGUAGES as l (l)}<option value={l}>{t(`workshop.stt.languages.${l}`)}</option>{/each}
      </select>
    </label>
  {:else if node.kind === 'speak'}
    <div class="row">
      <label class="field inline">
        <span class="small muted">{t('workshop.tts.voice')}</span>
        <select value={p.voice_id ?? ''} onchange={(e) => patch({ voice_id: e.currentTarget.value ? Number(e.currentTarget.value) : null })}>
          <option value="">{t('workshop.tts.modelVoice')}</option>
          {#each voices.list.filter((v) => v.sample_exists) as v (v.id)}<option value={v.id}>{v.name}</option>{/each}
        </select>
      </label>
      <label class="field inline">
        <span class="small muted">{t('workshop.tts.language')}</span>
        <select value={p.language ?? 'pl'} onchange={(e) => patch({ language: e.currentTarget.value })}>
          {#each TTS_LANGUAGES as l (l)}<option value={l}>{t(`workshop.tts.languages.${l}`)}</option>{/each}
        </select>
      </label>
    </div>
  {:else if node.kind === 'join'}
    <label class="field">
      <span class="small muted">{t('automations.separator')}</span>
      <input type="text" value={p.separator ?? ''} maxlength="200" placeholder={t('automations.separatorHint')}
        oninput={(e) => patch({ separator: e.currentTarget.value || null })} />
    </label>
  {:else if node.kind === 'image'}
    <div class="chip-group" role="radiogroup" aria-label={t('workshop.image.aspect')}>
      {#each ASPECTS as a (a)}
        <button type="button" role="radio" aria-checked={(p.aspect ?? '1:1') === a} class="chip"
          class:active={(p.aspect ?? '1:1') === a} onclick={() => patch({ aspect: a })}>{a}</button>
      {/each}
    </div>
  {:else if node.kind === 'decide' && p.question}
    <DecisionQuestions single
      bind:questions={() => [p.question!], (v: DecisionQuestion[]) => patch({ question: v[0] ?? null, gate: p.gate && v[0] && labelsOf(v[0]).includes(p.gate.answer) ? p.gate : null })} />
    <div class="row">
      <label class="field inline">
        <span class="small muted">{t('decisions.gate')}</span>
        <select value={p.gate?.answer ?? ''} onchange={(e) => setGate(e.currentTarget.value)}>
          <option value="">{t('decisions.gateAlways')}</option>
          {#each labelsOf(p.question).filter((l) => l.trim()) as l (l)}<option value={l}>{answerLabel(l)}</option>{/each}
        </select>
      </label>
      {#if p.gate}
        <label class="field inline" title={t('decisions.gateMinHint')}>
          <span class="small muted">{t('decisions.gateMin')}</span>
          <input type="number" min="0" max="100" step="5" value={p.gate.min_percent ?? ''} oninput={(e) => setGateMin(e.currentTarget.value)} />
        </label>
      {/if}
    </div>
  {/if}

  {#if expert && modality}
    <details class="expert">
      <summary class="small">{t('automations.expert')}</summary>
      <div class="row">
        <label class="field inline">
          <span class="small muted">{t('pipelines.model')}</span>
          <select value={modelValue()} onchange={(e) => setModel(e.currentTarget.value)}>
            <option value="">{t('chat.defaultModel')}</option>
            {#each modelList as o (`${o.modelId}/${o.variantId}`)}
              <option value={`${o.modelId}/${o.variantId}`}>{o.label}</option>
            {/each}
          </select>
        </label>
        {#if node.kind === 'chat'}
          {#if !(p.wired ?? []).includes('temperature')}
            <label class="field inline">
              <span class="small muted">{t('automations.params.temperature')}</span>
              <input type="number" min="0" max="2" step="0.1" value={p.temperature ?? ''} oninput={(e) => patch({ temperature: num(e.currentTarget.value) })} />
            </label>
          {/if}
          <label class="field inline">
            <span class="small muted">{t('automations.params.max_tokens')}</span>
            <input type="number" min="1" step="64" value={p.max_tokens ?? ''} oninput={(e) => patch({ max_tokens: num(e.currentTarget.value) })} />
          </label>
          <label class="field inline">
            <span class="small muted">{t('automations.params.top_p')}</span>
            <input type="number" min="0" max="1" step="0.05" value={p.top_p ?? ''} oninput={(e) => patch({ top_p: num(e.currentTarget.value) })} />
          </label>
        {:else if node.kind === 'speak'}
          {#if !(p.wired ?? []).includes('speed')}
            <label class="field inline">
              <span class="small muted">{t('automations.params.speed')}</span>
              <input type="number" min="0.5" max="2" step="0.1" value={p.speech?.speed ?? ''} oninput={(e) => setSpeech('speed', e.currentTarget.value)} />
            </label>
          {/if}
        {:else if node.kind === 'image'}
          {#if !(p.wired ?? []).includes('seed')}
            <label class="field inline">
              <span class="small muted">{t('automations.params.seed')}</span>
              <input type="number" min="0" step="1" value={p.seed ?? ''} oninput={(e) => patch({ seed: num(e.currentTarget.value) })} />
            </label>
          {/if}
          <label class="field inline">
            <span class="small muted">{t('automations.params.steps')}</span>
            <input type="number" min="1" max="150" step="1" value={p.steps ?? ''} oninput={(e) => patch({ steps: num(e.currentTarget.value) })} />
          </label>
          <label class="field inline">
            <span class="small muted">{t('automations.params.cfg')}</span>
            <input type="number" min="0" max="30" step="0.5" value={p.cfg ?? ''} oninput={(e) => patch({ cfg: num(e.currentTarget.value) })} />
          </label>
        {/if}
      </div>
      {#if node.kind === 'image'}
        <label class="field">
          <span class="small muted">{t('automations.params.negative_prompt')}</span>
          <input type="text" value={p.negative_prompt ?? ''} oninput={(e) => patch({ negative_prompt: e.currentTarget.value || null })} />
        </label>
      {/if}
      {#each WIRABLE[node.kind] ?? [] as param (param)}
        <label class="check small">
          <input type="checkbox" checked={(p.wired ?? []).includes(param)} onchange={(e) => toggleWired(param, e.currentTarget.checked)} />
          {t('automations.wire', { param: t(`automations.params.${param}`) })}
        </label>
      {/each}
    </details>
  {/if}

  {#if readers.length > 1}
    <p class="small muted">{t('automations.feeds', { count: readers.length })}</p>
  {/if}
  {#if (p.after ?? []).length > 0}
    <p class="small muted">{t('automations.after')}</p>
  {/if}
  {#if modality && modelList.length === 0}
    <p class="note note-warn small">{t('pipelines.needModel', { mode: kindName(node.kind) })}</p>
  {/if}
  {#each own as code (code)}
    <p class="note note-error small" role="alert">{t(`pipelines.issues.${code}`)}</p>
  {/each}
</div>

<style>
  .card {
    display: grid;
    gap: var(--space-2);
    padding: var(--space-3);
    border: 1px solid var(--border);
    border-radius: var(--radius-l);
    background: var(--surface);
  }

  .card.bad {
    border-color: var(--error);
  }

  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2);
  }

  .spacer {
    flex: 1;
  }

  .muted {
    color: var(--text-muted);
  }

  .small {
    font-size: var(--text-s);
  }

  .error {
    color: var(--error);
  }

  .field {
    display: grid;
    gap: var(--space-1);
  }

  .field.inline {
    display: inline-grid;
    justify-self: start;
  }

  .source.bad select {
    border-color: var(--error);
  }

  .row {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-3);
  }

  textarea {
    width: 100%;
    resize: vertical;
  }

  .chip-group {
    display: flex;
    gap: var(--space-1);
  }

  .chip {
    min-height: 28px;
    padding: 0 var(--space-3);
    border: 1px solid var(--border);
    border-radius: var(--radius-pill);
    background: var(--surface-2);
    color: var(--text);
    font-size: var(--text-s);
  }

  .chip.active {
    border-color: var(--accent);
    background: var(--accent-soft);
  }

  .expert {
    display: grid;
    gap: var(--space-2);
  }

  .expert summary {
    color: var(--text-muted);
    cursor: pointer;
  }

  .check {
    display: flex;
    align-items: center;
    gap: var(--space-2);
  }
</style>
