/** Engines and chat state (M2), fed by IPC and backend events. */
import { MAX_IMAGES, prepareImage } from './images';
import {
  EVENTS,
  ipc,
  onEvent,
  type ChatDelta,
  type EngineStatus,
  type Message,
  type ModelView,
  type Session,
} from './ipc';
import { readLocal, writeLocal } from './storage';
import { logToApp } from './errors';
import { errorMessage } from './ipc';

const FINISHED = new Set(['done', 'failed', 'cancelled']);

export function isFinished(m: Message): boolean {
  return FINISHED.has(m.status);
}

class EnginesStore {
  list = $state<EngineStatus[]>([]);

  llama = $derived(this.list.find((e) => e.id === 'llama-cpp') ?? null);

  async load(): Promise<void> {
    try {
      this.list = await ipc.getEngines();
    } catch (e) {
      logToApp('warn', `get_engines failed: ${errorMessage(e)}`);
    }
  }

  async listen(): Promise<void> {
    await onEvent<EngineStatus>(EVENTS.enginesChanged, (status) => {
      const i = this.list.findIndex((e) => e.id === status.id);
      if (i >= 0) this.list[i] = status;
      else this.list.push(status);
    });
  }
}

export interface ChatModelChoice {
  modelId: string;
  variantId: string;
}

const MODEL_KEY = 'lokalsi.chat-model';
const WEB_KEY = 'lokalsi.chat-web';
const IMAGE_KEY = 'lokalsi.chat-image';

/** Installed chat models as `{ modelId, variantId, label }`. */
export type ChatModelOption = ChatModelChoice & {
  label: string;
  tools: boolean;
  vision: boolean;
  visionMissing: boolean;
};

export function chatModelOptions(models: ModelView[]): ChatModelOption[] {
  return models
    .filter((m) => m.modality === 'llm')
    .flatMap((m) =>
      m.variants
        .filter((v) => v.state === 'installed')
        .map((v) => ({
          modelId: m.id,
          variantId: v.id,
          label: `${m.name} · ${v.label}`,
          // Only models marked `tools` in the catalog receive MCP tools (ADR 0012).
          tools: m.features.includes('tools'),
          // Sees images once its projector is downloaded (ADR 0054).
          vision: m.features.includes('vision') && !v.projector_missing,
          visionMissing: m.features.includes('vision') && v.projector_missing === true,
        })),
    );
}

/**
 * The model the next message goes to: the user's choice, else the default chat
 * model, else the first installed one (as `resolve_model` in the desktop shell).
 */
export function effectiveChatModel(
  models: ModelView[],
  chosen: ChatModelChoice | null,
): ChatModelOption | null {
  const options = chatModelOptions(models);
  const same = (c: ChatModelChoice) => (o: ChatModelChoice) => o.modelId === c.modelId && o.variantId === c.variantId;
  const picked = chosen ? options.find(same(chosen)) : undefined;
  if (picked) return picked;
  const def = models.find((m) => m.modality === 'llm' && m.default_variant);
  const fallback = def ? options.find(same({ modelId: def.id, variantId: def.default_variant ?? '' })) : undefined;
  return fallback ?? options[0] ?? null;
}

class ChatStore {
  sessions = $state<Session[]>([]);
  query = $state('');
  currentId = $state<number | null>(null);
  messages = $state<Message[]>([]);
  model = $state<ChatModelChoice | null>(readLocal<ChatModelChoice | null>(MODEL_KEY, null));
  /** The globe button: the model may read web pages (`web_fetch`, ADR 0051). Off by default. */
  web = $state(readLocal<boolean>(WEB_KEY, false));
  /** The picture button: the model may make pictures (`image_create`, ADR 0071). Off by default. */
  image = $state(readLocal<boolean>(IMAGE_KEY, false));
  /** This edition makes pictures and an image model is installed: the button shows. */
  imageReady = $state(false);
  /** The document the user opened last in this chat: the model gets its text for edits. */
  focus = $state<number | null>(null);
  /** Images waiting to go with the next message, as `data:` URIs (ADR 0054). */
  attachments = $state<string[]>([]);

