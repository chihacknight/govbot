import { test } from "node:test";
import assert from "node:assert/strict";
import { ISSUES, chipText, issueLabel, definitionsChanged, mergeOurs, fromLocate, issueTag, ownOf, pickSeat, presetsOf, readMine, sameIssues, scoredKey, whatChanged, saveBlocker, seats, tagProgress } from "../src/politicians/mine.ts";

const p = (name, chamber, district, extra = {}) => ({ ocd_person: name, name, given: "", family: name, party: "Democratic", chamber, district, ...extra });

test("districts are listed in natural order with who holds them", () => {
  const people = [p("B", "lower", "10"), p("A", "lower", "2"), p("C", "lower", "12A"), p("D", "upper", "1")];
  assert.deepEqual(seats(people, "lower").map((s) => s.district), ["2", "10", "12A"]);
  assert.equal(seats(people, "lower")[0].holder, "A (Democratic)");
  const us = [p("X", "lower", "7", { state: "il" }), p("Y", "lower", "7", { state: "in" }), p("Z", "lower", "at-large", { state: "wy" })];
  assert.deepEqual(seats(us, "lower", "il").map((s) => s.holder), ["X (Democratic)"]);
});

test("saved settings: districts and clean tags only; anything else is ignored", () => {
  assert.equal(readMine(null), null);
  assert.equal(readMine("not json"), null);
  assert.equal(readMine(JSON.stringify({ state: "../x" })), null);
  const m = readMine(JSON.stringify({ state: "il", lower: "12", upper: "6", cd: 7, issues: ["housing", "Bad Tag", "renter-protections"], address: "1 Main St" }));
  assert.deepEqual(m, { state: "il", lower: "12", upper: "6", cd: "", issues: ["housing", "renter-protections"], lastViewed: undefined, scored: undefined, own: undefined, congress: undefined, presets: undefined });
  assert.ok(!("address" in m), "an address is never carried");
  const own = readMine(JSON.stringify({ state: "il", issues: ["housing", "renter-protections"], own: { "renter-protections": " Renter protections ", housing: "x", gone: "y", bad: 3 } }));
  assert.deepEqual(own.own, { "renter-protections": "Renter protections" }, "words kept only for chosen issues of one's own");
});

test("free text becomes a tag name", () => {
  assert.equal(issueTag("  Renter protections! "), "renter-protections");
  assert.equal(issueTag("Peña's bill"), "pena-s-bill");
});

test("an address lookup gives district numbers only", () => {
  const text = JSON.stringify({ state: "il", resolved_at: "2026-12-05T00:00:00Z", divisions: [
    { ocd: "ocd-division/country:us/state:il/sldl:012", kind: "sldl" },
    { ocd: "ocd-division/country:us/state:il/sldu:6", kind: "sldu" },
    { ocd: "ocd-division/country:us/state:il/cd:7", kind: "cd" },
  ] });
  assert.deepEqual(fromLocate(text), { state: "il", lower: "12", upper: "6", cd: "7" });
  assert.equal(fromLocate("nope"), null);
  // `locate --dry-run` also prints the point (once, for the ward lookup); it is passed on, not stored.
  const withPoint = JSON.stringify({ ...JSON.parse(text), point: { lat: 41.88, lon: -87.63 } });
  assert.deepEqual(fromLocate(withPoint), { state: "il", lower: "12", upper: "6", cd: "7", point: { lat: 41.88, lon: -87.63 } });
  assert.equal(readMine(JSON.stringify({ state: "il", ward: "42", issues: [] })).ward, "42");
  assert.equal(readMine(JSON.stringify({ state: "il", issues: [] })).ward, undefined);
  // Nothing found is "" (the window keeps the person's own picks and says what's missing).
  assert.deepEqual(fromLocate(JSON.stringify({ state: "ne", divisions: [{ ocd: "ocd-division/country:us/state:ne/sldu:12", kind: "sldu" }] })), { state: "ne", lower: "", upper: "12", cd: "" });
  assert.deepEqual(fromLocate(JSON.stringify({ state: "ma", divisions: [] })), { state: "ma", lower: "", upper: "", cd: "" });
});

