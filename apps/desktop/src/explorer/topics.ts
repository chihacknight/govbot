// The Explorer's Topics tab: how many downloaded bills `govbot tag` put under each topic, by
// place, read from the same catalog rows as the Bills tab (a row's `tags` are the topics it
// cleared the threshold for).
import type { Row } from "./explorer.ts";

export type TopicCount = { topic: string; total: number; places: { code: string; bills: number }[] };

/** Topics busiest first, each with its places busiest first; and the places with no bill
 *  under any topic, whose bills haven't been sorted by topic yet. */
export function topicCounts(byCode: Map<string, Row[]>): { topics: TopicCount[]; unsorted: string[] } {
  const per = new Map<string, Map<string, number>>();
  const unsorted: string[] = [];
  for (const [code, rows] of byCode) {
    let any = false;
    for (const r of rows) {
      for (const t of r.tags ?? []) {
        any = true;
        const m = per.get(t) ?? new Map<string, number>();
        m.set(code, (m.get(code) ?? 0) + 1);
        per.set(t, m);
      }
    }
    if (!any) unsorted.push(code);
  }
  const topics = [...per].map(([topic, m]) => {
    const places = [...m].map(([code, bills]) => ({ code, bills })).sort((a, b) => b.bills - a.bills || a.code.localeCompare(b.code));
    return { topic, total: places.reduce((n, p) => n + p.bills, 0), places };
  });
  topics.sort((a, b) => b.total - a.total || a.topic.localeCompare(b.topic));
  return { topics, unsorted };
}
