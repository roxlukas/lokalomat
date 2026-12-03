<script lang="ts">
  import { onDestroy } from 'svelte';
  import ArrowCounterClockwise from 'phosphor-svelte/lib/ArrowCounterClockwiseIcon';
  import { t } from '../lib/i18n/index.svelte';
  import { RESPONSE_STYLES, type ParamSpec } from '../lib/modelParams';
  import { readLocal } from '../lib/storage';
  import {
    AUTO_PHONE_PARAMS,
    isSchema,
    parseTokenIds,
    PHONE_SPECS,
    phoneStyleOf,
    phoneThreadsMax,
    readExpert,
    readFacts,
    readPhoneParams,
    withPhoneStyle,
    withPhoneValue,
    writeExpert,
    writePhoneParams,
    type PhoneBackend,
    type PhoneParamKey,
    type PhoneParams,
    type Speculative,
    type Thinking,
  } from './localParams';

  /**
   * Inspector of the model on the phone (ADR 0047). Basic: the response style and the
   * instructions, like on the computer. Expert: everything LiteRT-LM lets the app change.
   */

  // The chat screen keeps the chosen phone model under this key (MobileLocalChat.svelte).
  const chosen = readLocal<string>('lokalsi.mobile.local.model', '');
  /** What the chosen model file said when it was last loaded; unknown before the first chat. */
  const facts = readFacts()[chosen] ?? null;

  const saved = readPhoneParams();
  let params = $state<PhoneParams>(saved);
  let expert = $state(readExpert());
  const style = $derived(phoneStyleOf(params));
  const threadsMax = phoneThreadsMax();
  const contextMax = facts?.maxContext ?? PHONE_SPECS.context_tokens.max;

  // Text fields keep their own draft and save when they lose focus.
  let promptDraft = $state(saved.system_prompt ?? '');
  let schemaDraft = $state(saved.json_schema ?? '');
  let schemaError = $state(false);
  let templateDraft = $state(saved.chat_template ?? '');
  let suppressDraft = $state(saved.suppress_tokens.join(', '));

  // Closing Settings keeps what was typed.
  onDestroy(() => {
    savePrompt();
    saveTemplate();
    saveSuppress();
    if (params.json_schema !== null) saveSchema();
  });

  function save(next: PhoneParams) {
    params = next;
    writePhoneParams(next);
  }

  function setExpert(on: boolean) {
    expert = on;
    writeExpert(on);
  }

  function savePrompt() {
    const text = promptDraft.trim() ? promptDraft : null;
    if (text !== params.system_prompt) save({ ...params, system_prompt: text });
  }

  function saveTemplate() {
    const text = templateDraft.trim() ? templateDraft : null;
    if (text !== params.chat_template) save({ ...params, chat_template: text });
  }

  function saveSuppress() {
    const ids = parseTokenIds(suppressDraft);
    suppressDraft = ids.join(', ');
    if (ids.join() !== params.suppress_tokens.join()) save({ ...params, suppress_tokens: ids });
  }

  function setStructured(on: boolean) {
    if (!on) {
      schemaError = false;
      save({ ...params, json_schema: null });
      return;
    }
    if (!schemaDraft.trim()) schemaDraft = '{\n  "type": "object",\n  "properties": {}\n}';
    saveSchema();
  }

  function saveSchema() {
    schemaError = !isSchema(schemaDraft);
    if (!schemaError && schemaDraft !== params.json_schema) save({ ...params, json_schema: schemaDraft });
  }

  function reset() {
    save({ ...AUTO_PHONE_PARAMS });
    promptDraft = '';
    schemaDraft = '';
    schemaError = false;
    templateDraft = '';
    suppressDraft = '';
  }

  /** The model's own value where it is known, so switching Auto off starts there. */
  function specOf(key: PhoneParamKey): ParamSpec {
    const spec = PHONE_SPECS[key];
    // A model file stores 0 for a value it does not set.
    if (key === 'temperature' && facts?.temperature) return { ...spec, start: facts.temperature };
    if (key === 'top_k' && facts?.topK) return { ...spec, start: facts.topK };
    if (key === 'top_p' && facts?.topP) return { ...spec, start: facts.topP };
    if (key === 'context_tokens') return { ...spec, max: contextMax, start: Math.min(spec.start, contextMax) };
    if (key === 'threads') return { ...spec, max: threadsMax, start: Math.min(spec.start, threadsMax) };
    return spec;
  }

  function setValue(key: PhoneParamKey, value: number | null) {
    save(withPhoneValue(params, key, value, specOf(key).max));
  }

  function fromField(key: PhoneParamKey, text: string) {
    const n = Number(text);
    if (text.trim() !== '' && Number.isFinite(n)) setValue(key, n);
  }

  function shown(key: PhoneParamKey, spec: ParamSpec): string {
    const v = params[key] ?? spec.start;
    return spec.integer ? String(v) : v.toFixed(2);
  }
