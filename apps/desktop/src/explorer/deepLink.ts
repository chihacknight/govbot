// Links to a bill: `govbot://bill/il/104th/HB1369`. This file only builds and reads them
// (no Tauri, no Svelte), so it can be tested on its own. A link comes from outside the app,
// so it is read strictly: anything unexpected is not a link and opens nothing.

import type { BillRef } from "./explorer.ts";

const STATE = /^[a-z]{2,8}$/;
// Session folders keep the data source's name as it is, spaces included ("20252026 Special
// Session 1"); bill folders never have a space.
const SESSION = /^[A-Za-z0-9][A-Za-z0-9 ._-]{0,59}$/;
const BILL = /^[A-Za-z0-9][A-Za-z0-9._-]{0,39}$/;

/** The link for a bill. A bill with no session (the only one it is in) leaves it out. */
export function billLink(b: { state: string; session: string; bill: string }): string {
  const parts = [b.state, ...(b.session ? [b.session] : []), b.bill].map(encodeURIComponent);
  return `govbot://bill/${parts.join("/")}`;
}

/** The bill a link names, or null if it isn't a well-formed bill link. */
export function parseBillLink(url: string): BillRef | null {
  const text = String(url).trim();
  if (text.length > 200 || !text.toLowerCase().startsWith("govbot://")) return null;
  // Query and fragment are ignored; what is left is `bill/<state>[/<session>]/<bill>`.
  const path = text.slice("govbot://".length).split(/[?#]/)[0].replace(/\/+$/, "");
  const segments = path.split("/");
  if (segments[0].toLowerCase() !== "bill" || (segments.length !== 3 && segments.length !== 4)) return null;
  let decoded: string[];
  try {
    decoded = segments.slice(1).map(decodeURIComponent);
  } catch {
    return null;
  }
  const state = decoded[0].toLowerCase();
  const session = decoded.length === 3 ? decoded[1] : "";
  const bill = decoded[decoded.length - 1];
  if (!STATE.test(state) || (session && !SESSION.test(session)) || !BILL.test(bill)) return null;
  return { state, session, bill, id: bill };
}

/** What the library says about one part of a jurisdiction (`label` is the page's own text:
 *  "104th", "2025, 2026", "All sessions, kept up to date", "Current session", "Earlier sessions"). */
export type PartInfo = { part: "current" | "archive"; label: string; cloned: boolean };

/** What to do with a link: open the bill, or offer to download the one part that should hold
 *  its session. The current part holds the sessions its label lists (or all of them, when it
 *  is kept up to date); a session it doesn't list is in Earlier sessions. `guess` is true when
 *  that is only a guess (no part names the session), so the offer can say where else to look. */
export function planLink(parts: PartInfo[], session: string): { open: true } | { open: false; part: PartInfo | null; guess: boolean } {
  const current = parts.find((p) => p.part === "current");
  const archive = parts.find((p) => p.part === "archive");
  const names = (p: PartInfo) => p.label.split(",").map((x) => x.trim().toLowerCase());
  const live = (p: PartInfo) => p.label === "All sessions, kept up to date";
  let target: PartInfo | undefined;
  let guess = false;
  if (!session) {
    target = parts.find((p) => p.cloned) ?? current ?? archive;
  } else if (current && (live(current) || names(current).includes(session.toLowerCase()))) {
    target = current;
  } else if (archive) {
    // Not in the current part's list, so in Earlier sessions; a guess only when the current
    // part doesn't say which sessions it holds.
    target = archive;
    guess = !!current && current.label === "Current session";
  } else {
    target = current;
    guess = true;
  }
  if (!target) return { open: false, part: null, guess };
  return target.cloned ? { open: true } : { open: false, part: target, guess };
}
