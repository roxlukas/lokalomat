/** Speech (M4) helpers shared by the Workshop and the voice library. */

/** Languages offered for speech; Chatterbox Multilingual speaks all of them. */
export const TTS_LANGUAGES = ['pl', 'en', 'de', 'fr', 'es', 'it', 'pt', 'nl', 'ru'] as const;

/** Expert settings of the Głos mode with their ranges. */
export const TTS_SETTINGS = {
  speed: { min: 0.5, max: 2, step: 0.1, value: 1 },
  exaggeration: { min: 0, max: 2, step: 0.05, value: 0.5 },
  cfgWeight: { min: 0, max: 1, step: 0.05, value: 0.5 },
  temperature: { min: 0.05, max: 2, step: 0.05, value: 0.8 },
} as const;

export type TtsSetting = keyof typeof TTS_SETTINGS;

/** Settings that apply to an engine (Piper: speed; Chatterbox: the rest). */
export function settingsFor(engine: string | undefined): TtsSetting[] {
  return engine === 'piper' ? ['speed'] : engine === 'chatterbox' ? ['exaggeration', 'cfgWeight', 'temperature'] : [];
}
