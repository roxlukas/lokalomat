/** Automations as node graphs (ADR 0057): templates, saved graphs and runs with live updates. */
import { errorMessage, onEvent } from './ipc';
import { logToApp } from './errors';
import { studioIpc, STUDIO_EVENTS } from './ipc.studio';
import type { Automation, AutomationRun, InputValue } from './automation';

const FINISHED = new Set(['done', 'failed', 'cancelled']);

export function runFinished(run: AutomationRun): boolean {
  return FINISHED.has(run.status);
}

/** What the list asks the editor to open: a template, a saved automation or a new one. */
export type OpenRequest = { kind: 'template' | 'saved'; automation: Automation } | { kind: 'new' };

class AutomationsStore {
  templates = $state<Automation[]>([]);
  saved = $state<Automation[]>([]);
  runs = $state<AutomationRun[]>([]);
  loaded = $state(false);
  /** The list lives in the sidebar (ADR 0062): it asks, the editor opens. */
  request = $state<OpenRequest | null>(null);
  /** What the editor has open, so the list can mark it. */
  current = $state<{ id: number | null; template: string | null } | null>(null);
  private listening = false;

  async load(): Promise<void> {
    try {
      const [templates, saved, runs] = await Promise.all([
        studioIpc.automationTemplates(),
        studioIpc.listAutomations(),
        studioIpc.listAutomationRuns(20),
      ]);
      this.templates = templates;
      this.saved = saved;
      this.runs = runs.reverse();
    } catch (e) {
      logToApp('warn', `automations load failed: ${errorMessage(e)}`);
    } finally {
      this.loaded = true;
    }
    if (!this.listening) {
      this.listening = true;
      void onEvent<AutomationRun>(STUDIO_EVENTS.automationRun, (run) => this.put(run));
    }
  }

  /** Reloads the templates (prompts follow the UI language). */
  async reloadTemplates(): Promise<void> {
    this.templates = await studioIpc.automationTemplates();
  }

  private put(run: AutomationRun) {
    const i = this.runs.findIndex((r) => r.id === run.id);
    if (i >= 0) this.runs[i] = run;
    else this.runs.push(run);
  }

  run(id: number): AutomationRun | undefined {
    return this.runs.find((r) => r.id === id);
  }

  get active(): AutomationRun[] {
    return this.runs.filter((r) => !runFinished(r));
  }

  async start(automation: Automation, inputs: Record<string, InputValue>): Promise<AutomationRun> {
    const run = await studioIpc.runAutomation(automation, inputs);
    this.put(run);
    return run;
  }

  async cancel(id: number): Promise<void> {
    await studioIpc.cancelAutomationRun(id);
  }

  async removeRun(id: number): Promise<void> {
    await studioIpc.deleteAutomationRun(id);
    this.runs = this.runs.filter((r) => r.id !== id);
  }

  async save(a: Automation): Promise<Automation> {
    const saved = await studioIpc.saveAutomation(a);
    const i = this.saved.findIndex((x) => x.id === saved.id);
    if (i >= 0) this.saved[i] = saved;
    else this.saved.unshift(saved);
    return saved;
  }

  async remove(id: number): Promise<void> {
    await studioIpc.deleteAutomation(id);
    this.saved = this.saved.filter((p) => p.id !== id);
  }
}

export const automations = new AutomationsStore();
