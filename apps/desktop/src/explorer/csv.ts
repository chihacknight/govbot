// CSV export of Explorer results. Kept free of Svelte so `npm test` can run it.
//
// The file opens in Excel, Numbers and Sheets, so two things matter beyond plain CSV:
// a cell that starts with = + - @ (or a tab or return) is a formula to a spreadsheet, and
// bill titles and sponsor names come from data repos nobody here controls, so such a cell
// gets a leading apostrophe; and the file starts with a byte-order mark so Excel reads the
// accents in names as UTF-8.

import { chamberLabel, isWebUrl, type Row } from "./explorer.ts";

export const COLUMNS: { header: string; cell: (r: Row) => string }[] = [
  { header: "Jurisdiction", cell: (r) => r.state.toUpperCase() },
  { header: "Session", cell: (r) => r.session },
  { header: "Bill", cell: (r) => r.id },
  { header: "Title", cell: (r) => r.title },
  { header: "Chamber", cell: (r) => (r.chamber ? chamberLabel(r.chamber) : "") },
  { header: "Introduced", cell: (r) => r.introduced ?? "" },
  { header: "Last action", cell: (r) => r.latest_action ?? "" },
  { header: "Latest action", cell: (r) => r.latest_action_desc ?? "" },
  { header: "Sponsors", cell: (r) => r.sponsors.join("; ") },
  { header: "Topics", cell: (r) => (r.tags ?? []).join("; ") },
  { header: "Link", cell: (r) => (isWebUrl(r.url) ? r.url.trim() : "") },
  { header: "Path", cell: (r) => r.path },
];

/** One cell, as text: formula-leading cells defanged, then quoted when it holds a comma,
 *  semicolon (Excel splits on it in some regions), quote or line break. */
export function cell(value: string): string {
  let v = value;
  if (/^[=+\-@\t\r]/.test(v)) v = `'${v}`;
  return /[",;\r\n]/.test(v) ? `"${v.replace(/"/g, '""')}"` : v;
}

const BOM = "﻿";

/** The whole file: a header line and one line per row, CRLF line ends (what RFC 4180 and
 *  Excel expect), in the order given. */
export function toCsv(rows: Row[]): string {
  const lines = [COLUMNS.map((c) => cell(c.header)).join(",")];
  for (const r of rows) lines.push(COLUMNS.map((c) => cell(c.cell(r))).join(","));
  return BOM + lines.join("\r\n") + "\r\n";
}

/** A file name for an export: `govbot-il-bills.csv`, `govbot-search-rent-control.csv`.
 *  Letters, digits and dashes only, so it is safe on every file system. */
export function fileName(parts: string[]): string {
  const slug = parts
    .join(" ")
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 60)
    .replace(/-+$/g, "");
  return `govbot-${slug || "bills"}.csv`;
}
