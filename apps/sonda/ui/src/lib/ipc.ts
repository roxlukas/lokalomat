// Calls into the Sonda shell; in a plain browser (`npm run dev:sonda`) a
// sample report stands in after a short fake run.
import { Channel, invoke } from '@tauri-apps/api/core';
import { getVersion } from '@tauri-apps/api/app';
import { openUrl } from '@tauri-apps/plugin-opener';
import { STEPS, type Report, type Step } from './report';
import { SAMPLE_REPORT } from './mock';

export const inTauri: boolean = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;

/** Page the "Pobierz Lubito" button opens. */
export const DOWNLOAD_URL = 'https://aitransformation.pl/lokalomat';

export async function runCheck(onStep: (step: Step) => void): Promise<Report> {
  if (inTauri) {
    const channel = new Channel<Step>();
    channel.onmessage = onStep;
    return invoke<Report>('run_check', { onStep: channel });
  }
  for (const step of STEPS) {
    onStep(step);
    await new Promise((r) => setTimeout(r, 400));
  }
  return structuredClone(SAMPLE_REPORT);
}

export async function appVersion(): Promise<string> {
  return inTauri ? getVersion() : 'dev';
}

export async function openPage(): Promise<void> {
  if (inTauri) await openUrl(DOWNLOAD_URL);
  else window.open(DOWNLOAD_URL, '_blank', 'noopener');
}
