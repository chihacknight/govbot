// `npm test`: the CSV export (src/explorer/csv.ts).
import { test } from "node:test";
import assert from "node:assert/strict";
import { cell, toCsv, fileName, COLUMNS } from "../src/explorer/csv.ts";

const row = (extra = {}) => ({
  state: "il", session: "104th", id: "HB 1", bill: "HB1", title: "A title", sponsors: ["Doe, Jane", "Roe"],
  path: "country:us/state:il/sessions/104th/bills/HB1/metadata.json", ...extra,
});

test("cells with commas, quotes or line breaks are quoted, quotes doubled", () => {
  assert.equal(cell("plain"), "plain");
  assert.equal(cell("a,b"), '"a,b"');
  assert.equal(cell('say "hi"'), '"say ""hi"""');
  assert.equal(cell("two\nlines"), '"two\nlines"');
  assert.equal(cell(""), "");
  assert.equal(cell('Act;=cmd|x'), '"Act;=cmd|x"', "a semicolon is quoted (Excel splits on it in some regions)");
});

test("a cell a spreadsheet would run as a formula is made harmless", () => {
  for (const v of ["=SUM(A1)", "+1+1", "-2+3", "@cmd", "\tx", "\rx"]) {
    assert.ok(cell(v).replace(/^"/, "").startsWith("'"), JSON.stringify(v));
  }
  assert.equal(cell('=HYPERLINK("http://x","y")'), `"'=HYPERLINK(""http://x"",""y"")"`);
  assert.equal(cell("HB-1"), "HB-1", "a dash inside is fine");
  assert.equal(cell("2026-01-02"), "2026-01-02");
});

test("the file has a header, one line per row in the order given, CRLF, and a BOM", () => {
  const out = toCsv([row({ id: "HB 2" }), row({ id: "HB 1" })]);
  assert.ok(out.startsWith("﻿"));
  const lines = out.slice(1).split("\r\n");
  assert.equal(lines.length, 4, "header, two rows, and the empty piece after the last CRLF");
  assert.equal(lines[0], COLUMNS.map((c) => c.header).join(","));
  assert.ok(lines[1].includes("HB 2") && lines[2].includes("HB 1"));
  assert.equal(lines[3], "");
});

test("a row's fields land in their columns; sponsors and topics are joined with semicolons", () => {
  const out = toCsv([
    row({ chamber: "lower", introduced: "2025-01-02", latest_action: "2026-02-03", latest_action_desc: "Passed, 90-3", tags: ["housing", "tax"], url: " https://x.gov/1 " }),
  ]);
  assert.equal(
    out.slice(1).split("\r\n")[1],
    'IL,104th,HB 1,A title,lower,2025-01-02,2026-02-03,"Passed, 90-3","Doe, Jane; Roe","housing; tax",https://x.gov/1,country:us/state:il/sessions/104th/bills/HB1/metadata.json',
  );
});

test("a link that is not http(s) is left out", () => {
  for (const url of ["javascript:alert(1)", "file:///etc/passwd", "data:text/html,x"]) {
    const line = toCsv([row({ url })]).slice(1).split("\r\n")[1];
    assert.ok(!line.includes(url), url);
  }
});

test("an empty list is just the header", () => {
  assert.equal(toCsv([]).slice(1), COLUMNS.map((c) => c.header).join(",") + "\r\n");
});

test("file names are plain", () => {
  assert.equal(fileName(["il"]), "govbot-il.csv");
  assert.equal(fileName(["search", "Rent control!"]), "govbot-search-rent-control.csv");
  assert.equal(fileName(["../../etc/passwd"]), "govbot-etc-passwd.csv");
  assert.equal(fileName([""]), "govbot-bills.csv");
  assert.ok(fileName(["x".repeat(200)]).length < 80);
});
