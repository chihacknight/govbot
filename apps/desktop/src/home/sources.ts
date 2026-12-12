// "Show its work": what the (sources) drawer lists for any number on Home. Shared by the
// scorecard, recommended updates, executive orders and money, so every number cites the same way.

import type { Citation } from "../politicians/audit.ts";

/** One item counted: a sentence, and where it came from. */
export type Evidence = { text: string; citation?: Citation; url?: string };

/** One number in the drawer: its heading, the letter or value, how it was worked out, and
 *  every item counted. `notes` say what it can't see (coverage gaps, uncertain matches). */
export type SourceSection = {
  heading: string;
  letter?: string | null;
  value?: string | null;
  formula?: string;
  evidence: Evidence[];
  notes?: string[];
  /** Said when nothing is listed (e.g. "They missed none."); else the list is left out. */
  empty?: string;
};

/** The govbot data file an item was read from, at the commit it was read at. Session repos
 *  live under govbot-data, the older history repos under govbot-history (catalog.json). */
export function fileUrl(c: Citation | undefined): string | null {
  if (!c?.repo || !c.path) return null;
  const org = c.repo.endsWith("-legislation-data") ? "govbot-history" : "govbot-data";
  const [path, line] = c.path.split("#");
  const at = c.commit || "HEAD";
  return `https://github.com/${org}/${encodeURIComponent(c.repo)}/blob/${encodeURIComponent(at)}/${path.split("/").map(encodeURIComponent).join("/")}${line ? `#${line}` : ""}`;
}

/** The official page for an item: the evidence's own URL, else the record's source. */
export function officialUrl(e: Evidence): string | null {
  const u = e.url ?? e.citation?.source_url ?? null;
  return u && /^https?:\/\//.test(u) ? u : null;
}
