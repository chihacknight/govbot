// Cross-state search: one box over every downloaded jurisdiction's catalog, with the site's
// search.html rule (every word must appear in the bill's id, title, sponsors, topics or
// state; "sb813" finds "SB 813"). Kept free of Svelte so `npm test` can run it.

import type { Row } from "./explorer.ts";

export type Searchable = { rows: Row[]; hay: string[]; hayN: string[]; names: string[] };

const squash = (s: string) => s.replace(/[^a-z0-9]/g, "");

/** Rows of several catalogs with their search text built once. `name` is a state's display
 *  name ("Illinois"), so "illinois rent" works as well as "il rent". */
export function indexAll(catalogs: { name: string; rows: Row[] }[]): Searchable {
  const rows: Row[] = [];
  const names: string[] = [];
  for (const c of catalogs) {
    for (const r of c.rows) {
      rows.push(r);
      names.push(c.name);
    }
  }
  const hay = rows.map((r, i) =>
    `${r.id} ${r.title} ${r.sponsors.join(" ")} ${(r.tags ?? []).join(" ")} ${r.state} ${names[i]}`.toLowerCase(),
  );
  return { rows, hay, hayN: hay.map(squash), names };
}

export type Found = { rows: Row[]; total: number; byState: Record<string, number> };

/** Rows matching every word, newest last action first (ties keep catalog order), cut to
 *  `limit`, with how many matched in all and per state. Nothing typed matches nothing. */
export function searchAll(ix: Searchable, query: string, limit = 60): Found {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (!words.length) return { rows: [], total: 0, byState: {} };
  const hits: number[] = [];
  for (let i = 0; i < ix.rows.length; i++) {
    if (words.every((w) => ix.hay[i].includes(w) || ix.hayN[i].includes(squash(w)) && squash(w) !== "")) hits.push(i);
  }
  hits.sort((a, b) => (ix.rows[b].latest_action ?? "").localeCompare(ix.rows[a].latest_action ?? "") || a - b);
  const byState: Record<string, number> = {};
  for (const i of hits) byState[ix.rows[i].state] = (byState[ix.rows[i].state] ?? 0) + 1;
  return { rows: hits.slice(0, limit).map((i) => ix.rows[i]), total: hits.length, byState };
}
