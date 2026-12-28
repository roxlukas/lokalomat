/**
 * State the phone's screens share (ADR 0037): whether the computer is in
 * Expert mode, and settings from the Gallery's "Użyj ponownie" waiting for
 * the screen of their mode.
 */
export type ReuseKind = 'image' | 'tts' | 'music';

export interface Reuse {
  kind: ReuseKind;
  /** The job's settings as the computer stored them. */
  params: Record<string, unknown>;
}

import type { RemoteTool } from './mcp';

const PRO_KEY = 'lokalomat.phone.pro';
const TOOLS_KEY = 'lokalomat.phone.computer-tools';
const IMAGES_KEY = 'lokalomat.phone.chat-images';
const SEASONAL_KEY = 'lokalomat.phone.seasonal';

function readPro(): boolean {
  try {
    return localStorage.getItem(PRO_KEY) === '1';
  } catch {
    return false;
  }
}

function readFlag(key: string): boolean {
  try {
    return localStorage.getItem(key) === '1';
  } catch {
    return false;
  }
}

function readSeasonal(): boolean {
  try {
    return localStorage.getItem(SEASONAL_KEY) !== '0';
  } catch {
    return true;
  }
}

class Phone {
  /** The computer is in Expert mode (`/v1/info`): show the same extra settings. */
  expert = $state(false);
  /** The computer runs Pro: the gold mark. Remembered, so the mark does not flash purple while the app waits for the computer. */
  #pro = $state(readPro());
  get pro(): boolean {
    return this.#pro;
  }
  set pro(value: boolean) {
    this.#pro = value;
    try {
      localStorage.setItem(PRO_KEY, value ? '1' : '0');
    } catch {
      /* storage can be blocked: the mark then follows the computer each time */
    }
  }
  /** The computer is the free edition: speech, images, songs and the gallery are not there. */
  free = $state(false);
  /** Goes up each time the computer answers after it did not (or was not asked yet): lists fetched while offline load again. */
  link = $state(0);
  /** Settings to put into a screen; the screen clears it once taken. */
  reuse = $state<Reuse | null>(null);
  /** MCP tools of a Pro computer (ADR 0051); empty with a free one or none paired. */
  tools = $state<RemoteTool[]>([]);
  /** The models may use the computer's tools (the plug button); off until turned on. */
  #toolsOn = $state(readFlag(TOOLS_KEY));
  get toolsOn(): boolean {
    return this.#toolsOn;
  }
  set toolsOn(value: boolean) {
    this.#toolsOn = value;
    try {
      localStorage.setItem(TOOLS_KEY, value ? '1' : '0');
    } catch {
      /* storage can be blocked */
    }
  }

  /** The paired computer makes pictures (ADR 0071): the chat shows the picture button. */
  images = $state(false);
  /** The models may make pictures (the picture button); off until turned on. */
  #imagesOn = $state(readFlag(IMAGES_KEY));
  get imagesOn(): boolean {
    return this.#imagesOn;
  }
  set imagesOn(value: boolean) {
    this.#imagesOn = value;
    try {
      localStorage.setItem(IMAGES_KEY, value ? '1' : '0');
    } catch {
      /* storage can be blocked */
    }
  }

  /** Seasonal decoration on the message box (ADR 0065); on unless switched off. */
  #seasonal = $state(readSeasonal());
  get seasonal(): boolean {
    return this.#seasonal;
  }
  set seasonal(value: boolean) {
    this.#seasonal = value;
    try {
      localStorage.setItem(SEASONAL_KEY, value ? '1' : '0');
    } catch {
      /* storage can be blocked: the choice lasts until the app closes */
    }
  }

  /** Takes the waiting settings when they are for `kind`. */
  take(kind: ReuseKind): Record<string, unknown> | null {
    if (this.reuse?.kind !== kind) return null;
    const { params } = this.reuse;
    this.reuse = null;
    return params;
  }
}

export const phone = new Phone();

/** A number from stored settings, or null. */
export function num(params: Record<string, unknown>, key: string): number | null {
  const v = params[key];
  return typeof v === 'number' && Number.isFinite(v) ? v : null;
}

/** A string from stored settings, or ''. */
export function str(params: Record<string, unknown>, key: string): string {
  const v = params[key];
  return typeof v === 'string' ? v : '';
}

/** A whole number typed in a field (empty or invalid = null), kept within `min`–`max`. */
export function wholeOrNull(value: number | null | undefined, min: number, max: number): number | null {
  if (value === null || value === undefined || !Number.isFinite(value)) return null;
  return Math.min(max, Math.max(min, Math.round(value)));
}
