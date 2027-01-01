// Settings' "Saved data catalogs": the registry (catalogs/data.json) with what of each catalog is
// on this computer, from the `catalogs_list` command (src-tauri/src/catalogs.rs). Plain logic,
// tested by tests/catalogs.test.mjs; SavedCatalogs.svelte draws it.
import type { CreditKind } from "../credits/credits.ts";
import type { Job } from "../jobs.ts";
import { size, when } from "../format.ts";

/** A dashboard that reads it; `required` when it shows "Needs: ..." without it. */
export type UsedBy = { id: string; name: string; required?: boolean };
export type Status = {
  installed: boolean;
  supported: boolean;
  size_bytes: number | null;
  /** Unix seconds: when the copy here last changed. */
  updated: number | null;
  fetched_at: string | null;
  stale: boolean;
  holds: string | null;
  has_key: boolean | null;
  part?: string;
  used_by: UsedBy[];
};
export type Catalog = {
  id: string;
  title: string;
  description: string;
  kind: "git" | "zip" | "live";
  types: string[];
  repos?: string[];
  needs_key?: string;
  ttl_hours?: number;
  url?: string;
  publisher?: string;
  landing_page?: string;
  license?: string;
  status: Status;
};

export const isLegislation = (c: Catalog) => c.id.startsWith("legislation-");
export const legislationCode = (c: Catalog) => (isLegislation(c) ? c.id.slice("legislation-".length) : null);

const byTitle = (a: Catalog, b: Catalog) => a.title.localeCompare(b.title);

/** What Settings lists: every catalog on this computer, then the ones that aren't a state's
 *  legislation and can be added here (states are downloaded from the list of states below). */
export function sections(list: Catalog[]): { saved: Catalog[]; offered: Catalog[] } {
  return {
    saved: list.filter((c) => c.status.installed).sort(byTitle),
    offered: list.filter((c) => !c.status.installed && !isLegislation(c)).sort(byTitle),
  };
}

/** A quick list (no repo sizes yet) with the sizes the last full list knew, so they don't blink
 *  out while the slow measuring runs again. A copy that changed since is shown without one. */
export function keepSizes(next: Catalog[], before: Catalog[] | null): Catalog[] {
  const old = new Map((before ?? []).map((c) => [c.id, c.status]));
  return next.map((c) => {
    const o = old.get(c.id);
    if (c.status.size_bytes || !o?.size_bytes || !c.status.installed || o.updated !== c.status.updated) return c;
    return { ...c, status: { ...c.status, size_bytes: o.size_bytes } };
  });
}

/** The "Powered by" line that credits who gathered the data. */
export function creditFor(c: Catalog): CreditKind | null {
  if (isLegislation(c)) return "states";
  return ({ "chi-council": "chicago", "federal-executive-orders": "execOrders", "fec-donors": "money" } as Record<string, CreditKind>)[c.id] ?? null;
}

/** What it holds, how big, how fresh: "200 recent orders · 1 MB · fetched today · out of date". */
export function metaLine(c: Catalog): string {
  const s = c.status;
  if (!s.supported) return "This version of Govbot Desktop can't read it. Update Govbot Desktop.";
  if (!s.installed) return c.kind === "live" ? "Not fetched yet." : "Not on this computer.";
  const parts: string[] = [];
  if (s.holds) parts.push(s.holds);
  if (s.size_bytes) parts.push(size(s.size_bytes));
  const age = when(s.updated);
  if (age) parts.push(`${c.kind === "live" ? "fetched" : "updated"} ${age}`);
  if (s.stale) parts.push("out of date");
  return parts.join(" · ");
}

function names(list: UsedBy[]): string {
  const n = list.map((d) => d.name);
  if (n.length <= 1) return n.join("");
  return `${n.slice(0, -1).join(", ")} and ${n[n.length - 1]}`;
}

export function usedByLine(c: Catalog): string {
  const u = c.status.used_by;
  return u.length ? `Used by ${names(u)}` : "No dashboard uses it yet";
}

/** What removing it would do, said before it is done. A dashboard that requires it shows
 *  "Needs: ..." until it is back; one that only reads it goes on without it. */
export function removeWarning(c: Catalog): string {
  const u = c.status.used_by;
  if (!u.length) return `Remove ${c.title} from this computer? No dashboard uses it.`;
  const need = u.filter((d) => d.required);
  const read = u.filter((d) => !d.required);
  const says = [];
  if (need.length) says.push(`${names(need)} ${need.length === 1 ? "needs it and will show" : "need it and will show"} “Needs: ${c.title}” until you add it again.`);
  if (read.length) says.push(`${names(read)} ${read.length === 1 ? "shows it" : "show it"} only while it is on this computer.`);
  return `Remove ${c.title} from this computer? ${says.join(" ")}`;
}

/** The note for a catalog that reads a service with a key of the person's own. */
export function keyNote(c: Catalog): string | null {
  if (c.needs_key !== "fec" || c.status.has_key === null) return null;
  return c.status.has_key ? "Uses your own FEC key." : "Uses the FEC's shared demo key, which allows only a few calls an hour. Save a key of your own below.";
}

/** The job keys that install, update or remove this catalog (src-tauri jobs). */
function jobKeys(c: Catalog): { fetch: (key: string) => boolean; remove: string } {
  const code = legislationCode(c);
  if (code) {
    const part = c.status.part ?? "current";
    return { fetch: (k) => k === `download:${code}:${part}`, remove: `remove:${code}:${part}` };
  }
  switch (c.id) {
    case "chi-council":
      return { fetch: (k) => k === "download:chi:current", remove: "remove:chi:current" };
    case "federal-executive-orders":
      return { fetch: (k) => k === "exec_orders", remove: `remove:catalog:${c.id}` };
    case "fec-donors":
      return { fetch: (k) => k.startsWith("fec:"), remove: `remove:catalog:${c.id}` };
    default:
      return { fetch: (k) => k === `catalog:${c.id}`, remove: `remove:catalog:${c.id}` };
  }
}

/** What is being done to it now, from the running jobs. */
export function busy(c: Catalog, running: Job[]): "removing" | "fetching" | null {
  const k = jobKeys(c);
  if (running.some((j) => j.key === k.remove)) return "removing";
  if (running.some((j) => k.fetch(j.key))) return "fetching";
  return null;
}
