// The state of Home's journey, as steps: what's done, what's running (with real counts, a
// percent when known, time so far and a rough time left), what's next, and what failed (with
// Retry). Each step is worked out from the app's jobs (jobs.ts); JourneyPanel.svelte shows them.

import { plainFailure } from "../failure.ts";
import { latestByKey, live, type Job } from "../jobs.ts";

export type StepState = "done" | "current" | "next" | "failed" | "skipped";

export type Step = {
  id: string;
  /** "Download Illinois's session and officials" */
  label: string;
  state: StepState;
  /** What it's doing right now, in plain words: "Counting every roll call". */
  doing?: string;
  done?: number;
  total?: number;
  /** What `done` and `total` count: "bills", "parts", "chambers". */
  unit?: string;
  /** Of the whole step, when it has parts: "2 of 4 chambers". */
  part?: string;
  startedAt?: number;
  /** When the counts last started from 0 (a new part), for the rate. */
  countFrom?: number;
  finishedAt?: number;
  error?: string;
  /** The tool's own words for it, for a "Details" fold; `error` is the plain sentence. */
  detail?: string;
  /** A short note once done or skipped: "already on this computer". */
  note?: string;
  /** The store's smoothed time left, when it's steady. */
  leftSec?: number | null;
  /** "120.4 MB downloaded", for a download. */
  mb?: string;
  /** The job behind a failed step, for Retry. */
  job?: Job;
};

/** One step of a journey: which jobs are it (by key), and how many parts it has when it's
 *  several jobs ("4 chambers"). `done` when the work was already there before this run. */
export type StepDef = {
  id: string;
  /** "Finding bills on your issues" (before and during). */
  label: string;
  /** "Downloaded Illinois", once done; else `label`. */
  doneLabel?: string;
  /** What it's doing while it runs, when the job's own step name isn't the best words; a
   *  function picks words by the job's key (a step made of a download and a tag). */
  doing?: string | ((key: string) => string | undefined);
  match: (key: string) => boolean;
  /** Only jobs of this journey (one setup) count; a job with no journey (a download from
   *  Settings) still does. */
  journey?: string;
  parts?: number;
  partUnit?: string;
  /** The feature knows every part is there, some kept from last time with no job this run
   *  (chambers whose ranks were reused): done once nothing runs or failed. */
  complete?: boolean;
  already?: string;
  skip?: string;
};

/** A step's state from its jobs: the newest job per key decides. */
export function stepFromJobs(def: StepDef, all: Job[], left: Record<string, number | null> = {}): Step {
  const base: Step = { id: def.id, label: def.label, state: "next" };
  if (def.skip) return { ...base, state: "skipped", note: def.skip };
  const mine = latestByKey(all.filter((j) => def.match(j.key) && !(def.journey && j.journey_id && j.journey_id !== def.journey)));
  const parts = def.parts ?? 1;
  const ended = mine.filter((j) => j.state === "done").length;
  const part = parts > 1 ? `${ended} of ${parts} ${def.partUnit ?? "parts"}` : undefined;
  const failed = mine.find((j) => j.state === "failed");
  if (failed) return { ...base, state: "failed", error: plainFailure(def.label), detail: failed.error ?? undefined, job: failed, part, startedAt: failed.started, finishedAt: failed.ended ?? undefined };
  const running = mine.filter(live).sort((a, b) => a.started - b.started)[0];
  if (running) {
    const c = running.counts;
    const mb = running.bytes;
    return {
      ...base,
      state: "current",
      doing: running.state === "queued" ? "Waiting for the work before it" : ((typeof def.doing === "function" ? def.doing(running.key) : def.doing) ?? running.steps[running.step] ?? running.title),
      // Counts only out of a known total: a count with nothing to compare it to tells nobody
      // where things stand (and a CLI's raw line count isn't bills).
      ...(c && c.total ? { done: c.done, total: c.total, unit: c.unit, leftSec: left[running.id] ?? null } : {}),
      ...(mb ? { mb: `${(mb.done / 1e6).toFixed(1)}${mb.total ? ` of ${(mb.total / 1e6).toFixed(1)}` : ""} MB downloaded` } : {}),
      part,
      startedAt: Math.min(...mine.map((j) => j.started)),
      countFrom: running.started,
    };
  }
  const doneBase = { ...base, label: def.doneLabel ?? def.label };
  if (mine.length && (ended >= parts || def.complete)) return { ...doneBase, state: "done", part: undefined, finishedAt: Math.max(...mine.map((j) => j.ended ?? 0)) };
  if (mine.some((j) => j.state === "cancelled")) return { ...base, state: "failed", error: plainFailure(def.label, true), job: mine.find((j) => j.state === "cancelled"), part };
  if (!mine.length && def.already) return { ...doneBase, state: "done", note: def.already };
  return { ...base, part, state: mine.length ? "current" : "next", doing: mine.length ? "Waiting for the next part" : undefined };
}

/** What can be done meanwhile: once the cards' own steps are done and later ones still run. */
export function meanwhileLine(steps: Step[], readyAfter: string, ready: string): string {
  const i = steps.findIndex((s) => s.id === readyAfter);
  if (i < 0 || steps.slice(0, i + 1).some((s) => s.state !== "done" && s.state !== "skipped")) return "";
  const later = steps.slice(i + 1).filter((s) => s.state === "current" || s.state === "next");
  return later.length ? `${ready} ${later.map((s) => s.label).join(" and ")} ${later.length > 1 ? "keep" : "keeps"} going.` : "";
}

export type Progress = { doing: string; done: number; total?: number; unit: string };

const num = (s: string) => Number(s.replace(/,/g, ""));

