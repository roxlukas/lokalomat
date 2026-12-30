// The Library (the old Gallery) in the Search view (ADR 0064): finished
// images, transcripts, speech and music whose prompt or text has the query.
import type { SearchHit } from './registry';
import { t } from './i18n/index.svelte';
import { ipc, type Job } from './ipc';
import { router } from './router.svelte';
import { shortDate } from './search';

/** What a hit hands to the Library when it opens: its query, and the result to show. */
let focus: { query: string; id: number } | null = null;

/** The Library takes it once, when it opens. */
export function takeLibraryFocus(): { query: string; id: number } | null {
  const f = focus;
  focus = null;
  return f;
}

const MAX_TITLE = 90;

/** A line that says which result it is: the prompt, the text, or the file. */
export function jobTitle(job: Pick<Job, 'params' | 'inputs' | 'text'>): string {
  const prompt = job.params['prompt'] ?? job.params['text'];
  const file = job.inputs['file'] ?? job.inputs['path'];
  const raw =
    (typeof prompt === 'string' && prompt.trim()) ||
    job.text.trim() ||
    (typeof file === 'string' && file.split(/[\\/]/).pop()) ||
    '';
  const line = raw.replace(/\s+/g, ' ');
  return line.length > MAX_TITLE ? `${line.slice(0, MAX_TITLE - 1)}…` : line;
}

export async function searchLibrary(query: string): Promise<SearchHit[]> {
  const items = await ipc.listJobs({ kind: null, query, model_id: null, done_only: true, media_only: true, since: null, limit: 50 });
  return items.map((job) => ({
    key: `job:${job.id}`,
    title: jobTitle(job) || t(`workshop.modes.${job.kind}`),
    detail: `${t(`workshop.modes.${job.kind}`)} · ${shortDate(job.created_at)}`,
    open: () => {
      focus = { query, id: job.id };
      router.go('gallery');
    },
  }));
}
