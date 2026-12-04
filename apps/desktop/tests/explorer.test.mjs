// `npm test`: the Explorer's filters, matching and sort (src/explorer/explorer.ts).
// Node 22.18+ runs the .ts module directly (type stripping), so no test framework is needed.
import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import {
  index,
  filter,
  parseQuery,
  exactFirst,
  sort,
  nextSort,
  dateBounds,
  topicCoverage,
  formatDay,
  isWebUrl,
  chamberLabel,
  NO_FILTERS,
  DEFAULT_SORT,
  flagFile,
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

test("every word must appear, in any field and any order", () => {
  assert.deepEqual(ids(filter(ix, { ...NO_FILTERS, q: "doe housing" }, today)), ["SB 813"]);
  assert.deepEqual(ids(filter(ix, { ...NO_FILTERS, q: "housing roe" }, today)), []);
  // A word matches ignoring punctuation too.
  const obrien = index([row({ id: "HB 1", sponsors: ["Pat O'Brien"] })]);
  assert.equal(filter(obrien, { ...NO_FILTERS, q: "obrien" }, today).length, 1);
});

test("a bill number matches bill numbers only, the exact one first", () => {
  assert.deepEqual(parseQuery("HB 304"), { kind: "bill", id: "hb304", words: ["hb", "304"] });
  assert.deepEqual(parseQuery("sb813"), { kind: "bill", id: "sb813", words: ["sb813"] });
  assert.equal(parseQuery("harmon housing").kind, "words");
  const many = [
    row({ id: "HB3043", latest_action: "2026-05-01" }),
    row({ id: "HB304", latest_action: "2025-01-01" }),
    row({ id: "HB1304", title: "Amends HB304", latest_action: "2026-06-01" }),
  ];
  const mix = index(many);
  const f = { ...NO_FILTERS, q: "hb 304" };
  const hit = filter(mix, f, today);
  // HB1304 mentions HB304 in its title, but a bill-number search is about numbers.
  assert.deepEqual(hit.map((i) => many[i].id), ["HB3043", "HB304"]);
  const ordered = exactFirst(mix, sort(many, hit, DEFAULT_SORT), parseQuery(f.q));
  assert.deepEqual(ordered.map((i) => many[i].id), ["HB304", "HB3043"]);
});

test("bill numbers ignore leading zeros (Wyoming's HB0001)", () => {
  const wy = [row({ id: "HB0001" }), row({ id: "HB0010" }), row({ id: "SF0001" })];
  const wix = index(wy);
  const find = (q) => filter(wix, { ...NO_FILTERS, q }, today).map((i) => wy[i].id);
  assert.deepEqual(find("hb 1"), ["HB0001", "HB0010"]);
  assert.deepEqual(find("HB0001"), ["HB0001", "HB0010"], "a prefix, as typed; the exact one is put first");
  assert.deepEqual(exactFirst(wix, filter(wix, { ...NO_FILTERS, q: "hb 1" }, today), parseQuery("hb 1")).map((i) => wy[i].id)[0], "HB0001");
});

test("a bill-shaped word that matches no bill number is searched as words", () => {
  const r = [row({ id: "HB 5", title: "COVID19 relief" }), row({ id: "SB 9", title: "K12 funding" })];
  const rix = index(r);
  assert.deepEqual(filter(rix, { ...NO_FILTERS, q: "covid19" }, today).map((i) => r[i].id), ["HB 5"]);
  assert.deepEqual(filter(rix, { ...NO_FILTERS, q: "k12" }, today).map((i) => r[i].id), ["SB 9"]);
  // A real bill number still wins over a title that mentions it.
  assert.deepEqual(filter(rix, { ...NO_FILTERS, q: "sb 9" }, today).map((i) => r[i].id), ["SB 9"]);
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
  // Two topics over the same session count its bills once, checked as far as both got.
  const two = [
    { topic: "housing", sessions: [{ session: "104th", bills: 100, scored: 30 }] },
    { topic: "budget", sessions: [{ session: "104th", bills: 100, scored: 100 }] },
  ];
  assert.deepEqual(topicCoverage(two, ["housing", "budget"], ""), { checked: 30, bills: 100, unknown: false });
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

test("flags: Congress uses the US flag, DC's is an SVG, and every state on the map has one", () => {
  assert.equal(flagFile("usa"), "us.png");
  assert.equal(flagFile("dc"), "dc.svg");
  assert.equal(flagFile("il"), "il.png");
  const dir = new URL("../../../docs/src/dashboard/flags/", import.meta.url);
  const states = "ak al ar az ca co ct dc de fl ga hi ia id il in ks ky la ma md me mi mn mo ms mt nc nd ne nh nj nm nv ny oh ok or pa ri sc sd tn tx ut va vt wa wi wv wy".split(" ");
  assert.equal(states.length, 51);
  for (const code of [...states, "usa", "pr", "gu", "vi", "mp"]) {
    assert.ok(existsSync(new URL(flagFile(code), dir)), code);
  }
});