  current = $derived(this.sessions.find((s) => s.id === this.currentId) ?? null);
  active = $derived(this.messages.find((m) => m.role === 'assistant' && !isFinished(m)) ?? null);

  setWeb(on: boolean): void {
    this.web = on;
    writeLocal(WEB_KEY, on);
  }

  setImage(on: boolean): void {
    this.image = on;
    writeLocal(IMAGE_KEY, on);
  }

  /** Asks again which tools there are (after the installed models changed). */
  async loadTools(): Promise<void> {
    try {
      this.imageReady = (await ipc.getChatTools()).image;
    } catch {
      this.imageReady = false;
    }
  }

  setModel(choice: ChatModelChoice | null): void {
    this.model = choice;
    writeLocal(MODEL_KEY, choice);
  }

  async loadSessions(): Promise<void> {
    try {
      this.sessions = await ipc.listSessions(this.query || undefined);
    } catch (e) {
      logToApp('warn', `list_sessions failed: ${errorMessage(e)}`);
    }
  }

  async open(id: number): Promise<void> {
    this.currentId = id;
    this.focus = null;
    this.messages = await ipc.getMessages(id);
  }

  startNew(): void {
    this.currentId = null;
    this.focus = null;
    this.messages = [];
  }

  /** Sends `text`; throws command errors (e.g. no model, engine missing) to the caller. */
  /** `model`: the installed choice; a saved choice that is not installed falls back to the default. */
  async send(text: string, model: ChatModelChoice | null = this.model): Promise<void> {
    const tools = { artifacts: true, web: this.web, image: this.image && this.imageReady, focus: this.focus };
    const images = this.attachments;
    const sent = await ipc.chatSend(this.currentId, text, model ?? undefined, tools, images);
    this.attachments = [];
    if (this.currentId !== sent.session.id) {
      this.currentId = sent.session.id;
      this.messages = [];
    }
    this.messages.push(sent.user, sent.assistant);
    void this.loadSessions();
  }

  /** Adds image files to the next message, scaled down; returns how many were left out (over the limit). */
  async attach(files: File[]): Promise<number> {
    const room = Math.max(0, MAX_IMAGES - this.attachments.length);
    const taken = files.slice(0, room);
    const uris = await Promise.all(taken.map((f) => prepareImage(f)));
    this.attachments = [...this.attachments, ...uris].slice(0, MAX_IMAGES);
    return files.length - taken.length;
  }

  detach(index: number): void {
    this.attachments = this.attachments.filter((_, i) => i !== index);
  }

  async cancel(messageId: number): Promise<void> {
    await ipc.chatCancel(messageId);
  }

  async rename(id: number, title: string): Promise<void> {
    await ipc.renameSession(id, title);
    await this.loadSessions();
  }

  async pin(id: number, pinned: boolean): Promise<void> {
    await ipc.pinSession(id, pinned);
    await this.loadSessions();
  }

  async remove(id: number): Promise<void> {
    await ipc.deleteSession(id);
    if (this.currentId === id) this.startNew();
    await this.loadSessions();
  }

  async listen(): Promise<void> {
    await onEvent<ChatDelta>(EVENTS.chatDelta, (d) => {
      const m = this.messages.find((x) => x.id === d.message_id);
      if (!m) return;
      m.content += d.content;
      m.reasoning += d.reasoning;
      if (m.status !== 'running') m.status = 'running';
    });
    await onEvent<Message>(EVENTS.chatUpdated, (update) => {
      const i = this.messages.findIndex((x) => x.id === update.id);
      if (i < 0) return;
      const local = this.messages[i]!;
      // While streaming the database row lags behind the deltas; take its text only when finished.
      this.messages[i] = isFinished(update) ? update : { ...update, content: local.content, reasoning: local.reasoning };
      if (isFinished(update)) void this.loadSessions();
    });
  }
}

export const engines = new EnginesStore();
export const chat = new ChatStore();

export async function initChat(): Promise<void> {
  await Promise.all([engines.listen(), chat.listen()]);
  await Promise.all([engines.load(), chat.loadSessions()]);
}
