import { test } from "node:test";
import assert from "node:assert/strict";
import { billsLine, heading, moveText, newer, qualityLine, runKey, took, wordChanges, worse } from "../src/home/improveRun.ts";

const proposal = {
  definition: { include_keywords: ["rent", "tenant", "Landlord"], exclude_keywords: ["rental car", "car rental"], threshold: 0.7 },
  current: { include_keywords: ["rent", "tenant", "eviction"], exclude_keywords: ["rental car"], threshold: 0.72 },
  summary: "",
  before: 412,
  after: 1388,
  bills: 9120,
  precision_before: 0.7,
  precision_after: 0.9,
  recall_before: 0.8,
  recall_after: null,
  judged: 40,
  changes: [],
  changed: 0,
};

test("the numbers read plainly, with the place and both sides", () => {
  assert.equal(billsLine(proposal, "Illinois"), "412 → 1,388 of 9,120 Illinois bills");
  assert.equal(billsLine({ ...proposal, after: null }, "Illinois"), null);
  assert.equal(qualityLine(proposal), "Precision 70% → 90%, recall 80% → n/a, on 40 bills Claude judged");
});

test("the proposal's words are compared with the definition in use, case aside", () => {
  assert.deepEqual(wordChanges(proposal.current, proposal.definition), {
    added: ["landlord"],
    removed: ["eviction"],
    excludeAdded: ["car rental"],
    excludeRemoved: [],
    threshold: { from: 0.72, to: 0.7 },
  });
  // Unknown current definition: everything counts as added, no threshold change claimed.
  assert.equal(wordChanges(null, proposal.definition).added.length, 3);
  assert.equal(wordChanges(null, proposal.definition).threshold, null);
});

test("a changed bill says which way it moves", () => {
  assert.equal(moveText({ now: true, proposed: false }), "Counted now, would be left out");
  assert.equal(moveText({ now: false, proposed: true }), "Missed now, would be counted");
});

test("of two copies of a run the later change wins, and a new run replaces an old one", () => {
  const a = { started: 1, rev: 5 };
  assert.equal(newer(undefined, a), true);
  assert.equal(newer(a, { started: 1, rev: 4 }), false);
  assert.equal(newer(a, { started: 1, rev: 6 }), true);
  assert.equal(newer(a, { started: 2, rev: 0 }), true);
  assert.equal(runKey("housing", "il"), "housing:il");
});

test("headings and times", () => {
  const r = { label: "Housing", status: "running" };
  assert.equal(heading(r, "Illinois"), "Claude Code is improving Housing in Illinois");
  assert.equal(heading({ ...r, status: "proposal" }, "Illinois"), "A better definition for Housing in Illinois");
  assert.equal(took(45_000), "45 s");
  assert.equal(took(8 * 60_000 + 10_000), "8 min");
});

test("a proposal worse by Claude's own judgements is called out", () => {
  const p = (pb, pa, rb, ra) => ({ precision_before: pb, precision_after: pa, recall_before: rb, recall_after: ra });
  assert.equal(worse(p(1, 0.83, 0.9, 0.79)), true);
  assert.equal(worse(p(0.7, 0.9, 0.8, 0.85)), false);
  assert.equal(worse(p(0.9, 0.8, 0.7, 0.9)), false, "a trade-off is the person's call");
  assert.equal(worse(p(0.9, 0.9, 0.9, 0.8)), true);
  assert.equal(worse(p(null, 0.9, 0.9, 0.8)), false);
});
