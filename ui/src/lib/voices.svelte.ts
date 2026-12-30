/** Voice library (V6, M4): profiles with reference recordings for cloning. */
import { errorMessage, ipc, type QualityIssue, type SampleQuality, type Voice, type VoiceForm } from './ipc';
import { logToApp } from './errors';
import { encodeWav, toMono } from './media';
import { studioIpc } from './ipc.studio';

class VoicesStore {
  list = $state<Voice[]>([]);
  loaded = $state(false);
  /** Voice picked in the library for the Workshop ("Użyj w Warsztacie"). */
  chosen = $state<number | null>(null);

  async load(): Promise<void> {
    try {
      this.list = await studioIpc.listVoices();
    } catch (e) {
      logToApp('warn', `list_voices failed: ${errorMessage(e)}`);
    } finally {
      this.loaded = true;
    }
  }

  private put(v: Voice): Voice {
    const i = this.list.findIndex((x) => x.id === v.id);
    if (i >= 0) this.list[i] = v;
    else this.list.push(v);
    this.list.sort((a, b) => a.name.localeCompare(b.name) || a.id - b.id);
    return v;
  }

  async create(form: VoiceForm): Promise<Voice> {
    return this.put(await studioIpc.createVoice(form));
  }

  async update(id: number, name: string, language: string): Promise<Voice> {
    return this.put(await studioIpc.updateVoice(id, name, language));
  }

  async trim(id: number, startMs: number, endMs: number): Promise<Voice> {
    return this.put(await studioIpc.trimVoice(id, startMs, endMs));
  }

  async duplicate(id: number, suffix: string): Promise<Voice> {
    return this.put(await studioIpc.duplicateVoice(id, suffix));
  }

  async import(path: string, consentText: string): Promise<Voice> {
    return this.put(await studioIpc.importVoice(path, true, consentText));
  }

  async remove(id: number): Promise<void> {
    await studioIpc.deleteVoice(id);
    this.list = this.list.filter((v) => v.id !== id);
    if (this.chosen === id) this.chosen = null;
  }
}

export const voices = new VoicesStore();

/** Advice keys for a sample, worst problem first (`voices.issues.*`). */
export function qualityAdvice(q: Partial<SampleQuality> | null | undefined): QualityIssue[] {
  const order: QualityIssue[] = ['clipping', 'noisy', 'too_short', 'quiet', 'too_long'];
  const issues = q?.issues ?? [];
  return order.filter((i) => issues.includes(i));
}

/** Records from the microphone until `stop()`; returns a 16-bit mono WAV. */
export class Recorder {
  private stream: MediaStream | null = null;
  private recorder: MediaRecorder | null = null;
  private chunks: Blob[] = [];
  private analyser: AnalyserNode | null = null;
  private ctx: AudioContext | null = null;

  async start(): Promise<void> {
    this.stream = await navigator.mediaDevices.getUserMedia({
      audio: { channelCount: 1, echoCancellation: false, noiseSuppression: false, autoGainControl: false },
    });
    this.ctx = new AudioContext();
    this.analyser = this.ctx.createAnalyser();
    this.analyser.fftSize = 1024;
    this.ctx.createMediaStreamSource(this.stream).connect(this.analyser);
    this.chunks = [];
    this.recorder = new MediaRecorder(this.stream);
    this.recorder.ondataavailable = (e) => {
      if (e.data.size) this.chunks.push(e.data);
    };
    this.recorder.start(250);
  }

  /** Current input level 0–1 (for the meter). */
  level(): number {
    if (!this.analyser) return 0;
    const buf = new Float32Array(this.analyser.fftSize);
    this.analyser.getFloatTimeDomainData(buf);
    let peak = 0;
    for (const v of buf) peak = Math.max(peak, Math.abs(v));
    return peak;
  }

  async stop(): Promise<Uint8Array> {
    const rec = this.recorder;
    if (!rec) throw new Error('not recording');
    const done = new Promise<void>((resolve) => (rec.onstop = () => resolve()));
    rec.stop();
    await done;
    this.stream?.getTracks().forEach((tr) => tr.stop());
    const blob = new Blob(this.chunks, { type: rec.mimeType });
    const decoder = this.ctx ?? new AudioContext();
    const audio = await decoder.decodeAudioData(await blob.arrayBuffer());
    const channels = Array.from({ length: audio.numberOfChannels }, (_, i) => audio.getChannelData(i));
    await this.ctx?.close().catch(() => undefined);
    this.ctx = null;
    this.analyser = null;
    this.recorder = null;
    return encodeWav(toMono(channels), audio.sampleRate);
  }

  cancel(): void {
    try {
      this.recorder?.stop();
    } catch {
      /* already stopped */
    }
    this.stream?.getTracks().forEach((tr) => tr.stop());
    void this.ctx?.close().catch(() => undefined);
    this.recorder = null;
    this.ctx = null;
    this.analyser = null;
  }
}

/** Peaks of an audio file (for the player waveform), decoded in the WebView. */
export async function peaksOf(url: string, n = 400): Promise<number[]> {
  const bytes = await (await fetch(url)).arrayBuffer();
  const ctx = new AudioContext();
  try {
    const audio = await ctx.decodeAudioData(bytes);
    const data = audio.getChannelData(0);
    const out: number[] = [];
    for (let i = 0; i < n; i++) {
      const a = Math.floor((i * data.length) / n);
      const b = Math.max(a + 1, Math.floor(((i + 1) * data.length) / n));
      let peak = 0;
      for (let j = a; j < b; j++) peak = Math.max(peak, Math.abs(data[j]!));
      out.push(peak);
    }
    return out;
  } finally {
    void ctx.close();
  }
}
