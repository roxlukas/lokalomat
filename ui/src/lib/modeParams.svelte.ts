// State shared by the media panels and their Inspector sections (ADR 0036).
// The panel keeps what defines a job (prompt, voice, model, aspect…), the
// Inspector the parameters of the model; both read and write these objects.
import { readLocal, writeLocal } from './storage';
import type { SdOptions } from './modeParams';
import { TTS_SETTINGS, type TtsSetting } from './tts';

class ImageParams {
  /** Expert: what the image should avoid. */
  negative = $state('');
  /** Null = Auto (the model's own). */
  steps = $state<number | null>(null);
  cfgScale = $state<number | null>(null);
  /** Long side in px; null = Auto (the size the model was trained at). */
  size = $state<number | null>(null);
  /** Null = a random seed each time; a number = the same image every time. */
  seed = $state<number | null>(null);
  /** Expert engine options (ADR 0052); remembered between runs. */
  sd = $state<SdOptions>(readLocal<SdOptions>('lokalsi.image-sd', {}));
  /** Model the next job uses; set by the panel (decides which options apply). */
  modelId = $state<string | undefined>(undefined);

  constructor() {
    $effect.root(() => {
      $effect(() => writeLocal('lokalsi.image-sd', $state.snapshot(this.sd)));
    });
  }
}

class TtsParams {
  /** Language of the text when no voice is chosen. */
  language = $state<string>(readLocal<string>('lokalsi.tts-language', 'pl'));
  values = $state<Record<TtsSetting, number>>({
    speed: TTS_SETTINGS.speed.value,
    exaggeration: TTS_SETTINGS.exaggeration.value,
    cfgWeight: TTS_SETTINGS.cfgWeight.value,
    temperature: TTS_SETTINGS.temperature.value,
  });
  /** Engine of the model the next job uses; set by the panel (decides which knobs apply). */
  engine = $state<string | undefined>(undefined);
  /** A voice is chosen: the language comes from its sample. */
  voiceChosen = $state(false);

  constructor() {
    $effect.root(() => {
      $effect(() => writeLocal('lokalsi.tts-language', this.language));
    });
  }
}

class SttParams {
  /** Expert: translate the speech to English. */
  translate = $state(false);
  /** Model the next job uses; set by the panel (not every model can translate). */
  modelId = $state<string | undefined>(undefined);
}

class MusicParams {
  language = $state<string>(readLocal<string>('lokalsi.music-language', 'pl'));
  /** Expert: null = a random seed. */
  seed = $state<number | null>(null);

  constructor() {
    $effect.root(() => {
      $effect(() => writeLocal('lokalsi.music-language', this.language));
    });
  }
}

export const modeParams = {
  image: new ImageParams(),
  tts: new TtsParams(),
  stt: new SttParams(),
  music: new MusicParams(),
};
