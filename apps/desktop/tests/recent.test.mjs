import { test } from "node:test";
import assert from "node:assert/strict";
import { passedChamber, kindOf, recent } from "../src/explorer/recent.ts";

const row = (state, id, extra = {}) => ({ state, session: "2025", id, bill: id.replace(/\s/g, ""), title: `${id} title`, sponsors: [], path: "p", ...extra });
const TODAY = "2026-12-04";

test("passage by a whole chamber, not by a committee or a failed vote", () => {
  for (const yes of ["Third Reading - Short Debate - Passed", "Passed Both Houses", "Senate concurred", "Resolution adopted"])
    assert.equal(passedChamber(yes), true, yes);
  for (const no of ["Committee do pass", "Passed committee", "Motion to pass failed", "Not passed", "Postponed", "Referred to Rules", undefined])
    assert.equal(passedChamber(no), false, String(no));
});

test("one kind per bill: law beats passed beats new, and only inside the window", () => {
  const from = "2026-11-27";
  assert.equal(kindOf(row("il", "HB 1", { latest_action: "2026-12-01", latest_action_desc: "Public Act 104-0001", introduced: "2026-12-01" }), from, TODAY), "law");
  assert.equal(kindOf(row("il", "HB 2", { latest_action: "2026-12-01", latest_action_desc: "Passed Both Houses", introduced: "2026-12-01" }), from, TODAY), "passed");
  assert.equal(kindOf(row("il", "HB 3", { latest_action: "2026-12-02", latest_action_desc: "Referred to Rules", introduced: "2026-12-02" }), from, TODAY), "new");
  assert.equal(kindOf(row("il", "HB 4", { latest_action: "2026-12-02", latest_action_desc: "Referred to Rules", introduced: "2026-01-02" }), from, TODAY), null, "old bill, nothing special");
  assert.equal(kindOf(row("il", "HB 5", { latest_action: "2026-10-01", latest_action_desc: "Public Act 1" }), from, TODAY), null, "too long ago");
  assert.equal(kindOf(row("il", "HB 6", { latest_action: "2026-12-09", latest_action_desc: "Public Act 1" }), from, TODAY), null, "not yet (future-dated)");
  assert.equal(kindOf(row("il", "HB 7", {}), from, TODAY), null, "no dates at all");
});

test("newest first within each kind, counts cover everything, the list is cut", () => {
  const rows = [
    row("il", "HB 1", { latest_action: "2026-12-01", latest_action_desc: "Passed Both Houses" }),
    row("wy", "HB 2", { latest_action: "2026-12-03", latest_action_desc: "Passed the Senate" }),
    row("il", "HB 3", { latest_action: "2026-12-03", latest_action_desc: "Passed the House" }),
    row("il", "SB 4", { latest_action: "2026-12-02", latest_action_desc: "Governor Approved", introduced: "2026-01-01" }),
    row("wy", "HB 9", { introduced: "2026-12-04", latest_action: "2026-12-04", latest_action_desc: "Introduced" }),
  ];
  const r = recent(rows, TODAY, 7, 2);
  const g = Object.fromEntries(r.groups.map((x) => [x.kind, x]));
  assert.deepEqual(g.law.rows.map((x) => x.id), ["SB 4"]);
  assert.equal(g.passed.total, 3);
  assert.deepEqual(g.passed.rows.map((x) => x.id), ["HB 2", "HB 3"], "same day keeps catalog order; cut to 2");
  assert.deepEqual(g.new.rows.map((x) => x.id), ["HB 9"]);
  assert.equal(r.total, 5);
  assert.equal(recent(rows, TODAY, 0).total, 1, "today only: HB 9");
});
