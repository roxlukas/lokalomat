// Starting the media jobs; the list and progress
// live in the shared `jobs` store.
import { studioIpc } from './ipc.studio';
import type { ImageForm, MusicForm, SpeechForm } from './ipc';
import type { SdOptions } from './modeParams';
import { jobs } from './jobs.svelte';

export const studioJobs = {
  async transcribe(
    path: string,
    language: string,
    model?: { modelId: string; variantId: string },
    translate = false,
  ): Promise<void> {
    jobs.upsert(await studioIpc.transcribe(path, language, model, translate));
  },

  async generate(form: ImageForm & { sd?: SdOptions }): Promise<void> {
    jobs.upsert(await studioIpc.generateImage(form));
  },

  async speak(form: SpeechForm): Promise<void> {
    jobs.upsert(await studioIpc.synthesize(form));
  },

  async compose(form: MusicForm): Promise<void> {
    jobs.upsert(await studioIpc.composeMusic(form));
  },
};
