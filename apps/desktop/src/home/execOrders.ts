// Federal executive orders on the person's issues: the `exec_orders` command's answer
// (src-tauri/src/catalogs/exec_orders.rs), and how its "(sources)" drawer shows its work.

import { invoke } from "@tauri-apps/api/core";
import type { SourceSection } from "./sources.ts";

export type OrderMatch = { issue: string; label: string; keywords: string[] };
export type Order = {
  document_number: string;
  number: string | null;
  title: string;
  abstract?: string | null;
  signed: string | null;
  published: string | null;
  president: string | null;
  html_url: string | null;
  pdf_url: string | null;
  matches: OrderMatch[];
};
export type ExecOrders = {
  source: {
    name: string;
    query_url: string;
    fetched_at: string;
    read: number;
    total_on_record: number | null;
    signed_from: string | null;
    signed_to: string | null;
    rule: string;
  };
  stale: boolean;
  error: string | null;
  /** Shown, but couldn't be saved on this computer. */
  unsaved?: string | null;
  /** The person's issues that have built-in keywords, so were looked for. */
  checked: string[];
  /** Issues of the person's own: no built-in keywords, so no order is matched to them yet. */
  not_matched: string[];
  /** Orders that count for at least one issue, newest first. */
  orders: Order[];
};

/** How many orders Home shows. */
export const SHOWN = 5;

/** "Executive Order 14441" (or the document number when the order has no number yet). */
export function orderName(o: Order): string {
  return o.number ? `Executive Order ${o.number}` : `Federal Register ${o.document_number}`;
}

/** "Housing (housing), Policing (cashless bail)": each issue with the words that matched. */
export function matchLine(o: Order): string {
  return o.matches.map((m) => `${m.label} (${m.keywords.map((k) => k.replace(/\*$/, "…")).join(", ")})`).join(", ");
}

/** A date as the window shows it: "Dec 9, 2026". */
export function day(d: string | null | undefined): string {
  if (!d) return "";
  const t = new Date(`${d.slice(0, 10)}T12:00:00Z`);
  return Number.isNaN(t.getTime()) ? d : t.toLocaleDateString("en-US", { month: "short", day: "numeric", year: "numeric", timeZone: "UTC" });
}

/** The line under an empty list: which issues were looked for in how many orders, or none. */
export function emptyLine(a: ExecOrders): string {
  if (!a.checked.length) return "";
  return `None of the ${a.source.read} newest orders (signed since ${day(a.source.signed_from)}) names ${a.checked.join(", ")} in its title.`;
}

/** Issues of the person's own are not looked for yet: say so, never "none matched". */
export function notCheckedLine(a: ExecOrders): string {
  return a.not_matched.length ? `Not checked yet (your own issues have no built-in keywords): ${a.not_matched.join(", ")}.` : "";
}

/** The drawer: how orders were found, then every order counted with its Federal Register page. */
export function sections(a: ExecOrders): SourceSection[] {
  const s = a.source;
  const notes = [
    `Read the ${s.read} newest executive orders${s.total_on_record ? ` of ${s.total_on_record} on record` : ""}, signed ${day(s.signed_from)} to ${day(s.signed_to)}, from the ${s.name} on ${day(s.fetched_at)} (${s.fetched_at}).`,
    "The Federal Register leaves most abstracts empty, so in practice an order is matched on its title. An order that touches an issue without naming it in the title is missed.",
  ];
  if (a.stale && a.error) notes.unshift(a.error);
  if (a.unsaved) notes.push(a.unsaved);
  if (a.not_matched.length) notes.push(notCheckedLine(a));
  return [
    {
      heading: "Executive orders on your issues",
      value: `${a.orders.length}`,
      formula: s.rule,
      notes,
      evidence: [
        { text: `The Federal Register query: the ${s.read} newest executive orders (opens the raw answer).`, url: s.query_url },
        ...a.orders.map((o) => ({
          text: `${orderName(o)}, signed ${day(o.signed)}: ${o.title}. Matched: ${matchLine(o)}.`,
          url: o.html_url ?? o.pdf_url ?? undefined,
        })),
      ],
    },
  ];
}

// The executive orders section and the President's card both read the orders: one call in
// flight per issue list, so the Federal Register is asked once.
const inFlight = new Map<string, Promise<ExecOrders>>();

/** `exec_orders` for these issues (cached by the app for a day; `refresh` asks again). */
export function loadOrders(issues: string[], refresh = false, call: typeof invoke = invoke): Promise<ExecOrders> {
  const key = `${refresh ? "r" : ""}|${issues.join(",")}`;
  let p = inFlight.get(key);
  if (!p) {
    p = call<ExecOrders>("exec_orders", { issues: [...issues], refresh }).finally(() => inFlight.delete(key));
    inFlight.set(key, p);
  }
  return p;
}