test("a found district takes the roster's spelling", () => {
  const options = [{ district: "65A", holder: "A" }, { district: "65B", holder: "B" }];
  assert.equal(pickSeat("65b", options), "65B");
  assert.equal(pickSeat("66", options), "");
});

test("tag progress reads plainly and drops the noise", () => {
  assert.equal(tagProgress("Read 81900 lines (processed 81900, skipped 0)..."), "81,900 bill records read");
  assert.equal(tagProgress("Processed 1200 entries (matched: 3 tags)..."), "1,200 bill records checked");
  assert.match(tagProgress("Embedding files not found. Downloading all-MiniLM-L6-v2 (ONNX) to /x..."), /model/);
  assert.equal(tagProgress("✅ Tagging complete!"), "done");
  assert.equal(tagProgress("  Tags config: /x/govbot.yml"), null);
});

test("the scored setup ignores issue order; own words only for chosen issues", () => {
  assert.equal(scoredKey({ state: "il", issues: ["schools", "housing"] }), scoredKey({ state: "il", issues: ["housing", "schools"] }));
  assert.notEqual(scoredKey({ state: "il", issues: ["housing"] }), scoredKey({ state: "il", issues: ["housing", "transit"] }));
  assert.deepEqual(ownOf({ issues: ["a-b"], own: { "a-b": "A b", gone: "x" } }), { "a-b": "A b" });
  assert.equal(readMine(JSON.stringify({ state: "il", issues: [], congress: "k" })).congress, "k");
});

test("new built-in definitions mean scoring again", () => {
  const answer = { added: [], updated: [], existing: ["housing"], unknown: [], presets: "abc123def456" };
  assert.equal(presetsOf(answer), "abc123def456");
  assert.equal(definitionsChanged({ presets: "abc123def456" }, answer), false);
  assert.equal(definitionsChanged({ presets: "000000000000" }, answer), true, "the fingerprint moved");
  assert.equal(definitionsChanged({}, answer), true, "scored before fingerprints existed");
  assert.equal(definitionsChanged({ presets: "abc123def456" }, { ...answer, updated: ["housing"] }), true);
  assert.notEqual(scoredKey({ state: "il", issues: ["housing"], presets: "a" }), scoredKey({ state: "il", issues: ["housing"], presets: "b" }));
});

test("same state and issues, whatever the order or districts", () => {
  assert.ok(sameIssues({ state: "il", issues: ["schools", "housing"] }, { state: "il", issues: ["housing", "schools"] }));
  assert.ok(!sameIssues({ state: "il", issues: ["housing"] }, { state: "il", issues: ["housing", "transit"] }));
  assert.ok(!sameIssues({ state: "il", issues: ["housing"] }, { state: "oh", issues: ["housing"] }));
});

test("mergeOurs keeps each topic govbot added once, and survives a bad saved value", () => {
  assert.deepEqual(mergeOurs(null, { ours: ["housing"] }), ["housing"]);
  assert.deepEqual(mergeOurs('["housing"]', { ours: ["housing", "rent"] }), ["housing", "rent"]);
  assert.deepEqual(mergeOurs('["housing"]', { added: ["x"] }), ["housing"]);
  assert.deepEqual(mergeOurs("not json", { ours: [1, "rent"] }), ["rent"]);
});

test("the lgbtq, government and technology chips are valid topic names that a saved setup keeps", () => {
  for (const t of ["lgbtq", "government", "technology"]) {
    assert.ok(ISSUES.includes(t), t);
    assert.equal(issueTag(t), t);
  }
  assert.deepEqual(readMine(JSON.stringify({ state: "il", issues: ["lgbtq", "government", "technology"] })).issues, ["lgbtq", "government", "technology"]);
});

