// Home, "Executive branch": the elected executives of the person's address (`govbot audit`'s
// `executives`, schemas/govbot.audit.schema.json) and what the records show they did on the
// person's issues. No involvement level: they don't vote on bills, so there's nothing to compare
// them on. Pure, so `npm test` covers it.

import type { BillRefOut, Citation } from "../politicians/audit.ts";
import { issueLabel } from "./scorecard.ts";
import { orderName, day as eoDay, type ExecOrders, type Order } from "./execOrders.ts";
import type { Evidence, SourceSection } from "./sources.ts";

export type Official = {
  office: string;
  label: string;
  level: "federal" | "state" | "city";
  place: string;
  name: string;
  party?: string;
  start?: string;
  end?: string;
  source_url: string;
  source_note: string;
  checked?: string;
};
export type DidKind = "signed" | "vetoed" | "line_item_veto" | "tie_break" | "introduced" | "cosponsored";
export type Did = {
  kind: DidKind;
  date: string;
  text: string;
  action?: string;
  motion?: string;
  counts?: { yes: number; no: number };
  bill: BillRefOut;
  match: { method: string; as_written?: string };
  citation: Citation;
};
export type Executive = { official: Official; covered: boolean; did: Did[]; by_tag: Record<string, Partial<Record<DidKind, number>>>; notes: string[] };
export type Executives = { officials: Executive[]; notes: string[] };

/** Said once above the cards, in the scorecards' involvement words (#542). */
export const NO_LEVEL_LINE = "No involvement level here: executives don't vote on bills, so there's nothing to compare. Below is what the records show they did on your issues.";
/** Said once above the offices the data can't see into. */
export const NOT_COVERED_LINE = "The downloaded data doesn't record what these offices do, so nothing is shown for them.";

const WORDS: Record<DidKind, [string, string]> = {
  signed: ["signed", "signed"],
  vetoed: ["vetoed", "vetoed"],
  line_item_veto: ["line-item veto", "line-item vetoes"],
  tie_break: ["tie-breaking vote", "tie-breaking votes"],
  introduced: ["introduced", "introduced"],
  cosponsored: ["co-sponsored", "co-sponsored"],
};
const ORDER: DidKind[] = ["signed", "vetoed", "line_item_veto", "tie_break", "introduced", "cosponsored"];

/** "Governor of Illinois", "Mayor of Chicago", "President". */
export function title(o: Official, stateName: string): string {
  if (o.level === "federal") return o.label;
  if (o.level === "city") return `${o.label}${o.place === "chi" ? " of Chicago" : ""}`;
  return `${o.label} of ${stateName}`;
}

/** Where the name comes from, for the card: "Open States people (CC0)", or the office's own
 *  page "checked Dec 13, 2026". */
export function sourceLine(o: Official): string {
  return o.checked ? `${o.source_note.split(" (")[0]}, checked ${eoDay(o.checked)}` : o.source_note;
}

/** The President's executive orders that match an issue. */
export function ordersFor(orders: Order[] | undefined, issue: string): Order[] {
  return (orders ?? []).filter((o) => o.matches.some((m) => m.issue === issue));
}

/** "12 signed · 1 vetoed", plus "· 2 executive orders" for the President. */
export function countLine(e: Executive, issue: string, orders?: Order[]): string {
  const c = e.by_tag[issue] ?? {};
  const parts = ORDER.filter((k) => c[k]).map((k) => `${c[k]} ${WORDS[k][c[k] === 1 ? 0 : 1]}`);
  if (e.official.office === "president" && orders) {
    const n = ordersFor(orders, issue).length;
    if (n) parts.push(`${n} executive order${n === 1 ? "" : "s"}`);
  }
  return parts.join(" · ");
}

/** What was looked for, per office, so "nothing" reads as "nothing found", not "did nothing". */
export function lookedFor(e: Executive, placeName: string): string {
  switch (e.official.office) {
    case "president":
      return "Bills on your issues the President signed or vetoed (the bill's own executive actions in the Congress data), and executive orders on your issues from the Federal Register.";
    case "governor":
      return `Bills on your issues the Governor signed or vetoed (the bill's own executive actions in the ${placeName} data).`;
    case "vice_president":
      return "Senate votes on your issues' bills that were tied and passed. A tie passes only with the Vice President's vote; the Senate's records don't list that vote by name, and a tied vote that failed can't be credited to anyone.";
    case "mayor":
    case "city_clerk":
      return "Chicago City Council matters on your issues where the council's record names them as a sponsor. Items the council flags as routine are left out.";
    default:
      return "";
  }
}

/** The drawer for one executive: a section per issue with every item counted. */
export function sections(e: Executive, issues: string[], placeName: string, eo?: ExecOrders | null): SourceSection[] {
  const o = e.official;
  const who: SourceSection = {
    id: "who",
    heading: `Who holds the office`,
    value: o.name,
    formula: `${o.name} is listed as ${o.label} by ${o.source_note}${o.checked ? `, checked ${eoDay(o.checked)}` : ""}${o.end ? `. The term in that source runs to ${eoDay(o.end)}.` : "."}`,
    evidence: [{ text: `${o.name}: ${o.label}`, url: o.source_url }],
  };
  const out: SourceSection[] = [who];
  for (const issue of issues) {
    const did = e.did.filter((d) => d.bill.tags?.some((t) => t.tag === issue));
    const ev: Evidence[] = did.map((d) => ({ text: `${eoDay(d.date)}: ${d.text}${d.action ? ` (record: "${d.action}")` : ""}`, citation: d.citation }));
    const orders = o.office === "president" ? ordersFor(eo?.orders, issue) : [];
    for (const r of orders) ev.push({ text: `${eoDay(r.signed)}: ${orderName(r)}, "${r.title}"`, url: r.html_url ?? undefined });
    const notes = [...e.notes];
    if (o.office === "president" && eo && !eo.checked.includes(issue)) notes.push("This issue has no built-in keywords, so no executive order was matched to it.");
    out.push({
      id: `issue:${issue}`,
      heading: issueLabel(issue),
      value: countLine(e, issue, eo?.orders) || "None found",
      formula: lookedFor(e, placeName),
      evidence: ev,
      notes,
      empty: "Nothing on this issue in the downloaded data.",
    });
  }
  return out;
}

/** Officials with something the records can show come first, in the roster's order. */
export function split(x: Executives | undefined): { cards: Executive[]; rest: Executive[] } {
  const all = x?.officials ?? [];
  return { cards: all.filter((e) => e.covered), rest: all.filter((e) => !e.covered) };
}
