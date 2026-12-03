/**
 * MCP tools of the paired computer on the phone (ADR 0051): a Pro computer lists them at
 * `GET /v1/tools` and runs them at `POST /v1/tools/call`; a free one has neither (no tools).
 * Tools with the "Ask" policy wait for the user's consent on the phone.
 */
import { invoke } from '@tauri-apps/api/core';
import { inApp } from './api';

export interface RemoteTool {
  /** `<server slug>__<tool>`. */
  name: string;
  description: string;
  parameters: unknown;
  ask: boolean;
  remote: boolean;
  server: string;
}

/** The most MCP tools a model on the phone is offered: their descriptions take context. */
export const MAX_MCP_TOOLS = 8;
/** The most characters of a tool's answer the model gets back. */
export const MAX_RESULT_CHARS = 8_000;
/** How long the list is kept before asking the computer again. */
const FRESH_MS = 60_000;

let cache: { at: number; tools: RemoteTool[] } | null = null;

/** The computer's MCP tools (at most {@link MAX_MCP_TOOLS}); none when it has none or is away. */
export async function computerTools(): Promise<RemoteTool[]> {
  if (!inApp) return [];
  if (cache && Date.now() - cache.at < FRESH_MS) return cache.tools;
  try {
    const tools = (await invoke<RemoteTool[]>('mcp_tools')).slice(0, MAX_MCP_TOOLS);
    cache = { at: Date.now(), tools };
    return tools;
  } catch {
    return [];
  }
}

/** Another computer was chosen or forgotten: ask again next time. */
export function forgetComputerTools(): void {
  cache = null;
}

function schema(t: RemoteTool): object {
  const p = t.parameters;
  return p && typeof p === 'object' && Object.keys(p).length ? p : { type: 'object', properties: {} };
}

/** OpenAI `tools` for the computer's model. */
export function mcpOpenAi(tools: RemoteTool[]): object[] {
  return tools.map((t) => ({ type: 'function', function: { name: t.name, description: t.description, parameters: schema(t) } }));
}

/** The JSON descriptions the plugin hands to LiteRT-LM (the model on the phone). */
export function mcpSpecs(tools: RemoteTool[]): string[] {
  return tools.map((t) => JSON.stringify({ name: t.name, description: t.description, parameters: schema(t) }));
}

type Result = Record<string, unknown>;

/**
 * Runs `name` on the computer when it is one of `tools`; asks `consent` first for a tool
 * with `ask`. Never throws: a refusal or a failure is an `error` for the model.
 */
export async function callComputerTool(
  tools: RemoteTool[],
  name: string,
  args: string,
  consent: (tool: RemoteTool, args: string) => Promise<boolean>,
  call: (name: string, args: unknown) => Promise<{ text: string; is_error: boolean }> = (n, a) =>
    invoke('mcp_call', { name: n, arguments: a }),
): Promise<Result> {
  const tool = tools.find((t) => t.name === name);
  if (!tool) return { error: `no tool named ${name}` };
  let parsed: unknown;
  try {
    parsed = JSON.parse(args || '{}');
  } catch {
    return { error: 'arguments must be a JSON object' };
  }
  if (tool.ask && !(await consent(tool, args))) return { error: 'the user did not allow this tool' };
  try {
    const r = await call(name, parsed);
    const text = r.text.length > MAX_RESULT_CHARS ? `${r.text.slice(0, MAX_RESULT_CHARS)}\n…` : r.text;
    return r.is_error ? { error: text } : { result: text };
  } catch (e) {
    const err = e as { message?: string; code?: string };
    return { error: err?.message ?? String(e), code: err?.code };
  }
}
