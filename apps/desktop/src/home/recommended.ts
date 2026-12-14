// Recommended bill updates on Home: up to five bills on the person's issues with the newest
// action by their politicians, from `govbot audit`'s feed. One entry per bill; the rule is
// simple enough to say in the drawer.

import type { Audit, FeedItem } from "../politicians/audit.ts";
import type { Evidence } from "./sources.ts";

export type Recommendation = {
  key: string;
  latest: FeedItem;
  /** Every feed item on this bill, newest first: what the drawer lists. */
  items: FeedItem[];
  /** The person's issues the bill is on, best match first. */
  issues: string[];
  /** Names of their politicians who acted on it. */
  who: string[];
};

export const RULE = "The bills on your issues with the newest action by your politicians, one entry per bill. Ties go to the bill more of your politicians acted on, then the closer match to your issues.";

export function recommend(audit: Audit, issues: string[], max = 5): Recommendation[] {
  const names = new Map(audit.politicians.map((p) => [p.politician.id, p.politician.name]));
  const byBill = new Map<string, FeedItem[]>();
  for (const f of audit.feed) {
    if (!(f.bill.tags ?? []).some((t) => issues.includes(t.tag))) continue;
    const k = `${f.bill.jurisdiction}/${f.bill.session}/${f.bill.identifier}`;
    byBill.set(k, [...(byBill.get(k) ?? []), f]);
  }
  const recs: (Recommendation & { match: number })[] = [];
  for (const [key, items] of byBill) {
    items.sort((a, b) => b.date.localeCompare(a.date));
    const tags = (items[0].bill.tags ?? []).filter((t) => issues.includes(t.tag)).sort((a, b) => b.score - a.score);
    const who = [...new Set(items.map((f) => f.politician_id))].map((id) => names.get(id) ?? id);
    recs.push({ key, latest: items[0], items, issues: tags.map((t) => t.tag), who, match: tags[0]?.score ?? 0 });
  }
  recs.sort((a, b) => b.latest.date.slice(0, 10).localeCompare(a.latest.date.slice(0, 10)) || b.who.length - a.who.length || b.match - a.match);
  return recs.slice(0, max).map(({ match: _m, ...r }) => r);
}

/** The drawer's list for one recommendation: each action, cited (the text names who). */
export function evidenceOf(r: Recommendation): Evidence[] {
  return r.items.map((f) => ({ text: `${f.date.slice(0, 10)}: ${f.text}`, citation: f.citation }));
}
