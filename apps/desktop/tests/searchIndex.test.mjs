import { test } from "node:test";
import assert from "node:assert/strict";
import { describeLine, percent, searchableFor, summarize } from "../src/searchIndex.ts";

const repo = (name, jurisdiction, bills) => ({ repo: name, jurisdiction, bills });
const ready = (done, docs, passages = docs) => ({ index: "ready", bills: 10, passages, vectors: { done, docs } });
const status = (repos, extra = {}) => ({
  cli: { running: false, repos },
  app_running: false,
  paused: false,
  line: "",
  failed: null,
  error: null,
  ...extra,
});
const NAMES = { il: "Illinois", usa: "Congress", wy: "Wyoming", gu: "Guam" };
const names = (c) => NAMES[c] ?? c;

test("a state is searchable once every repo with text has its meaning index", () => {
  const s = status([repo("il-104th", "il", ready(5, 5)), repo("il-legislation", "il", ready(3, 3))]);
  assert.deepEqual(searchableFor(s, "il"), { state: "ready", text: "Searchable by Claude" });
});

test("words first, meaning as it comes", () => {
  const s = status([repo("usa-legislation", "usa", ready(43008, 501540))]);
  assert.deepEqual(searchableFor(s, "usa"), { state: "words", text: "Searchable by words; by meaning when finished (8%)" });
  const none = status([repo("wy-legislation", "wy", { index: "ready", bills: 3, passages: 9, vectors: null })]);
  assert.deepEqual(searchableFor(none, "wy"), { state: "words", text: "Searchable by words" });
});

test("missing or unreadable is not searchable, and says so", () => {
  const s = status([repo("il-104th", "il", { index: "missing" }), repo("il-legislation", "il", ready(3, 3))]);
  assert.equal(searchableFor(s, "il")?.state, "no");
  assert.equal(searchableFor(status([repo("il-104th", "il", { index: "unreadable" })]), "il")?.state, "broken");
});

test("a repo with no bill text needs no meaning index", () => {
  const s = status([repo("gu-legislation", "gu", { index: "ready", bills: 40, passages: 0, vectors: null })]);
  assert.deepEqual(searchableFor(s, "gu"), { state: "ready", text: "No bill text to search yet" });
  assert.equal(searchableFor(s, "il"), null, "a state with no repos listed");
});

test("an outdated index still searches, and says the newest bills aren't in it", () => {
  const s = status([repo("il-104th", "il", { ...ready(5, 5), index: "outdated" })]);
  assert.equal(searchableFor(s, "il")?.text, "Searchable by Claude; newest bills not yet");
});

test("percent never rounds a partial index to 0% or 100%", () => {
  assert.equal(percent(1, 1000), "under 1%");
  assert.equal(percent(999, 1000), "99%");
  assert.equal(percent(500, 1000), "50%");
});

test("the job's lines in words", () => {
  const nameOf = (r) => ({ "il-legislation": "Illinois" })[r] ?? r;
  assert.equal(
    describeLine("  il-legislation vectors: 1200 of 314275 (40%), 81/s, about 35 min left", nameOf),
    "Illinois: understanding meaning, 40% (about 35 min left)",
  );
  assert.equal(describeLine("  il-legislation vectors: 314275 of 314275 (100%), 81/s, about 0 min left", nameOf), "Illinois: understanding meaning, 100% (almost done)");
  assert.equal(describeLine("Indexing bill text in il-legislation...", nameOf), "Illinois: reading the bills");
  assert.equal(describeLine("Starting…", nameOf), "Starting…");
  assert.equal(describeLine("  il-legislation: built (12100 bills, 302175 passages, 41.2 s)", nameOf), "Working…");
});

test("the Data line: running, paused, failed, done, and nothing downloaded", () => {
  const repos = [repo("il-legislation", "il", ready(5, 10)), repo("wy-legislation", "wy", ready(3, 3))];
  const running = summarize(status(repos, { app_running: true, line: "  il-legislation vectors: 5 of 10 (50%), 1/s, about 1 min left" }), names);
  // The announced text stays put while the progress moves beside it.
  assert.deepEqual(running, { text: "Making bills searchable for Claude.", detail: "Illinois: understanding meaning, 50% (about 1 min left)", action: "stop", tone: "" });

  assert.deepEqual(summarize(status(repos, { paused: true }), names), { text: "Making bills searchable is paused.", detail: "", action: "resume", tone: "" });
  assert.equal(summarize(status(repos), names)?.text, "Not searchable yet: Illinois.");
  assert.equal(summarize(status(repos), names)?.action, "resume");

  const failed = summarize(status(repos, { failed: "Indexing bill text in il-legislation...\nError: disk full" }), names);
  assert.deepEqual(failed, { text: "Making bills searchable stopped with an error: Error: disk full", detail: "", action: "resume", tone: "warn" });

  const outside = summarize({ ...status(repos), cli: { running: true, repos } }, names);
  assert.equal(outside?.action, null, "a job this app didn't start isn't the app's to stop");

  assert.deepEqual(summarize(status([repos[1]]), names), { text: "Claude can search the text of every downloaded bill.", detail: "", action: null, tone: "" });
  assert.equal(summarize(status([]), names), null);
  assert.equal(summarize(status([], { error: "govbot: not found" }), names)?.tone, "warn");
});
