/**
 * `image_create` on the phone (ADR 0071): the paired computer makes the picture as an
 * ordinary image job (it lands in the Gallery there too), and the phone keeps a smaller
 * copy with the chat. It serves the computer's model and the model on the phone alike.
 */
import { MAX_IMAGES, prepareImage } from '../lib/images';
import { api, isOffline, type FileData, type ImageJob, type JobView, type MobileError, type Turn } from './api';
import { keepImage } from './images';
import { watchJob } from './jobs';
import { pictureStep } from './toolPills';

/** Polls in a row the computer may miss before the tool gives up. */
const MAX_MISSED = 5;

export interface ImageDeps {
  start: (req: ImageJob) => Promise<JobView>;
  job: (id: number) => Promise<JobView>;
  cancel: (id: number) => Promise<unknown>;
  file: (id: number, index: number) => Promise<FileData>;
  keep: (file: FileData) => Promise<string>;
}

const DEPS: ImageDeps = {
  start: api.startImage,
  job: api.job,
  cancel: api.cancelJob,
  file: api.galleryFile,
  // A JPEG: a full PNG of every picture would soon fill the phone.
  keep: async (f) => {
    const bytes = Uint8Array.from(atob(f.data), (c) => c.charCodeAt(0));
    return keepImage(await prepareImage(new Blob([bytes], { type: f.content_type }), 'image/jpeg'));
  },
};

/**
 * Makes one picture; resolves with what the turn stores. Rejects with an error whose
 * `message` the model may read. Aborting `signal` cancels the job on the computer.
 */
export async function makeImage(
  prompt: string,
  aspect: string,
  signal: AbortSignal,
  onStep: (status: string, progress: number | null) => void,
  deps: ImageDeps = DEPS,
): Promise<string> {
  const stopped = { code: 'stopped', message: 'the user stopped the answer' } satisfies MobileError;
  if (signal.aborted) throw stopped;
  const started = await deps.start({ prompt, aspect, model: null });
  const job = await new Promise<JobView>((resolve, reject) => {
    let missed = 0;
    const abort = () => {
      watch.stop();
      void deps.cancel(started.job_id).catch(() => undefined);
      reject(stopped);
    };
    const watch = watchJob(
      started.job_id,
      (j) => {
        if (j.status === 'done') end(() => resolve(j));
        else if (j.status === 'failed' || j.status === 'cancelled')
          end(() => reject({ code: j.error ?? j.status, message: `the picture could not be made (${j.error ?? j.status})` } satisfies MobileError));
        else onStep(j.status, j.progress);
      },
      (e) => end(() => reject(e)),
      async (id) => {
        try {
          const j = await deps.job(id);
          missed = 0;
          return j;
        } catch (e) {
          // `watchJob` waits for an offline computer for good; the model must not.
          if (isOffline(e) && ++missed >= MAX_MISSED) throw { code: 'computer_away', message: 'the computer cannot be reached' } satisfies MobileError;
          throw e;
        }
      },
    );
    const end = (finish: () => void) => {
      signal.removeEventListener('abort', abort);
      finish();
    };
    if (signal.aborted) abort();
    else signal.addEventListener('abort', abort, { once: true });
  });
  return deps.keep(await deps.file(job.job_id, job.files[0]?.index ?? 0));
}

/**
 * The picture maker of one answer (`ToolContext.makeImage`): `turn` gives the answer's
 * bubble, or undefined once another chat is open (the picture then stays in the Gallery).
 */
export function pictureMaker(turn: () => Turn | undefined, signal: AbortSignal, onKept: () => void, deps: ImageDeps = DEPS) {
  return async (prompt: string, aspect: string): Promise<void> => {
    if ((turn()?.images?.length ?? 0) >= MAX_IMAGES) throw new Error('no more pictures in this answer');
    const image = await makeImage(
      prompt,
      aspect,
      signal,
      (status, progress) => {
        const bubble = turn();
        if (bubble) pictureStep(bubble, status, progress);
      },
      deps,
    );
    const bubble = turn();
    if (!bubble) return;
    bubble.images = [...new Set([...(bubble.images ?? []), image])];
    onKept();
  };
}
