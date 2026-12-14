// The + tab's Browse list: the ready-made dashboards from the repo's dashboards/registry.json, as
// the host's `dash_browse` command returns them (src-tauri/src/dash_registry.rs). Plain logic,
// tested by tests/browse.test.mjs; AddDashboard.svelte draws it.
import { size } from "../format.ts";
import type { Job } from "../jobs.ts";
import { live } from "../jobs.ts";

export type Have = { id: string; title: string; required: boolean; installed: boolean };
export type Item = {
  id: string;
  name: string;
  version: string;
  author: string;
  description: string;
  size_bytes: number;
  /** The version on this computer, or null when it is not installed. */
  installed: string | null;
  catalogs: Have[];
};

/** The host's list, with anything unexpected left out. */
export function readItems(raw: unknown): Item[] {
  if (!Array.isArray(raw)) return [];
  const text = (v: unknown) => (typeof v === "string" ? v : "");
  return raw
    .filter((r) => r && typeof r.id === "string" && typeof r.name === "string")
    .map((r) => ({
      id: r.id,
      name: r.name,
      version: text(r.version),
      author: text(r.author),
      description: text(r.description),
      size_bytes: typeof r.size_bytes === "number" ? r.size_bytes : 0,
      installed: typeof r.installed === "string" ? r.installed : null,
      catalogs: (Array.isArray(r.catalogs) ? r.catalogs : [])
        .filter((c: Have) => c && typeof c.id === "string")
        .map((c: Have) => ({ id: c.id, title: text(c.title) || c.id, required: !!c.required, installed: !!c.installed })),
    }));
}

export type State = "new" | "update" | "added";

/** Not here yet, here but an older version is, or here and current. */
export function stateOf(i: Item): State {
  if (i.installed === null) return "new";
  return i.version && i.installed !== i.version ? "update" : "added";
}

/** The catalogs Add would download: required ones that are not on this computer. */
export const missing = (i: Item): Have[] => i.catalogs.filter((c) => c.required && !c.installed);

function names(list: string[]): string {
  if (list.length <= 1) return list.join("");
  return `${list.slice(0, -1).join(", ")} and ${list[list.length - 1]}`;
}

/** What Add will bring, said before it is done: "Downloads 23 KB, then Illinois legislation, which is not on this computer yet." */
export function addLine(i: Item): string {
  const dash = i.size_bytes ? `the dashboard (${size(i.size_bytes)})` : "the dashboard";
  const m = missing(i);
  if (!m.length) {
    const needs = i.catalogs.filter((c) => c.required);
    return needs.length ? `Adds ${dash}. ${names(needs.map((c) => c.title))} ${needs.length === 1 ? "is" : "are"} already on this computer.` : `Adds ${dash}. It needs no other data.`;
  }
  return `Adds ${dash}, then downloads ${names(m.map((c) => c.title))}, which ${m.length === 1 ? "is" : "are"} not on this computer yet.`;
}

/** The running job that adds this dashboard, if any. */
export function adding(i: Item, jobs: Job[]): Job | undefined {
  return jobs.find((j) => j.key === `dashboard:${i.id}` && live(j));
}

/** 0 to 100 for the bar: files so far when the job counts them, else null (no bar, just words). */
export function percent(j: Job): number | null {
  const c = j.counts;
  if (j.step === 0 && c?.total) return Math.min(100, Math.floor((c.done / c.total) * 100));
  return null;
}

/** The button's words. */
export function buttonLabel(i: Item, s: State): string {
  return s === "update" ? `Update ${i.name}` : s === "added" ? `Open ${i.name}` : `Add ${i.name}`;
}
