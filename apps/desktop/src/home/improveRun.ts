// "Improve tagging" run by Claude Code in the background (src-tauri improve_run.rs): the shape of
// a run as the `improve` event carries it, and the words the panel (ImproveRun.svelte) shows.
// Kept free of Svelte for `npm test`.

export type Change = {
  identifier: string | null;
  title: string;
  /** A web link to the official record (only http(s) links come through). */
  url: string | null;
  now: boolean;
  proposed: boolean;
  about_topic: boolean;
  reason: string | null;
};

export type Definition = {
  description?: string;
  include_keywords?: string[];
  exclude_keywords?: string[];
  threshold?: number;
};

export type Proposal = {
  definition: Definition;
  current: Definition | null;
  summary: string;
  before: number | null;
  after: number | null;
  bills: number | null;
  precision_before: number | null;
  precision_after: number | null;
  recall_before: number | null;
  recall_after: number | null;
  judged: number | null;
  changes: Change[];
  changed: number;
};

export type RunStatus = "running" | "proposal" | "no_change" | "failed" | "cancelled" | "applied" | "discarded";

export type Run = {
  slug: string;
  state: string;
  label: string;
  job_id: string;
  status: RunStatus;
  lines: { at: number; text: string }[];
  proposal: Proposal | null;
  summary: string | null;
  error: { kind: string; message: string } | null;
  started: number;
  ended: number | null;
  cost_usd: number | null;
  tools_used: string[];
  rev: number;
};

export const runKey = (slug: string, state: string) => `${slug}:${state}`;

/** Of two copies of a run, the one to keep: a newer run, or the same run's later change. */
export function newer(have: Run | undefined, got: Run): boolean {
  return !have || have.started !== got.started || got.rev >= have.rev;
}

export const pct = (v: number | null) => (v === null ? "n/a" : `${Math.round(v * 100)}%`);

const n = (v: number) => v.toLocaleString("en-US");

/** "412 → 388 of 9,120 Illinois bills". */
export function billsLine(p: Proposal, stateName: string): string | null {
  if (p.before === null || p.after === null) return null;
  return `${n(p.before)} → ${n(p.after)}${p.bills !== null ? ` of ${n(p.bills)}` : ""} ${stateName} bills`;
}

/** "Precision 70% → 90%, recall 80% → 85%, on 40 bills Claude judged". */
export function qualityLine(p: Proposal): string {
  const on = p.judged ? `, on ${p.judged} bills Claude judged` : "";
  return `Precision ${pct(p.precision_before)} → ${pct(p.precision_after)}, recall ${pct(p.recall_before)} → ${pct(p.recall_after)}${on}`;
}

const lower = (l: string[] | undefined) => (l ?? []).map((w) => w.toLowerCase());

/** What the proposal adds and drops, compared with the definition in use now. */
export function wordChanges(current: Definition | null, proposed: Definition) {
  const diff = (a: string[], b: string[]) => ({ added: b.filter((w) => !a.includes(w)), removed: a.filter((w) => !b.includes(w)) });
  const inc = diff(lower(current?.include_keywords), lower(proposed.include_keywords));
  const exc = diff(lower(current?.exclude_keywords), lower(proposed.exclude_keywords));
  const threshold = current?.threshold !== undefined && proposed.threshold !== undefined && current.threshold !== proposed.threshold ? { from: current.threshold, to: proposed.threshold } : null;
  return { added: inc.added, removed: inc.removed, excludeAdded: exc.added, excludeRemoved: exc.removed, threshold };
}

/** By Claude's own judgements the proposal is worse: lower precision and recall no higher, or
 *  the other way round. Said above Apply, so a worse definition isn't saved by accident. */
export function worse(p: Proposal): boolean {
  const [pb, pa, rb, ra] = [p.precision_before, p.precision_after, p.recall_before, p.recall_after];
  if (pb === null || pa === null || rb === null || ra === null) return false;
  return (pa < pb && ra <= rb) || (ra < rb && pa <= pb);
}

/** How a changed bill moves: "Now counted, would be left out". */
export function moveText(c: Change): string {
  if (c.now && !c.proposed) return "Counted now, would be left out";
  if (!c.now && c.proposed) return "Missed now, would be counted";
  return "Unchanged";
}

/** "2 min" / "45 s": how long a run has gone. */
export function took(ms: number): string {
  const s = Math.max(0, Math.round(ms / 1000));
  return s < 60 ? `${s} s` : `${Math.round(s / 60)} min`;
}

/** The heading of the panel for each state of a run. */
export function heading(r: Run, stateName: string): string {
  const what = `${r.label} in ${stateName}`;
  switch (r.status) {
    case "running":
      return `Claude Code is improving ${what}`;
    case "proposal":
      return `A better definition for ${what}`;
    case "no_change":
      return `No better definition for ${what}`;
    case "failed":
      return `Improving ${what} didn't finish`;
    case "cancelled":
      return `Stopped improving ${what}`;
    case "applied":
      return `Saved the new definition for ${what}`;
    default:
      return what;
  }
}

/** The line a button elsewhere on the page (a scorecard, its sources) shows once a run started:
 *  the panel itself is in "How your issues are found". */
export const STARTED_ELSEWHERE = "Claude Code is working on it. Follow it under “How your issues are found” at the bottom of this page.";
