import { EVENTS, ipc, onEvent, type McpConsentRequest } from './ipc';
import { studioIpc, STUDIO_EVENTS } from './ipc.studio';

/**
 * Questions "may this program use Lokalomat?" (ADR 0034). The backend asks the
 * first time an MCP client connects with an access key and waits for the answer.
 */
class ConsentStore {
  open = $state<McpConsentRequest[]>([]);

  /** The question on screen (the others wait behind it). */
  get current(): McpConsentRequest | null {
    return this.open[0] ?? null;
  }

  add(request: McpConsentRequest) {
    if (!this.open.some((r) => r.id === request.id)) this.open = [...this.open, request];
  }

  close(id: string) {
    this.open = this.open.filter((r) => r.id !== id);
  }

  async answer(id: string, allow: boolean): Promise<void> {
    this.close(id);
    await studioIpc.answerMcpConsent(id, allow);
  }

  async listen(): Promise<void> {
    await onEvent<McpConsentRequest>(STUDIO_EVENTS.mcpConsent, (r) => this.add(r));
    await onEvent<string>(STUDIO_EVENTS.mcpConsentClosed, (id) => this.close(id));
    // Questions asked before this window was (re)loaded.
    for (const r of await studioIpc.mcpConsentsPending()) this.add(r);
  }
}

export const consent = new ConsentStore();

export async function initConsent(): Promise<void> {
  await consent.listen();
}
