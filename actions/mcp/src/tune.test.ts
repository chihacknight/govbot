import assert from "node:assert/strict";
import { test } from "node:test";

import { chmodSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { cacheDir, measure, parseScores, pickSample, toJudge, wholeState, type ScoredBill } from "./tune.js";

const v = (score: number, match: boolean, excluded_by: string[] = []) => ({ score, match, keywords: match ? ["rent"] : [], excluded_by });

function bill(id: string, split: "train" | "heldout", now: [number, boolean], proposed?: [number, boolean], excluded: string[] = []): ScoredBill {
  return { id, title: `Bill ${id}`, identifier: id.toUpperCase(), url: `https://example.org/${id}`, split, current: v(now[0], now[1], excluded), proposed: proposed && v(proposed[0], proposed[1]) };
}

test("a sample uses train bills only, each once, in its groups", () => {
  const rows = [
    bill("a", "train", [0.9, true]),
    bill("b", "train", [0.72, true]),
    bill("c", "train", [0.7, false]),
    bill("d", "train", [0.2, false]),
    bill("e", "train", [0, false], undefined, ["commend*"]),
    bill("h", "heldout", [0.95, true]),
  ];
  const s = pickSample(rows, 1);
  assert.deepEqual(s.counts, { bills: 6, train: 5, matched_train: 2, matched_all: 3 });
  assert.deepEqual(s.strongest.map((r) => r.id), ["a"]);
  assert.deepEqual(s.weakest.map((r) => r.id), ["b"]);
  assert.deepEqual(s.near_misses.map((r) => r.id), ["c"]);
  assert.deepEqual(s.excluded.map((r) => r.id), ["e"]);
  const all = [s.strongest, s.weakest, s.near_misses, s.excluded].flat().map((r) => r.id);
  assert.ok(!all.includes("h"), "held-out bills are never shown in the sample");
  // With room for everything, a bill still appears in one group only.
  const big = pickSample(rows, 10);
  const ids = [big.strongest, big.weakest, big.near_misses, big.excluded].flat().map((r) => r.id);
  assert.equal(new Set(ids).size, ids.length);
});

test("bills to judge are held out, cover both definitions, and carry no verdicts", () => {
  const rows = [
    bill("t1", "train", [0.9, true], [0.9, true]),
    bill("both", "heldout", [0.9, true], [0.9, true]),
    bill("now", "heldout", [0.8, true], [0.1, false]),
    bill("new", "heldout", [0.1, false], [0.8, true]),
    bill("miss", "heldout", [0.6, false], [0.65, false]),
    bill("far", "heldout", [0.1, false], [0.1, false]),
  ];
  const picked = toJudge(rows, 1);
  assert.deepEqual(picked.map((r) => r.id).sort(), ["both", "miss", "new", "now"]);
  // Same input, same order (the second call must line up with the first).
  assert.deepEqual(toJudge([...rows].reverse(), 1).map((r) => r.id), picked.map((r) => r.id));
});

test("precision and recall come from the labels, with the bills that change", () => {
  const judged = [
    bill("both", "heldout", [0.9, true], [0.9, true]),
    bill("fp", "heldout", [0.8, true], [0.1, false]),
    bill("found", "heldout", [0.1, false], [0.8, true]),
    bill("lost", "heldout", [0.8, true], [0.1, false]),
  ];
  const r = measure(judged, [
    { id: "both", about_topic: true },
    { id: "fp", about_topic: false, reason: "a car rental bill" },
    { id: "found", about_topic: true, reason: "eviction notices" },
    { id: "lost", about_topic: true },
  ]);
  assert.equal(r.judged, 4);
  assert.deepEqual([r.current.precision, r.current.recall], [0.667, 0.667]);
  assert.deepEqual([r.proposed.precision, r.proposed.recall], [1, 0.667]);
  assert.equal(r.changes.length, 3);
  assert.equal(r.fixed, 2);
  assert.equal(r.broken, 1);
  assert.equal(r.changes.find((c) => c.id === "fp")?.reason, "a car rental bill");
  const partial = measure(judged, [{ id: "both", about_topic: true }]);
  assert.deepEqual(partial.not_judged, ["fp", "found", "lost"]);
  assert.equal(measure(judged, []).current.precision, null);
});

test("whole-state counts cover every bill, train and held-out, for both definitions", () => {
  const rows = [
    bill("a", "train", [0.9, true], [0.9, true]),
    bill("b", "heldout", [0.8, true], [0.1, false]),
    bill("c", "heldout", [0.1, false], [0.8, true]),
    bill("d", "train", [0.1, false], [0.8, true]),
    bill("e", "train", [0.1, false]),
  ];
  assert.deepEqual(wholeState(rows), { bills: 5, matched_now: 2, matched_proposed: 3 });
});

test("the CLI's score lines parse", () => {
  const line = JSON.stringify({ id: "x", title: "T", split: "train", current: { score: 0.72, match: true, keywords: ["rent"], excluded_by: [] } });
  assert.equal(parseScores(`${line}\n\n${line}\n`).length, 2);
});

test("the score cache is this user's own folder, and one others can write to is not used", { skip: process.getuid === undefined }, () => {
  const root = mkdtempSync(join(tmpdir(), "tune-cache-test-"));
  const before = process.env.TMPDIR;
  process.env.TMPDIR = root;
  try {
    const dir = cacheDir();
    assert.equal(dir, join(root, `govbot-tune-${process.getuid!()}`));
    chmodSync(dir!, 0o777);
    assert.equal(cacheDir(), null);
  } finally {
    if (before === undefined) delete process.env.TMPDIR;
    else process.env.TMPDIR = before;
    rmSync(root, { recursive: true, force: true });
  }
});
