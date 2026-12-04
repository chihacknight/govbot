// Links to a bill: `govbot://bill/il/104th/HB1369`. This file only builds and reads them
// (no Tauri, no Svelte), so it can be tested on its own. A link comes from outside the app,
// so it is read strictly: anything unexpected is not a link and opens nothing.

import type { BillRef } from "./explorer.ts";

export const SCHEME = "govbot:";

const STATE = /^[a-z]{2,8}$/;
const SESSION = /^[A-Za-z0-9][A-Za-z0-9._-]{0,39}$/;
const BILL = /^[A-Za-z0-9][A-Za-z0-9 ._:-]{0,59}$/;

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
