// IPC commands and events of the media modes, MCP, agents and automations.
import { invoke } from '@tauri-apps/api/core';
import {
  call,
  inTauri,
  type AgentView,
  type DecisionForm,
  type ImageForm,
  type Job,
  type McpClient,
  type McpConsentRequest,
  type McpServerConfig,
  type McpServerStatus,
  type McpSetup,
  type McpTestResult,
  type MusicForm,
  type SampleInfo,
  type SampleQuality,
  type SpeechForm,
  type ToolPolicy,
  type Voice,
  type VoiceForm,
} from './ipc';
import type { SdOptions } from './modeParams';
import type { Automation, AutomationRun, InputValue } from './automation';

export const STUDIO_EVENTS = {
  mcpChanged: 'mcp://changed',
  automationRun: 'automations://run',
  agentsChanged: 'agents://changed',
  mcpConsent: 'mcp://consent',
  mcpConsentClosed: 'mcp://consent-closed',
} as const;

export const studioIpc = {
  chatToolDecision: (callId: string, allow: boolean, remember: boolean) =>
    call<boolean>('chat_tool_decision', { callId, allow, remember }),
  mcpList: () => call<McpServerStatus[]>('mcp_list'),
  mcpSave: (config: McpServerConfig) => call<McpServerStatus>('mcp_save', { config }),
  mcpDelete: (id: number) => call<void>('mcp_delete', { id }),
  mcpSetEnabled: (id: number, enabled: boolean) => call<McpServerStatus>('mcp_set_enabled', { id, enabled }),
  mcpSetPolicy: (id: number, tool: string, policy: ToolPolicy) => call<void>('mcp_set_policy', { id, tool, policy }),
  mcpReconnect: (id: number) => call<McpServerStatus>('mcp_reconnect', { id }),
  mcpTest: (config: McpServerConfig) => call<McpTestResult>('mcp_test', { config }),
  mcpImport: (json: string) => call<McpServerStatus[]>('mcp_import', { json }),
  mcpExport: () => call<string>('mcp_export'),
  mcpLog: (id: number, lines: number) => call<string>('mcp_log', { id, lines }),
  transcribe: (path: string, language: string, model?: { modelId: string; variantId: string }, translate = false) =>
    call<Job>('transcribe', { path, language, modelId: model?.modelId ?? null, variantId: model?.variantId ?? null, translate }),
  /** `sd`: Expert engine options (ADR 0052). */
  generateImage: (form: ImageForm & { sd?: SdOptions }) => call<Job>('generate_image', { form }),
  exportTranscript: (id: number, format: 'txt' | 'srt' | 'vtt' | 'json', dest: string) =>
    call<void>('export_transcript', { id, format, dest }),
  exportImage: (id: number, index: number, dest: string) => call<void>('export_image', { id, index, dest }),
  exportJobs: (ids: number[], dest: string) => call<number>('export_jobs', { ids, dest }),
  revealJob: (id: number) => call<void>('reveal_job', { id }),
  synthesize: (form: SpeechForm) => call<Job>('synthesize', { form }),
  composeMusic: (form: MusicForm) => call<Job>('compose_music', { form }),
  exportAudio: (id: number, format: 'wav' | 'mp3', dest: string) => call<void>('export_audio', { id, format, dest }),
  listVoices: () => call<Voice[]>('list_voices'),
  inspectSample: (path: string) => call<SampleInfo>('inspect_sample', { path }),
  /** Raw WAV bytes recorded in the WebView. */
  saveRecording: (wav: Uint8Array) => (inTauri ? invoke<SampleInfo>('save_recording', wav) : call<SampleInfo>('save_recording')),
  sampleQuality: (path: string, startMs: number, endMs: number) =>
    call<SampleQuality>('sample_quality', { path, startMs, endMs }),
  createVoice: (form: VoiceForm) => call<Voice>('create_voice', { form }),
  updateVoice: (id: number, name: string, language: string) => call<Voice>('update_voice', { id, name, language }),
  trimVoice: (id: number, startMs: number, endMs: number) => call<Voice>('trim_voice', { id, startMs, endMs }),
  duplicateVoice: (id: number, copySuffix: string) => call<Voice>('duplicate_voice', { id, copySuffix }),
  deleteVoice: (id: number) => call<boolean>('delete_voice', { id }),
  exportVoice: (id: number, dest: string) => call<void>('export_voice', { id, dest }),
  importVoice: (path: string, consent: boolean, consentText: string) =>
    call<Voice>('import_voice', { path, consent, consentText }),
  imageMetadata: (id: number, index: number) => call<[string, string][]>('image_metadata', { id, index }),
  automationTemplates: () => call<Automation[]>('automation_templates'),
  listAutomations: () => call<Automation[]>('list_automations'),
  saveAutomation: (automation: Automation) => call<Automation>('save_automation', { automation }),
  deleteAutomation: (id: number) => call<boolean>('delete_automation', { id }),
  runAutomation: (automation: Automation, inputs: Record<string, InputValue>) =>
    call<AutomationRun>('run_automation', { automation, inputs }),
  cancelAutomationRun: (id: number) => call<boolean>('cancel_automation_run', { id }),
  listAutomationRuns: (limit = 20) => call<AutomationRun[]>('list_automation_runs', { limit }),
  deleteAutomationRun: (id: number) => call<boolean>('delete_automation_run', { id }),
  listAgents: () => call<AgentView[]>('list_agents'),
  installAgent: (id: string) => call<void>('install_agent', { id }),
  uninstallAgent: (id: string) => call<void>('uninstall_agent', { id }),
  startAgent: (id: string, model: { modelId: string; variantId: string } | null, cwd: string | null) =>
    call<boolean>('start_agent', { id, modelId: model?.modelId ?? null, variantId: model?.variantId ?? null, cwd }),
  mcpConsentsPending: () => call<McpConsentRequest[]>('mcp_consents_pending'),
  answerMcpConsent: (id: string, allow: boolean) => call<void>('answer_mcp_consent', { id, allow }),
  listMcpClients: () => call<McpClient[]>('list_mcp_clients'),
  revokeMcpClient: (keyId: string, name: string) => call<McpClient[]>('revoke_mcp_client', { keyId, name }),
  mcpSetup: (keyId: string) => call<McpSetup>('mcp_setup', { keyId }),
  addToClaudeCode: (keyId: string, transport: 'http' | 'stdio') => call<void>('add_to_claude_code', { keyId, transport }),
};
