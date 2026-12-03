/**
 * Consent for a tool of the computer with the "Ask" policy (ADR 0051): the chat waits
 * until the user answers the card. Only one question at a time.
 */
import type { RemoteTool } from './mcp';

interface Pending {
  tool: RemoteTool;
  args: string;
  resolve: (allow: boolean) => void;
}

class Consent {
  pending = $state<Pending | null>(null);

  /** Shows the card; resolves with the user's answer (a newer question answers "no"). */
  ask(tool: RemoteTool, args: string): Promise<boolean> {
    this.pending?.resolve(false);
    return new Promise((resolve) => (this.pending = { tool, args, resolve }));
  }

  answer(allow: boolean): void {
    const p = this.pending;
    this.pending = null;
    p?.resolve(allow);
  }
}

export const consent = new Consent();