test("chips say LGBTQ, Government operations and Technology and AI, and the others their name", () => {
  assert.deepEqual(["lgbtq", "government", "technology", "housing"].map(issueLabel), ["LGBTQ", "Government operations", "Technology & AI", "housing"]);
  assert.deepEqual(["technology", "housing", "renter-protections"].map(chipText), ["Technology & AI", "Housing", "Renter protections"]);
});

test("saving the setup again only does what changed", () => {
  const base = { state: "il", lower: "12", upper: "6", cd: "7", ward: "42", issues: ["housing", "transit"], scored: "k" };
  assert.equal(whatChanged(base, { ...base, issues: ["transit", "housing"] }, true), "nothing");
  assert.equal(whatChanged(base, { ...base, cd: "8" }, true), "districts");
  assert.equal(whatChanged(base, { ...base, ward: undefined }, true), "districts");
  assert.equal(whatChanged(base, { ...base, issues: ["housing"] }, true), "everything");
  assert.equal(whatChanged(base, { ...base, state: "tx" }, true), "everything");
  assert.equal(whatChanged(base, base, false), "everything", "the data is not here");
  assert.equal(whatChanged({ ...base, scored: undefined }, base, true), "everything", "never scored");
  assert.equal(whatChanged(null, base, true), "everything");
});

test("the save button says why it is off, first reason first", () => {
  const ok = { stateName: "Illinois", state: "il", editing: false, changed: true, rosterBusy: false, rosterReady: true, rosterError: false, seats: { lower: 118, upper: 59, cd: 17 }, picked: { lower: true, upper: true, cd: true }, issues: 2 };
  const why = (x) => saveBlocker({ ...ok, ...x });
  assert.equal(why({}), "");
  assert.equal(why({ state: "" }), "Choose where you live.");
  assert.equal(why({ rosterBusy: true, rosterReady: false }), "Loading the list of Illinois's seats…");
  assert.equal(why({ rosterReady: false }), "Loading the list of Illinois's seats…", "before the list starts loading");
  assert.match(why({ rosterReady: false, rosterError: true }), /^Couldn't load Illinois's seats\. Try again/);
  assert.equal(why({ picked: { lower: true, upper: false, cd: false } }), "Pick your State Senate district.");
  assert.equal(why({ seats: { lower: 0, upper: 0, cd: 17 }, picked: { lower: false, upper: false, cd: true } }), "", "a chamber with no seats isn't asked for");
  assert.equal(why({ issues: 0 }), "Choose at least one issue.");
  assert.equal(why({ editing: true, changed: false }), "No changes yet.", "editing with nothing changed, even when the list failed");
  assert.equal(why({ editing: true, changed: false, rosterError: true, rosterReady: false }), "No changes yet.");
  assert.equal(why({ editing: true, changed: true }), "");
  assert.equal(why({ editing: true, changed: true, placeSaved: true, rosterReady: false, rosterError: true }), "", "an issue-only change needs no seat list");
  assert.equal(why({ editing: true, changed: true, placeSaved: true, rosterReady: false, rosterError: true, issues: 0 }), "Choose at least one issue.");
  assert.match(why({ editing: true, changed: true, placeSaved: false, rosterReady: false, rosterError: true }), /Couldn't load/, "a new place still needs it");
});

test("a place alone says what it still needs, never an issue", async () => {
  const { placeBlocker } = await import("../src/politicians/mine.ts");
  const ok = { stateName: "Illinois", state: "il", rosterBusy: false, rosterReady: true, rosterError: false, seats: { lower: 118, upper: 59, cd: 17 }, picked: { lower: true, upper: true, cd: true } };
  assert.equal(placeBlocker(ok), "");
  assert.equal(placeBlocker({ ...ok, state: "" }), "Choose where you live.");
  assert.equal(placeBlocker({ ...ok, picked: { lower: true, upper: true, cd: false } }), "Pick your U.S. House district.");
});
