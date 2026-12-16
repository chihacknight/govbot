// The shape of one job from the app's job runner (src-tauri jobs.rs, cli-desktop): every long
// command runs as a job, and each change arrives as a `job` event carrying the whole job.
// Agreed in /mnt/ops/reports/audit-tab/cli-desktop/jobs-shape.md (v1 with explorer's changes).

import { leftLine, readable } from "./home/journey.ts";

export type JobState = "queued" | "running" | "done" | "failed" | "cancelled";

export type Job = {
  id: string;
  /** The work's identity: "download:il:current", "tag:il", "audit:il|12|6|7|42|housing",
   *  "chamber:il:lower|housing", "exec_orders:housing". */
  key: string;
  kind: "download" | "remove" | "tag" | "audit" | "chamber_audit" | "exec_orders" | "fec" | "chicago" | string;
  title: string;
  tab: "home" | "explore" | "settings" | "add";
  journey_id: string | null;
  state: JobState;
  steps: string[];
  step: number;
  line: string | null;
  counts: { done: number; total: number | null; unit: string } | null;
  bytes?: { done: number; total: number | null } | null;
  started: number;
  ended: number | null;
  eta_seconds: number | null;
  error: string | null;
  retryable: boolean;
  /** False for work that mustn't stop halfway (removing data): no Cancel. Missing = true. */
  cancellable?: boolean;
};

export const live = (j: Job) => j.state === "queued" || j.state === "running";

/** Newest first, live ones before ended ones. */
export function ordered(jobs: Job[]): Job[] {
  return [...jobs].sort((a, b) => Number(live(b)) - Number(live(a)) || b.started - a.started);
}

/** Whether `next` is an older view of the job than `had`: a jobs list read while events kept
 *  coming (the web view's reconnect) can land after a newer event. A job never goes back to
 *  running once ended, nor to an earlier step, and the app keeps a step's count from going down. */
export function isStale(had: Job | undefined, next: Job): boolean {
  if (!had || had.id !== next.id) return false;
  if (!live(had)) return live(next);
  if (!live(next)) return false;
  if (next.step !== had.step) return next.step < had.step;
  return (next.counts?.done ?? 0) < (had.counts?.done ?? 0);
}

/** The newest job for each key (a retry makes a new job with the same key). */
export function latestByKey(jobs: Job[]): Job[] {
  const by = new Map<string, Job>();
  for (const j of jobs) {
    const had = by.get(j.key);
    if (!had || j.started > had.started) by.set(j.key, j);
  }
  return [...by.values()];
}

/** The header's word for what's going on: "2 running", "1 failed", "" when nothing. */
export function headerLabel(jobs: Job[]): string {
  const latest = latestByKey(jobs);
  const running = latest.filter(live).length;
  const failed = latest.filter((j) => j.state === "failed").length;
  return [running ? `${running} running` : "", failed ? `${failed} failed` : ""].filter(Boolean).join(" · ");
}

/** One job's line in the header list: its step and counts. */
export function jobLine(j: Job, leftSec: number | null = null): string {
  const n = (v: number) => v.toLocaleString("en-US");
  const moving = (d: number, t: number) => n(readable(d, t));
  const step = j.steps[j.step] ?? "";
  const counts = j.counts ? (j.counts.total ? `${moving(j.counts.done, j.counts.total)} of ${n(j.counts.total)} ${j.counts.unit} (${Math.floor((j.counts.done / j.counts.total) * 100)}%)`.trim() : "") : "";
  const mb = j.bytes ? `${(j.bytes.done / 1e6).toFixed(1)}${j.bytes.total ? ` of ${(j.bytes.total / 1e6).toFixed(1)}` : ""} MB` : "";
  if (j.state === "queued") return "Waiting to start";
  if (j.state === "failed") return j.error ?? "Failed";
  if (j.state === "cancelled") return "Cancelled";
  if (j.state === "done") return "Done";
  return [step, counts, mb, leftLine(leftSec)].filter(Boolean).join(" · ");
}

/** Whether to offer Cancel: while it runs, unless the job says it can't be stopped. */
export const canCancel = (j: Job) => live(j) && j.cancellable !== false;
