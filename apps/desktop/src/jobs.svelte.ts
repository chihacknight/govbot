// One store for every job the app runs (see jobs.ts), fed by the `job` events and, on start
// or a window reload, by `jobs_list`. Components read job state from here, never from their
// own flags, so switching tabs loses nothing.

import { invoke } from "./transport.ts";
import { listen, STREAM_OPEN } from "./transport.ts";
import { isStale, type Job } from "./jobs.ts";
import { smoothLeft, type Sample } from "./home/journey.ts";

/** `left`: each running job's smoothed time left in seconds (null until steady). */
export const jobs = $state({ byId: {} as Record<string, Job>, left: {} as Record<string, number | null>, ready: false });

// Events can come many times a second; the screen takes them about 3 times a second (a new
// state or step at once), so counts don't flicker.
const pending = new Map<string, Job>();
let timer: ReturnType<typeof setTimeout> | null = null;
const samples = new Map<string, Sample[]>();
const lastLeft = new Map<string, { left: number; at: number }>();
function take(j: Job) {
  const had = pending.get(j.id) ?? jobs.byId[j.id];
  if (isStale(had, j)) return;
  pending.set(j.id, j);
  const urgent = !had || had.state !== j.state || had.step !== j.step;
  if (urgent) flush();
  else timer ??= setTimeout(flush, 330);
}
function flush() {
  if (timer) clearTimeout(timer);
  timer = null;
  const now = Date.now();
  for (const j of pending.values()) {
    const before = jobs.byId[j.id];
    jobs.byId[j.id] = j;
    // Time left, from the counts over the last ~10 s; a new step or a reset count starts over.
    const c = j.counts;
    if (j.state !== "running" || !c?.total || (before && (before.step !== j.step || (before.counts && c.done < before.counts.done)))) {
      samples.delete(j.id);
      lastLeft.delete(j.id);
      jobs.left[j.id] = null;
      if (j.state !== "running" || !c?.total) continue;
    }
    const list = [...(samples.get(j.id) ?? []), { t: now, done: c.done }].filter((x) => now - x.t <= 15_000);
    samples.set(j.id, list);
    const left = smoothLeft(list, c.total, now, lastLeft.get(j.id) ?? null);
    if (left !== null) lastLeft.set(j.id, { left, at: now });
    jobs.left[j.id] = left;
  }
  pending.clear();
}

let started = false;
/** Start listening (once per window). */
export function startJobs() {
  if (started) return;
  started = true;
  void listen<Job>("job", (e) => take(e.payload));
  // The web view's event stream drops (a phone locks, Safari puts the tab away): on reconnect
  // the running jobs' latest progress, and any that ended meanwhile, are read again.
  void listen(STREAM_OPEN, () => void loadJobs());
  void loadJobs().finally(() => (jobs.ready = true));
}

async function loadJobs() {
  try {
    for (const j of await invoke<Job[]>("jobs_list")) take(j);
  } catch {
    // An app without the job runner yet: the store stays as it is.
  }
}

export const allJobs = () => Object.values(jobs.byId);

// The journey the work now belongs to: one per setup (state, districts, issues), so a job
// for an earlier setup never counts toward this one's steps.
let journeyNow = "";
export function setJourney(id: string) {
  journeyNow = id;
}
export const currentJourney = () => journeyNow;

export function cancelJob(id: string) {
  void invoke("job_cancel", { id }).catch(() => {});
}

// Jobs whose result goes back to whoever asked (an audit) are retried by asking again: the
// feature registers how, by key prefix ("audit:", "chamber:").
const retriers = new Map<string, (job: Job) => void>();
export function onRetry(prefix: string, fn: (job: Job) => void) {
  retriers.set(prefix, fn);
}
export const canRetry = (j: Job) => j.retryable || [...retriers.keys()].some((p) => j.key.startsWith(p));
// A registered retrier goes first: it runs the feature's whole flow (a tag job's retrier also
// re-audits and finishes the page), where the app's own retry re-runs only the job.
export function retryJob(j: Job) {
  for (const [p, fn] of retriers) if (j.key.startsWith(p)) return fn(j);
  if (j.retryable) void invoke("job_retry", { id: j.id }).catch(() => {});
}
