import { test } from "node:test";
import assert from "node:assert/strict";
import { day, emptyLine, matchLine, notCheckedLine, orderName, sections } from "../src/home/execOrders.ts";

const order = (over = {}) => ({
  document_number: "2026-25444",
  number: "14441",
  title: "Decreasing Housing Costs",
  signed: "2026-12-09",
  published: "2026-12-14",
  president: "Donald Trump",
  html_url: "https://www.federalregister.gov/documents/2026/12/14/2026-25444/x",
  pdf_url: "https://www.govinfo.gov/content/pkg/FR-2026-12-14/pdf/2026-25444.pdf",
  matches: [{ issue: "housing", label: "Housing", keywords: ["housing"] }],
  ...over,
});
const answer = (over = {}) => ({
  source: {
    name: "Federal Register API",
    query_url: "https://www.federalregister.gov/api/v1/documents.json?x",
    fetched_at: "2026-12-12T19:00:00Z",
    read: 200,
    total_on_record: 1577,
    signed_from: "2025-03-20",
    signed_to: "2026-12-09",
    rule: "An order counts for an issue when ...",
  },
  stale: false,
  error: null,
  checked: ["housing"],
  not_matched: [],
  orders: [order()],
  ...over,
});

test("names, dates and matched words read plainly", () => {
  assert.equal(orderName(order()), "Executive Order 14441");
  assert.equal(orderName(order({ number: null })), "Federal Register 2026-25444");
  assert.equal(day("2026-12-09"), "Dec 9, 2026");
  assert.equal(day(null), "");
  assert.equal(matchLine(order({ matches: [{ issue: "voting", label: "Voting", keywords: ["redistrict*", "ballot"] }] })), "Voting (redistrict…, ballot)");
});

test("the drawer shows the query, the rule and every order with its official page", () => {
  const [s] = sections(answer());
  assert.equal(s.value, "1");
  assert.match(s.formula, /counts for an issue/);
  assert.equal(s.evidence.length, 2);
  assert.equal(s.evidence[0].url, "https://www.federalregister.gov/api/v1/documents.json?x");
  assert.match(s.evidence[0].text, /query: the 200 newest/);
  assert.match(s.evidence[1].text, /Executive Order 14441, signed Dec 9, 2026: Decreasing Housing Costs\. Matched: Housing \(housing\)/);
  assert.match(s.evidence[1].url, /^https:\/\/www\.federalregister\.gov\//);
  assert.match(s.notes[0], /200 newest executive orders of 1577 on record, signed Mar 20, 2025 to Dec 9, 2026/);
});

test("a stale copy and issues without keywords are said in the drawer", () => {
  const [s] = sections(answer({ stale: true, error: "Couldn't reach the Federal Register", not_matched: ["renter-protections"] }));
  assert.equal(s.notes[0], "Couldn't reach the Federal Register");
  assert.match(s.notes.at(-1), /renter-protections/);
});

test("own issues are 'not checked yet', never 'none matched'", () => {
  const own = answer({ orders: [], checked: [], not_matched: ["renter-protections"] });
  assert.equal(emptyLine(own), "");
  assert.match(notCheckedLine(own), /Not checked yet .*renter-protections/);
  const mixed = answer({ orders: [], checked: ["housing"], not_matched: ["renter-protections"] });
  assert.match(emptyLine(mixed), /None of the 200 newest orders \(signed since Mar 20, 2025\) names housing/);
  assert.doesNotMatch(emptyLine(mixed), /renter/);
  assert.equal(notCheckedLine(answer()), "");
});

test("a copy that couldn't be saved is said in the drawer", () => {
  const [s] = sections(answer({ unsaved: "Couldn't save a copy" }));
  assert.ok(s.notes.includes("Couldn't save a copy"));
});
