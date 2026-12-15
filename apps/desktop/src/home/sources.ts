// "Show its work": what the (sources) drawer lists for any number on Home. Shared by the
// scorecard, recommended updates, executive orders and money, so every number cites the same way.

import type { Citation } from "../politicians/audit.ts";

/** One item counted: a sentence, and where it came from. */
export type Evidence = { text: string; citation?: Citation; url?: string };

/** One number in the drawer: its heading, the letter or value, how it was worked out, and
 *  every item counted. `notes` say what it can't see (coverage gaps, uncertain matches). */
export type SourceSection = {
  /** What the section is about ("area:housing"), for opening the drawer right at it. */
  id?: string;
  heading: string;
  letter?: string | null;
  value?: string | null;
  formula?: string;
  evidence: Evidence[];
  notes?: string[];
  /** Said when nothing is listed (e.g. "They missed none."); else the list is left out. */
  empty?: string;
  /** Something to do about this number (e.g. "Improve tagging quality"): a button whose
   *  `run` gives the line to show after it. */
  action?: { label: string; aria: string; hint?: string; run: () => Promise<string> };
};

/** The govbot data file an item was read from, at the commit it was read at. Session repos
 *  live under govbot-data, the older history repos under govbot-history (catalog.json). */
export function fileUrl(c: Citation | undefined, atHead = false): string | null {
  if (!c?.repo || !c.path) return null;
  const org = orgOf(c.repo);
  const [path, line] = c.path.split("#");
  const at = atHead ? "HEAD" : c.commit || "HEAD";
  return `https://github.com/${org}/${encodeURIComponent(c.repo)}/blob/${encodeURIComponent(at)}/${path.split("/").map(encodeURIComponent).join("/")}${line ? `#${line}` : ""}`;
}

/** Government sites, and the few official city offices whose sites aren't on .gov. */
const OFFICIAL = /(^|\.)(gov|mil)$|\.gov\.[a-z]{2}$|(^|\.)state\.[a-z]{2}\.us$|(^|\.)[a-z]{2}\.us$/;
const OFFICIAL_HOSTS = new Set(["chicityclerk.com", "www.chicityclerk.com", "chicagocitytreasurer.com", "www.chicagocitytreasurer.com", "www.cityofchicago.org", "cityofchicago.org"]);

/** The page an item points to (the evidence's own URL, else the record's source), with its host,
 *  which the button shows. Only http(s) links. `official` is true for a government host; any other
 *  host is named a source page, never an official record. */
export function officialLink(e: Evidence): { url: string; host: string; official: boolean } | null {
  const u = e.url ?? e.citation?.source_url ?? null;
  if (!u || !/^https?:\/\//i.test(u)) return null;
  let host: string;
  try {
    const parsed = new URL(u);
    if (parsed.username || parsed.password) return null;
    host = parsed.hostname.toLowerCase();
  } catch {
    return null;
  }
  return { url: u, host: host.replace(/^www\./, ""), official: OFFICIAL.test(host) || OFFICIAL_HOSTS.has(host) };
}

/** The button's words: "Official record (ilga.gov)" or "Source page (councilmatic.org)". */
export function linkLabel(l: { host: string; official: boolean }): string {
  return `${l.official ? "Official record" : "Source page"} (${l.host})`;
}

/** A data repository at the commit that was read: where the counts in Explore came from. */
export function repoUrl(repo: string, commit?: string): string {
  return `https://github.com/${orgOf(repo)}/${encodeURIComponent(repo)}${commit ? `/tree/${encodeURIComponent(commit)}` : ""}`;
}

const orgOf = (repo: string) => (repo.endsWith("-legislation-data") ? "govbot-history" : "govbot-data");

// repo@commit -> whether GitHub still has that commit (a data repo's history can be rewritten).
const known = new Map<string, Promise<boolean>>();

/** True when GitHub says the cited commit is gone (404 or 422), so its file link would
 *  break; then the drawer links the file at HEAD and says the data has since changed.
 *  Unknown (offline, rate limited) counts as there. One check per repo and commit. */
export function commitGone(c: Citation | undefined, get: typeof fetch = fetch): Promise<boolean> {
  if (!c?.repo || !c.commit) return Promise.resolve(false);
  const key = `${c.repo}@${c.commit}`;
  let p = known.get(key);
  if (!p) {
    p = get(`https://api.github.com/repos/${orgOf(c.repo)}/${encodeURIComponent(c.repo)}/commits/${encodeURIComponent(c.commit)}`, { method: "GET" })
      .then((r) => r.status === 404 || r.status === 422)
      .catch(() => false);
    known.set(key, p);
  }
  return p;
}
