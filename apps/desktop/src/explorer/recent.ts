// "Recent": what moved lately across every downloaded jurisdiction, read from the cached
// catalogs (one row per bill: its newest action and when it was introduced). Free of Svelte
// so `npm test` can run it. A catalog row holds only the newest action, so a bill is counted
// by what that action says, and wording differs by state: a guide, like the status timeline.

import { becameLaw } from "./billPanel.ts";
import { daysBefore } from "./explorer.ts";
import type { Row } from "./explorer.ts";

export type Kind = "law" | "passed" | "new";
export const KINDS: { kind: Kind; title: string; empty: string }[] = [
  { kind: "law", title: "Became law", empty: "No bill became law in this time." },
  { kind: "passed", title: "Passed a chamber", empty: "No bill passed a chamber in this time." },
  { kind: "new", title: "New bills", empty: "No new bills in this time." },
];

/** Passage by a whole chamber, from the action's wording ("Third Reading - Short Debate -
 *  Passed", "Passed both houses"). Committee votes, failures and "not passed" don't count. */
export function passedChamber(desc: string | undefined): boolean {
  const d = desc ?? "";
  return /\b(passed|concurred|adopted)\b/i.test(d) && !/committee|\bnot\b|\bfail|\bpostpone|\bmotion/i.test(d);
}

/** What a bill's newest action makes it, if it falls in the window `from`..`today` (inclusive
 *  YYYY-MM-DD). One kind per bill, the furthest it got: law, then passed, then new. */
export function kindOf(r: Row, from: string, today: string): Kind | null {
  const acted = r.latest_action && r.latest_action >= from && r.latest_action <= today;
  if (acted && becameLaw(r.latest_action_desc)) return "law";
  if (acted && passedChamber(r.latest_action_desc)) return "passed";
  if (r.introduced && r.introduced >= from && r.introduced <= today) return "new";
  return null;
}

export type Group = { kind: Kind; total: number; rows: Row[] };
export type Recent = { groups: Group[]; total: number };

const dateOf = (r: Row, kind: Kind) => (kind === "new" ? r.introduced : r.latest_action) ?? "";

/** The newest `per` bills of each kind in the last `days` days, newest first (ties keep the
 *  order the catalogs came in), with how many there were in all. */
export function recent(rows: Row[], today: string, days: number, per = 25): Recent {
  const from = daysBefore(today, days);
  const found: Record<Kind, number[]> = { law: [], passed: [], new: [] };
  rows.forEach((r, i) => {
    const k = kindOf(r, from, today);
    if (k) found[k].push(i);
  });
  const groups = KINDS.map(({ kind }) => {
    const idx = found[kind].sort((a, b) => dateOf(rows[b], kind).localeCompare(dateOf(rows[a], kind)) || a - b);
    return { kind, total: idx.length, rows: idx.slice(0, per).map((i) => rows[i]) };
  });
  return { groups, total: groups.reduce((n, g) => n + g.total, 0) };
}
