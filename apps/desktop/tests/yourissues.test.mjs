import test from "node:test";
import assert from "node:assert/strict";
import { issueView, splitKeywords, savedIssues } from "../src/settings/yourIssues.ts";

const preset = { slug: "housing", label: "Housing", description: "Rent and homes", include_keywords: ["rent", "tenant"], exclude_keywords: ["bonds"], threshold: 0.4 };

test("a built-in issue reads from its preset", () => {
  const v = issueView("housing", preset, undefined, null);
  assert.deepEqual([v.kind, v.include, v.exclude, v.threshold, v.tuned], ["builtin", ["rent", "tenant"], ["bonds"], 0.4, false]);
});

test("a saved definition wins and is marked changed", () => {
  const v = issueView("housing", preset, undefined, { tuned: true, definition: { description: "Homes", include_keywords: ["rent", "eviction"], exclude_keywords: [], threshold: 0.5 } });
  assert.deepEqual([v.description, v.include, v.exclude, v.threshold, v.tuned], ["Homes", ["rent", "eviction"], [], 0.5, true]);
});

test("an issue in the person's own words keeps them", () => {
  const v = issueView("renter-protections", undefined, "rules for renters", { definition: { include_keywords: ["landlord"] } });
  assert.deepEqual([v.kind, v.own, v.include, v.label], ["own", "rules for renters", ["landlord"], "Renter protections"]);
});

test("an unknown issue with nothing saved is empty, not a crash", () => {
  const v = issueView("x-y", undefined, undefined, null);
  assert.deepEqual([v.kind, v.include, v.threshold], ["unknown", [], null]);
});

test("long keyword lists fold, short ones don't", () => {
  const list = Array.from({ length: 40 }, (_, i) => `k${i}`);
  assert.equal(splitKeywords(list).head.length, 25);
  assert.equal(splitKeywords(list).rest.length, 15);
  assert.equal(splitKeywords(list.slice(0, 28)).rest.length, 0);
});

test("saved issues come from the saved setup", () => {
  assert.equal(savedIssues(null), null);
  const s = savedIssues(JSON.stringify({ state: "il", issues: ["housing", "renter-protections"], own: { "renter-protections": "renters" } }));
  assert.deepEqual([s.state, s.issues, s.own], ["il", ["housing", "renter-protections"], { "renter-protections": "renters" }]);
});
