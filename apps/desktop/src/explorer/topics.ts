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

/** The topics a sort covered, as part of a place's remembered key: a change to the built-in list
 *  (a topic added) makes places sorted earlier worth sorting again. */
export const topicSetOf = (issues: readonly string[]): string => [...issues].sort().join(",");

/** Whether a place was sorted here for this exact topic set ("current"), only for an earlier one or
 *  before the set was kept in the key ("older"), or never ("never"). Keys are `folder|code|stamp|set`
 *  (older ones lack `|set`). */
export function sortedState(keys: readonly string[], folder: string, code: string, stamp: string, set: string): "current" | "older" | "never" {
  const base = `${folder}|${code}|${stamp}`;
  if (keys.includes(`${base}|${set}`)) return "current";
  return keys.some((k) => k === base || k.startsWith(`${base}|`)) ? "older" : "never";
}
