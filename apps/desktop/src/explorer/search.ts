// Cross-state search: one box over every downloaded jurisdiction's catalog, with the site's
// search.html rule (every word must appear in the bill's id, title, sponsors, topics or
// state; "sb813" finds "SB 813"). Kept free of Svelte so `npm test` can run it.

import { billKey, exactFirst, matchesQuery, parseQuery } from "./explorer.ts";
import type { Query, Row } from "./explorer.ts";

export type Searchable = { rows: Row[]; hay: string[]; hayN: string[]; ids: string[] };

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
  return { rows, hay, hayN: hay.map(squash), ids: rows.map((r) => billKey(r.id)) };
}

export type Found = { rows: Row[]; total: number; byState: Record<string, number> };

/** Rows matching every word, newest last action first (ties keep catalog order), cut to
 *  `limit`, with how many matched in all and per state. Nothing typed matches nothing.
 *  The cut keeps each state's newest matches (up to `perState`, fewer when many states
 *  match) before filling up with the newest overall, so one busy state can't push every
 *  other state off the list. */
export function searchAll(ix: Searchable, query: string, limit = 60, perState = 10): Found {
  // Same reading of the box as the single-state search (shared with explorer.ts): "hb 304"
  // or "sb813" is a bill number, the exact one first; if no bill has that number ("covid19")
  // it is read as words; anything else is words.
  let q: Query = parseQuery(query);
  if (q.kind === "none") return { rows: [], total: 0, byState: {} };
  const find = (query: Query) => {
    const out: number[] = [];
    for (let i = 0; i < ix.rows.length; i++) if (matchesQuery(ix, i, query)) out.push(i);
    return out;
  };
  let hits = find(q);
  if (!hits.length && q.kind === "bill") {
    q = { kind: "words", words: q.words };
    hits = find(q);
  }
  hits.sort((a, b) => (ix.rows[b].latest_action ?? "").localeCompare(ix.rows[a].latest_action ?? "") || a - b);
  hits = exactFirst(ix, hits, q);
  const byState: Record<string, number> = {};
  for (const i of hits) byState[ix.rows[i].state] = (byState[ix.rows[i].state] ?? 0) + 1;
  if (hits.length <= limit) return { rows: hits.map((i) => ix.rows[i]), total: hits.length, byState };
  // Each state gets at most `quota` rows in the first pass: `perState`, or less when many
  // states match, so that every matching state gets a row before the list is full.
  const quota = Math.max(1, Math.min(perState, Math.floor(limit / Object.keys(byState).length)));
  const keep = new Set<number>();
  const taken: Record<string, number> = {};
  for (const i of hits) {
    const st = ix.rows[i].state;
    if (keep.size < limit && (taken[st] ?? 0) < quota) {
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