</script>

<!-- One numeric value: a number field, "Auto", and a slider unless `field` is set. -->
{#snippet param(key: PhoneParamKey, label: string, tip: string, field = false, disabled = false)}
  {@const spec = specOf(key)}
  <div class="param">
    <div class="head">
      <label for={`phone-${key}`}>{label}</label>
      <input
        class="number"
        type="number"
        inputmode="decimal"
        aria-label={label}
        min={spec.min}
        max={spec.max}
        step={spec.step}
        value={shown(key, spec)}
        disabled={disabled || params[key] === null}
        onchange={(e) => fromField(key, e.currentTarget.value)}
      />
      <label class="auto">
        <input type="checkbox" checked={params[key] === null} {disabled} onchange={(e) => setValue(key, e.currentTarget.checked ? null : spec.start)} />
        {t('inspector.auto')}
      </label>
    </div>
    {#if !field}
      <input
        id={`phone-${key}`}
        type="range"
        min={spec.min}
        max={spec.max}
        step={spec.step}
        value={params[key] ?? spec.start}
        disabled={disabled || params[key] === null}
        oninput={(e) => (params = withPhoneValue(params, key, Number(e.currentTarget.value), spec.max))}
        onchange={(e) => setValue(key, Number(e.currentTarget.value))}
      />
    {/if}
    <p class="tip">{tip}</p>
  </div>
{/snippet}

<section class="inspector" aria-labelledby="inspector-title">
  <h3 id="inspector-title">{t('mobile.inspector.title')}</h3>

  <div class="segments" role="radiogroup" aria-label={t('mobile.inspector.view')}>
    <button type="button" role="radio" aria-checked={!expert} class:checked={!expert} onclick={() => setExpert(false)}>Basic</button>
    <button type="button" role="radio" aria-checked={expert} class:checked={expert} onclick={() => setExpert(true)}>Expert</button>
  </div>

  {#if !expert}
    <fieldset>
      <legend>{t('inspector.chat.style')}</legend>
      <div class="segments">
        {#each RESPONSE_STYLES as s (s)}
          <label class:checked={style === s}>
            <input type="radio" name="phone-style" value={s} checked={style === s} onchange={() => save(withPhoneStyle(params, s))} />
            {t(`inspector.chat.styles.${s}`)}
          </label>
        {/each}
      </div>
      {#if style === null}<p class="tip">{t('inspector.chat.custom')}</p>{/if}
    </fieldset>
  {/if}

  <div class="group">
    <label class="title" for="phone-prompt">{t('inspector.chat.systemPrompt')}</label>
    <textarea
      id="phone-prompt"
      rows="4"
      placeholder={t('inspector.chat.systemPromptPlaceholder')}
      bind:value={promptDraft}
      onblur={savePrompt}
    ></textarea>
  </div>

  <div class="group">
    <label class="switch">
      <span>{t('mobile.inspector.artifacts')}</span>
      <input
        type="checkbox"
        role="switch"
        checked={params.artifacts}
        onchange={(e) => save({ ...params, artifacts: e.currentTarget.checked })}
      />
    </label>
    <p class="tip">{t('mobile.inspector.artifactsTip')}</p>
  </div>

  {#if expert}
    <div class="group">
      <h4>{t('inspector.chat.sampling')}</h4>
      {@render param('temperature', t('inspector.chat.temperature'), t('mobile.inspector.temperatureTip'))}
      {@render param('top_k', t('inspector.chat.top_k'), t('mobile.inspector.top_kTip'))}
      {@render param('top_p', t('inspector.chat.top_p'), t('mobile.inspector.top_pTip'))}
      {@render param('seed', t('mobile.inspector.seed'), t('mobile.inspector.seedTip'), true)}
    </div>

    <div class="group">
      <h4>{t('mobile.inspector.repetition')}</h4>
      {@render param('repetition_penalty', t('inspector.chat.repeat_penalty'), t('mobile.inspector.repetition_penaltyTip'))}
      {@render param('presence_penalty', t('inspector.chat.presence_penalty'), t('mobile.inspector.presence_penaltyTip'))}
      {@render param('frequency_penalty', t('mobile.inspector.frequency_penalty'), t('mobile.inspector.frequency_penaltyTip'))}
      {@render param('penalty_window', t('mobile.inspector.penalty_window'), t('mobile.inspector.penalty_windowTip'))}
      {@render param('no_repeat_ngram', t('mobile.inspector.no_repeat_ngram'), t('mobile.inspector.no_repeat_ngramTip'))}
      {@render param('ngram_window', t('mobile.inspector.ngram_window'), t('mobile.inspector.ngram_windowTip'), false, params.no_repeat_ngram === null)}
      <div class="param">
        <label for="phone-suppress">{t('mobile.inspector.suppress')}</label>
        <input
          id="phone-suppress"
          inputmode="numeric"
          placeholder={t('mobile.inspector.suppressPlaceholder')}
          bind:value={suppressDraft}
          onblur={saveSuppress}
        />
        <p class="tip">{t('mobile.inspector.suppressTip')}</p>
      </div>
    </div>

    <div class="group">
      <h4>{t('mobile.inspector.answer')}</h4>
      {@render param('max_tokens', t('mobile.inspector.max_tokens'), t('mobile.inspector.max_tokensTip'))}

      <div class="param">
        <div class="head">
          <label for="phone-thinking">{t('inspector.chat.reasoning')}</label>
          <select
            id="phone-thinking"
            value={params.thinking ?? ''}
            onchange={(e) => save({ ...params, thinking: (e.currentTarget.value || null) as Thinking | null })}
          >
            <option value="">{t('inspector.auto')}</option>
            <option value="on">{t('mobile.inspector.on')}</option>
            <option value="off">{t('mobile.inspector.off')}</option>
          </select>
        </div>
        <p class="tip">{t('mobile.inspector.thinkingTip')}</p>
        {#if facts && !facts.thinking}<p class="note note-warn small">{t('mobile.inspector.noThinking')}</p>{/if}
      </div>
      {@render param('thinking_budget', t('inspector.chat.reasoningBudget'), t('mobile.inspector.thinking_budgetTip'), false, params.thinking === 'off')}

      <label class="switch">
        <span>{t('inspector.chat.structured')}</span>
        <input
          type="checkbox"
          role="switch"
          checked={params.json_schema !== null || schemaError}
          onchange={(e) => setStructured(e.currentTarget.checked)}
        />
      </label>
      {#if params.json_schema !== null || schemaError}
        <textarea
          class="code"
          rows="6"
          spellcheck="false"
          aria-label={t('inspector.chat.schema')}
          aria-invalid={schemaError}
          bind:value={schemaDraft}
          onblur={saveSchema}
        ></textarea>
        {#if schemaError}<p class="note note-error small" role="alert">{t('inspector.chat.schemaInvalid')}</p>{/if}
      {/if}
      <p class="tip">{t('mobile.inspector.jsonTip')}</p>

      <div class="param">
        <label for="phone-template">{t('mobile.inspector.template')}</label>
        <textarea
          id="phone-template"
          class="code"
          rows="3"
          spellcheck="false"
          placeholder={t('mobile.inspector.templatePlaceholder')}
          bind:value={templateDraft}
          onblur={saveTemplate}
        ></textarea>
        <p class="tip">{t('mobile.inspector.templateTip')}</p>
      </div>
    </div>

    <div class="group">
      <h4>{t('inspector.chat.speculative')}</h4>
      <div class="param">
        <div class="head">
          <label for="phone-speculative">{t('mobile.inspector.speculative')}</label>
          <select
            id="phone-speculative"
            value={params.speculative ?? ''}
            onchange={(e) => save({ ...params, speculative: (e.currentTarget.value || null) as Speculative | null })}
          >
            <option value="">{t('inspector.auto')}</option>
            <option value="on">{t('mobile.inspector.on')}</option>
            <option value="off">{t('mobile.inspector.off')}</option>
            <option value="adaptive">{t('mobile.inspector.adaptive')}</option>
          </select>
        </div>
        <p class="tip">{t('mobile.inspector.speculativeTip')}</p>
        {#if facts && !facts.speculative}<p class="note note-warn small">{t('mobile.inspector.noSpeculative')}</p>{/if}
      </div>
      {@render param('speculative_lenience', t('mobile.inspector.lenience'), t('mobile.inspector.lenienceTip'), false, params.speculative === 'off')}
    </div>

    <div class="group">
      <h4>{t('mobile.inspector.loading')}</h4>
      <div class="param">
        <div class="head">
          <label for="phone-backend">{t('mobile.inspector.backend')}</label>
          <select
            id="phone-backend"
            value={params.backend}
            onchange={(e) => save({ ...params, backend: e.currentTarget.value as PhoneBackend })}
          >
            <option value="cpu">{t('mobile.inspector.cpu')}</option>
            <option value="gpu">{t('mobile.inspector.gpu')}</option>
          </select>
        </div>
        <p class="tip">{t('mobile.inspector.backendTip')}</p>
      </div>
      {@render param('threads', t('inspector.chat.cpu_threads'), t('mobile.inspector.threadsTip'), false, params.backend === 'gpu')}
      {@render param('context_tokens', t('mobile.inspector.context'), t('mobile.inspector.contextTip'))}
      <p class="tip">{t('inspector.chat.reloadHint')}</p>
    </div>

    <button type="button" class="btn reset" onclick={reset}>
      <ArrowCounterClockwise size={18} aria-hidden="true" />{t('inspector.reset')}
    </button>
  {/if}

  <p class="tip">{t('mobile.inspector.scope')}</p>
</section>

<style>
  .inspector {
    display: grid;
    gap: var(--space-3);
  }

  h3 {
    margin-bottom: var(--space-1);
    font-size: var(--text-m, 1rem);
  }

  h4 {
    margin: 0;
    font-size: var(--text-s);
    font-weight: 600;
    letter-spacing: 0.02em;
    text-transform: uppercase;
    color: var(--text-muted);
  }

  fieldset {
    margin: 0;
    padding: 0;
    border: 0;
  }

  legend {
    margin-bottom: var(--space-2);
    font-weight: 600;
  }

  .group {
    display: grid;
    gap: var(--space-3);
    padding: var(--space-3);
    border: 1px solid var(--border);
    border-radius: var(--radius-m);
    background: var(--surface);
  }

  .title,
  .param > label,
  .head > label:first-child {
    font-weight: 500;
  }

  .segments {
    display: flex;
    padding: 3px;
    border: 1px solid var(--border);
    border-radius: var(--radius-m);
    background: var(--bg);
  }

  .segments > button,
  .segments > label {
    flex: 1;
    min-height: 44px;
    display: grid;
    place-items: center;
    padding: var(--space-1) var(--space-2);
    border: 0;
    border-radius: var(--radius-s);
    background: none;
    color: var(--text);
    font: inherit;
    font-size: var(--text-s);
    text-align: center;
    cursor: pointer;
  }

  .segments > .checked {
    background: var(--accent);
    color: var(--accent-contrast);
  }

  .segments input {
    position: absolute;
    opacity: 0;
    pointer-events: none;
  }

  .segments label:has(input:focus-visible) {
    outline: 2px solid var(--focus);
    outline-offset: 2px;
  }

  .param {
    display: grid;
    gap: var(--space-1);
  }

  .head {
    display: flex;
    align-items: center;
    gap: var(--space-2);
  }

  .head > label:first-child {
    flex: 1;
    min-width: 0;
  }

  .number {
    width: 96px;
    min-height: 40px;
    padding: 0 var(--space-2);
    border-radius: var(--radius-s);
    font-family: var(--font-mono);
    font-size: var(--text-s);
    text-align: right;
  }

  .auto {
    display: inline-flex;
    align-items: center;
    gap: var(--space-1);
    min-height: 40px;
    color: var(--text-muted);
    font-size: var(--text-s);
  }

  .auto input {
    width: 20px;
    height: 20px;
  }

  input[type='range'] {
    width: 100%;
    min-height: 32px;
    margin: 0;
    accent-color: var(--accent);
  }

  input[type='range']:disabled {
    opacity: 0.4;
  }

  select {
    min-height: 40px;
    max-width: 60%;
  }

  textarea,
  .param > input {
    width: 100%;
  }

  textarea {
    resize: vertical;
  }

  textarea.code {
    font-family: var(--font-mono);
    font-size: var(--text-s);
  }

  .tip {
    margin: 0;
    color: var(--text-muted);
    font-size: var(--text-xs);
  }

  .note.small {
    margin: 0;
    font-size: var(--text-xs);
  }

  .switch {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
    min-height: 40px;
    font-weight: 500;
  }

  .switch input {
    appearance: none;
    position: relative;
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

  .reset {
    justify-content: center;
    min-height: 48px;
  }
</style>
