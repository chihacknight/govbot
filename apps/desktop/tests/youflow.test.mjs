import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { congressReaudit, setupBase, withIssues, withPlace, wizardStays } from "../src/settings/youFlow.ts";
import { scoredKey } from "../src/politicians/mine.ts";

const base = { state: "il", lower: "11", upper: "6", cd: "5", ward: "44", issues: ["housing", "transit"], presets: "p" };

test("Congress done: the cards are read again once, even when the key was saved already", () => {
  const key = scoredKey(base);
  assert.equal(congressReaudit(base, { phase: "done", key }, ""), true);
  // The blocker: something saved `congress` before the job said done; the audit must still run.
  assert.equal(congressReaudit({ ...base, congress: key }, { phase: "done", key }, ""), true);
  assert.equal(congressReaudit(base, { phase: "done", key }, key), false, "once per key");
  assert.equal(congressReaudit(base, { phase: "tagging", key }, ""), false);
  assert.equal(congressReaudit(base, { phase: "done", key: "older" }, ""), false, "a job for an older setup");
  assert.equal(congressReaudit(null, { phase: "done", key }, ""), false);
});

test("Congress's job leaves the saved setup to For You", () => {
  // The job writing `congress` into the setup itself is what hid the re-audit.
  const src = readFileSync(new URL("../src/politicians/congress.svelte.ts", import.meta.url), "utf8");
  assert.doesNotMatch(src, /saveMine|localStorage\.setItem/);
});

test("the wizard ends when Settings is left or opened at a section", () => {
  assert.equal(wizardStays({ wizard: true, screen: "settings" }), true);
  assert.equal(wizardStays({ wizard: true, screen: "settings", target: "top" }), true);
  assert.equal(wizardStays({ wizard: true, screen: "explorer" }), false, "a header tab");
  assert.equal(wizardStays({ wizard: true, screen: "home" }), false);
  assert.equal(wizardStays({ wizard: true, screen: "settings", target: "data" }), false, "Explore's Download");
  assert.equal(wizardStays({ wizard: true, screen: "settings", target: "claude" }), false);
  assert.equal(wizardStays({ wizard: false, screen: "settings" }), false);
});

test("two saves in a row in Settings > You keep both", () => {
  const saved = { ...base, own: { "renter-rights": "renter rights" } };
  // Save issues: For You starts getting the data for it (the working setup)...
  const first = withIssues(setupBase(null, saved), ["housing", "policing", "renter-rights"], saved.own);
  // ...then save a new place before it finishes: built on the working setup, not the saved one.
  const second = withPlace(setupBase(first, saved), { state: "il", lower: "12", upper: "6", cd: "7" });
  assert.deepEqual(second.issues, ["housing", "policing", "renter-rights"]);
  assert.deepEqual([second.lower, second.cd, second.ward], ["12", "7", undefined]);
  assert.deepEqual(second.own, { "renter-rights": "renter rights" });
  assert.equal(setupBase(null, saved), saved);
});

test("issues dropped take their words with them", () => {
  const next = withIssues({ ...base, own: { "renter-rights": "renter rights" } }, ["housing"], undefined);
  assert.equal(next.own, undefined);
  assert.deepEqual(withIssues(base, ["housing", "my-thing"], { "my-thing": "my thing" }).own, { "my-thing": "my thing" });
});
