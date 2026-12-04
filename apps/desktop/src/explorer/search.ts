// Cross-state search: one box over every downloaded jurisdiction's catalog, with the site's
// search.html rule (every word must appear in the bill's id, title, sponsors, topics or
// state; "sb813" finds "SB 813"). Kept free of Svelte so `npm test` can run it.

import { billKey, exactFirst, parseQuery } from "./explorer.ts";
import type { Row } from "./explorer.ts";

export type Searchable = { rows: Row[]; hay: string[]; hayN: string[]; ids: string[]; names: string[] };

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
  return { rows, hay, hayN: hay.map(squash), ids: rows.map((r) => billKey(r.id)), names };
}

export type Found = { rows: Row[]; total: number; byState: Record<string, number> };

/** Rows matching every word, newest last action first (ties keep catalog order), cut to
 *  `limit`, with how many matched in all and per state. Nothing typed matches nothing.
 *  The cut keeps each state's newest `perState` matches before filling up with the newest
 *  overall, so one busy state can't push every other state off the list. */
export function searchAll(ix: Searchable, query: string, limit = 60, perState = 10): Found {
  // Same reading of the box as the single-state search: "hb 304" or "sb813" is a bill
  // number (bills numbered like it, the exact one first); anything else is words.
  const q = parseQuery(query);
  if (q.kind === "none") return { rows: [], total: 0, byState: {} };
  let hits: number[] = [];
  for (let i = 0; i < ix.rows.length; i++) {
    const ok =
      q.kind === "bill"
        ? ix.ids[i].startsWith(q.id)
        : q.words.every((w) => ix.hay[i].includes(w) || (squash(w) !== "" && ix.hayN[i].includes(squash(w))));
    if (ok) hits.push(i);
  }
  hits.sort((a, b) => (ix.rows[b].latest_action ?? "").localeCompare(ix.rows[a].latest_action ?? "") || a - b);
  hits = exactFirst(ix, hits, q);
  const byState: Record<string, number> = {};
  for (const i of hits) byState[ix.rows[i].state] = (byState[ix.rows[i].state] ?? 0) + 1;
  if (hits.length <= limit) return { rows: hits.map((i) => ix.rows[i]), total: hits.length, byState };
  const keep = new Set<number>();
  const taken: Record<string, number> = {};
  for (const i of hits) {
    const st = ix.rows[i].state;
    if (keep.size < limit && (taken[st] ?? 0) < perState) {
      keep.add(i);
      taken[st] = (taken[st] ?? 0) + 1;
    }
  }
  for (const i of hits) {
    if (keep.size >= limit) break;
    keep.add(i);
  }
  return { rows: hits.filter((i) => keep.has(i)).map((i) => ix.rows[i]), total: hits.length, byState };
}
