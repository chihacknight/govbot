// `npm test`: the Explorer's filters, matching and sort (src/explorer/explorer.ts).
// Node 22.18+ runs the .ts module directly (type stripping), so no test framework is needed.
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  index,
  filter,
  sort,
  nextSort,
  dateBounds,
  topicCoverage,
  formatDay,
  isWebUrl,
  chamberLabel,
  NO_FILTERS,
  DEFAULT_SORT,
} from "../src/explorer/explorer.ts";

const row = (over) => ({ state: "il", session: "104th", bill: "", sponsors: [], path: "", title: "", ...over });
const rows = [
  row({ id: "SB 813", title: "Housing Act", sponsors: ["Jane Doe"], chamber: "upper", latest_action: "2026-03-01", tags: ["housing"] }),
  row({ id: "HB 10", title: "Budget", sponsors: ["John Roe"], chamber: "lower", latest_action: "2026-03-20" }),
  row({ id: "HB 2", title: "Schools", sponsors: [], chamber: "lower", session: "103rd" }),
];
const ix = index(rows);
const today = "2026-03-27";
const ids = (idx) => idx.map((i) => rows[i].id);

test("search matches id, title and sponsors, ignoring case and punctuation", () => {
  assert.deepEqual(ids(filter(ix, { ...NO_FILTERS, q: "sb813" }, today)), ["SB 813"]);
  assert.deepEqual(ids(filter(ix, { ...NO_FILTERS, q: "HOUSING" }, today)), ["SB 813"]);
  assert.deepEqual(ids(filter(ix, { ...NO_FILTERS, q: "roe" }, today)), ["HB 10"]);
  assert.deepEqual(ids(filter(ix, { ...NO_FILTERS, q: "   " }, today)).length, 3);
});

test("session, chamber and topic filters", () => {
  assert.deepEqual(ids(filter(ix, { ...NO_FILTERS, session: "103rd" }, today)), ["HB 2"]);
  assert.deepEqual(ids(filter(ix, { ...NO_FILTERS, chamber: "lower" }, today)), ["HB 10", "HB 2"]);
  assert.deepEqual(ids(filter(ix, { ...NO_FILTERS, topics: ["housing", "budget"] }, today)), ["SB 813"]);
});

test("date presets count back from today, and leave out bills with no action", () => {
  assert.deepEqual(dateBounds({ ...NO_FILTERS, range: "7d" }, today), { from: "2026-03-20", to: "" });
  assert.deepEqual(ids(filter(ix, { ...NO_FILTERS, range: "7d" }, today)), ["HB 10"]);
  assert.deepEqual(ids(filter(ix, { ...NO_FILTERS, range: "30d" }, today)), ["SB 813", "HB 10"]);
  const custom = { ...NO_FILTERS, range: "custom", from: "2026-03-01", to: "2026-03-01" };
  assert.deepEqual(ids(filter(ix, custom, today)), ["SB 813"]);
});

test("sort: newest first by default, empty values last, bill numbers in numeric order", () => {
  const all = [0, 1, 2];
  assert.deepEqual(ids(sort(rows, all, DEFAULT_SORT)), ["HB 10", "SB 813", "HB 2"]);
  assert.deepEqual(ids(sort(rows, all, { key: "latest_action", dir: 1 })), ["SB 813", "HB 10", "HB 2"]);
  assert.deepEqual(ids(sort(rows, all, { key: "id", dir: 1 })), ["HB 2", "HB 10", "SB 813"]);
  assert.deepEqual(ids(sort(rows, all, { key: "id", dir: -1 })), ["SB 813", "HB 10", "HB 2"]);
});

test("clicking a column", () => {
  assert.deepEqual(nextSort(DEFAULT_SORT, "latest_action"), { key: "latest_action", dir: 1 });
  assert.deepEqual(nextSort(DEFAULT_SORT, "title"), { key: "title", dir: 1 });
  assert.deepEqual(nextSort({ key: "title", dir: 1 }, "latest_action"), { key: "latest_action", dir: -1 });
});

test("topic coverage: says how much was checked, or that it is unknown", () => {
  const topics = [
    { topic: "housing", sessions: [{ session: "104th", bills: 100, scored: 30 }, { session: "103rd", bills: 50, scored: 50 }] },
    { topic: "budget", sessions: [{ session: "104th", bills: 100, scored: null }] },
  ];
  assert.equal(topicCoverage(topics, [], ""), null);
  assert.deepEqual(topicCoverage(topics, ["housing"], ""), { checked: 80, bills: 150, unknown: false });
  assert.equal(topicCoverage(topics, ["housing"], "103rd"), null);
  assert.equal(topicCoverage(topics, ["budget"], "").unknown, true);
});

test("formatting and links", () => {
  assert.equal(formatDay("2026-03-27"), "Mar 27, 2026");
  assert.equal(formatDay(undefined), "");
  assert.equal(chamberLabel("upper"), "Senate");
  assert.equal(chamberLabel("council"), "Council");
  assert.equal(isWebUrl("https://ilga.gov/x"), true);
  assert.equal(isWebUrl("javascript:alert(1)"), false);
  assert.equal(isWebUrl(undefined), false);
});