/** One progress line from the govbot CLI, in plain words; null for any other line.
 *  Formats: git's "Receiving objects: 120/456 (26%)", tag's "Read 1200 lines" /
 *  "Processed 1200 entries", and audit's "Reading bills on your issues: 120/1703 (7%)" /
 *  "Counting roll calls: 4000/12780 bills (31%)". */
export function parseProgress(line: string): Progress | null {
  const t = line.replace(/\r/g, "").trim();
  let m = /^Receiving objects:\s*(\d+)\/(\d+)/.exec(t);
  if (m) return { doing: "Downloading", done: num(m[1]), total: num(m[2]), unit: "files" };
  m = /^Resolving deltas:\s*(\d+)\/(\d+)/.exec(t);
  if (m) return { doing: "Unpacking the download", done: num(m[1]), total: num(m[2]), unit: "parts" };
  m = /^Finding bills on your issues:\s*(\d+)\/(\d+)/.exec(t);
  if (m) return { doing: "Finding bills on your issues", done: num(m[1]), total: num(m[2]), unit: "bills" };
  m = /^Reading bills on your issues:\s*(\d+)\/(\d+)/.exec(t);
  if (m) return { doing: "Reading the bills on your issues", done: num(m[1]), total: num(m[2]), unit: "bills" };
  m = /^Counting roll calls:\s*(\d+)\/(\d+)/.exec(t);
  if (m) return { doing: "Counting every roll call, bill by bill", done: num(m[1]), total: num(m[2]), unit: "bills" };
  if (/^Embedding files not found/.test(t)) return { doing: "Downloading the matching model (about 90 MB, once)", done: 0, unit: "MB" };
  return null;
}

/** Seconds as people say them: "8 s", "1 min 10 s", "12 min", "1 h 5 min". */
export function duration(sec: number): string {
  const s = Math.max(0, Math.round(sec));
  if (s < 60) return `${s} s`;
  const m = Math.floor(s / 60);
  if (m < 10) return s % 60 ? `${m} min ${s % 60} s` : `${m} min`;
  if (m < 60) return `${m} min`;
  return `${Math.floor(m / 60)} h${m % 60 ? ` ${m % 60} min` : ""}`;
}

/** A rough time left once there's a rate: at least 5 s of counting and 2% done; else null. */
export function secondsLeft(done: number, total: number | undefined, from: number | undefined, now: number): number | null {
  if (!total || !from || done <= 0 || done >= total) return null;
  const spent = (now - from) / 1000;
  if (spent < 5 || done / total < 0.02) return null;
  return (spent / done) * (total - done);
}

/** "about 2 min left", "under a minute left"; "" when there's no rate yet. */
export function leftLine(sec: number | null): string {
  if (sec === null) return "";
  if (sec < 60) return "under a minute left";
  return `about ${duration(Math.ceil(sec / 60) * 60)} left`;
}

/** The current step's line of facts: counts, percent, time so far, time left. */
export function facts(s: Step, now: number): { counts: string; percent: number | null; elapsed: string; left: string; mb: string } {
  const n = (v: number) => v.toLocaleString("en-US");
  const percent = s.total && s.done !== undefined ? Math.min(100, Math.floor((s.done / s.total) * 100)) : null;
  const counts = s.done === undefined ? "" : s.total ? `${n(readable(s.done, s.total))} of ${n(s.total)} ${s.unit ?? ""}`.trim() : `${n(s.done)} ${s.unit ?? ""}`.trim();
  const elapsed = s.startedAt ? duration((now - s.startedAt) / 1000) : "";
  const left = leftLine(s.leftSec !== undefined ? s.leftSec : secondsLeft(s.done ?? 0, s.total, s.countFrom ?? s.startedAt, now));
  return { counts, percent, elapsed, left, mb: s.mb ?? "" };
}

/** The step being worked on, the first failed one, or null when everything is done. */
export function currentStep(steps: Step[]): Step | null {
  return steps.find((s) => s.state === "failed") ?? steps.find((s) => s.state === "current") ?? null;
}

/** "Step 3 of 6" for the panel heading. */
export function position(steps: Step[], s: Step): string {
  const shown = steps.filter((x) => x.state !== "skipped");
  return `Step ${shown.indexOf(s) + 1} of ${shown.length}`;
}

/** A count while it moves, rounded so digits don't flicker: 12,400 not 12,437. Exact once done. */
export function readable(done: number, total?: number): number {
  if (!total || done >= total) return done;
  const step = total >= 100_000 ? 1000 : total >= 10_000 ? 100 : total >= 1000 ? 10 : 1;
  return Math.floor(done / step) * step;
}

export type Sample = { t: number; done: number };

/** Time left from the rate over the last ~10 s, smoothed into the previous estimate (which
 *  has counted down meanwhile), so it settles rather than jumps. Null until there are 10 s of
 *  samples. `prev`: the last estimate and when it was made. */
export function smoothLeft(samples: Sample[], total: number, now: number, prev: { left: number; at: number } | null): number | null {
  const recent = samples.filter((s) => now - s.t <= 10_000);
  const first = recent[0];
  const last = recent[recent.length - 1];
  if (!first || !last || last.t - first.t < 8_000 || last.done >= total) return null;
  const rate = (last.done - first.done) / ((last.t - first.t) / 1000);
  if (rate <= 0) return prev ? Math.max(0, prev.left - (now - prev.at) / 1000) : null;
  const est = (total - last.done) / rate;
  if (!prev) return est;
  const counted = Math.max(0, prev.left - (now - prev.at) / 1000);
  return counted * 0.8 + est * 0.2;
}
