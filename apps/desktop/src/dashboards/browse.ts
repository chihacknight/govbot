// The + tab's Browse list: the ready-made dashboards from the repo's dashboards/registry.json, as
// the host's `dash_browse` command returns them (src-tauri/src/dash_registry.rs). Plain logic,
// tested by tests/browse.test.mjs; AddDashboard.svelte draws it.
import { size } from "../format.ts";
import type { Job } from "../jobs.ts";
import { live } from "../jobs.ts";

export type Have = { id: string; title: string; required: boolean; installed: boolean; live: boolean; large: boolean; repos: string[] };
export type Item = {
  id: string;
  name: string;
  version: string;
  author: string;
  description: string;
  size_bytes: number;
  /** The version in the folder on this computer, or null when there is none. */
  installed: string | null;
  /** Who made that folder: nothing there, Govbot (untouched), Govbot (then edited), or not Govbot. */
  source: "none" | "registry" | "changed" | "yours";
  /** An untouched older copy: Update replaces it. */
  update: boolean;
  /** What it reads of the person: "location" (state and districts), "issues". */
  listens: string[];
  /** Govbot does not show this dashboard the person's districts and issues on this computer yet. */
  withheld: boolean;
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
      source: ["registry", "changed", "yours"].includes(r.source) ? r.source : "none",
      update: r.update === true,
      listens: (Array.isArray(r.listens) ? r.listens : []).filter((l: unknown) => l === "location" || l === "issues"),
      withheld: r.withheld === true,
      catalogs: (Array.isArray(r.catalogs) ? r.catalogs : [])
        .filter((c: Have) => c && typeof c.id === "string")
        .map((c: Have) => ({ id: c.id, title: text(c.title) || c.id, required: !!c.required, installed: !!c.installed, live: !!c.live, large: !!c.large, repos: (Array.isArray(c.repos) ? c.repos : []).filter((r: unknown) => typeof r === "string") })),
    }));
}

export type State = "new" | "update" | "added" | "yours" | "changed";

/** What the card offers: Add, Update (an untouched older copy), Open (current), or nothing when the
 *  folder is the person's (not added by Govbot) or was edited after Govbot added it. */
export function stateOf(i: Item): State {
  if (i.source === "yours") return "yours";
  if (i.source === "changed") return "changed";
  if (i.source === "none" || i.installed === null) return "new";
  return i.update ? "update" : "added";
}

/** The catalogs Add would bring: required ones that are not on this computer. */
export const missing = (i: Item): Have[] => i.catalogs.filter((c) => c.required && !c.installed);

/** Who gathered a catalog's data, by what the catalog is (the same names Settings credits). */
export function creditName(c: Have): string | null {
  if (c.id.startsWith("legislation-")) return "Open States";
  return ({ "chi-council": "DataMade", "federal-executive-orders": "the Federal Register", "fec-donors": "FEC.gov" } as Record<string, string>)[c.id] ?? null;
}

function names(list: string[]): string {
  if (list.length <= 1) return list.join("");
  return `${list.slice(0, -1).join(", ")} and ${list[list.length - 1]}`;
}

/** What Add will bring, said before it is done: "Adds the dashboard (23 KB), then downloads Illinois
 *  legislation (about 85 MB), which is not on this computer yet." A live catalog is turned on, not
 *  downloaded. `mb` is what GitHub says each missing git catalog weighs, by catalog id (unknown: no number). */
export function addLine(i: Item, mb: Record<string, number | null> = {}): string {
  const dash = i.size_bytes ? `the dashboard (${size(i.size_bytes)})` : "the dashboard";
  const m = missing(i);
  if (!m.length) {
    const needs = i.catalogs.filter((c) => c.required);
    return needs.length ? `Adds ${dash}. ${names(needs.map((c) => c.title))} ${needs.length === 1 ? "is" : "are"} already on this computer.` : `Adds ${dash}. It needs no other data.`;
  }
  const get = m.filter((c) => !c.live);
  const big = get.some((c) => c.large && !mb[c.id]); // a size is better than "can be large"
  const on = m.filter((c) => c.live);
  const parts = [get.length ? `downloads ${names(get.map((c) => (mb[c.id] ? `${c.title} (about ${mb[c.id]} MB)` : c.title)))}` : "", on.length ? `turns on ${names(on.map((c) => c.title))}` : ""].filter(Boolean);
  return `Adds ${dash}, then ${parts.join(" and ")}, which ${m.length === 1 ? "is" : "are"} not on this computer yet.${big ? " Data like this can be a large download." : ""}`;
}

/** The question asked before a download Add would start: which catalog, how big, and that the
 *  dashboard can read only what it lists. Empty when Add would download nothing (a live catalog is only
 *  turned on). */
const titled = (c: Have) => (creditName(c) ? `${c.title}, from ${creditName(c)}` : c.title);

export function confirmLine(i: Item, mb: Record<string, number | null> = {}): string {
  const get = missing(i).filter((c) => !c.live);
  if (!get.length) return "";
  const what = names(get.map((c) => (mb[c.id] ? `${titled(c)} (about ${mb[c.id]} MB)` : `${titled(c)} (size not known, can be large)`)));
  // Everything it can read, from its full list: an optional catalog is read too, if the person has it.
  const reads = names(i.catalogs.map((c) => (c.required || c.installed ? c.title : `${c.title} if you have it`)));
  return `${i.name} needs ${what}, which ${get.length === 1 ? "is" : "are"} not on this computer yet. Adding it downloads that data now and keeps it on this computer. The dashboard can read only ${reads}.`;
}

/** What the dashboard can see of the person, said on the card. It can always tell which data
 *  catalogs are on this computer; it never gets an address or a way to send anything out. */
export function seesLine(i: Item): string {
  const always = "It can also tell which data catalogs are on this computer.";
  const what = [i.listens.includes("location") ? "the state and districts you chose in For You" : "", i.listens.includes("issues") ? "the issues you picked" : ""].filter(Boolean);
  if (!what.length) return `It is not shown your districts or issues. ${always}`;
  if (i.withheld) return `It asks for ${names(what)}, but on this computer Govbot does not show them to a dashboard it did not make yet. ${always}`;
  return `It can see ${names(what)}. ${always} It never gets your address or a way to send anything out.`;
}

/** Why a card has no button. */
export function whyNot(s: State): string {
  if (s === "yours") return "A dashboard with this name is already in your dashboards folder, and Govbot did not add it, so Govbot will not replace it. Rename or move that folder to add this one.";
  if (s === "changed") return "You changed this dashboard after Govbot added it, so Govbot will not replace it. Move your copy out of the dashboards folder to add the original again.";
  return "";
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
