// `npm test`: cross-state search (src/explorer/search.ts). Node 22.18+ runs .ts directly.
import { test } from "node:test";
import assert from "node:assert/strict";
import { indexAll, searchAll } from "../src/explorer/search.ts";

const row = (state, id, title, extra = {}) => ({ state, session: "2025", id, bill: id.replace(/\s/g, ""), title, sponsors: [], path: "p", ...extra });
const ix = indexAll([
  { name: "Illinois", rows: [row("il", "SB 813", "Rent control", { sponsors: ["Jane Doe"], tags: ["housing"], latest_action: "2026-03-01" }), row("il", "HB 1", "Budget", { latest_action: "2026-05-01" })] },
  { name: "Wyoming", rows: [row("wy", "HB0001", "Rent stabilisation study", { tags: ["housing"], latest_action: "2026-04-01" })] },
]);

test("cross-state search needs every word and puts the newest first", () => {
  const f = searchAll(ix, "rent");
  assert.deepEqual(f.rows.map((r) => `${r.state}:${r.id}`), ["wy:HB0001", "il:SB 813"]);
  assert.equal(f.total, 2);
  assert.deepEqual(f.byState, { wy: 1, il: 1 });
  assert.deepEqual(searchAll(ix, "rent doe").rows.map((r) => r.id), ["SB 813"]);
  assert.deepEqual(searchAll(ix, "HOUSING illinois").rows.map((r) => r.id), ["SB 813"], "topic and state name, any case");
});

test("an id matches with or without its space, and nothing typed finds nothing", () => {
  assert.deepEqual(searchAll(ix, "sb813").rows.map((r) => r.id), ["SB 813"]);
  assert.deepEqual(searchAll(ix, "hb1").rows.map((r) => r.id), ["HB 1", "HB0001"], "leading zeros don't count: Wyoming's HB0001 is HB 1");
  assert.equal(searchAll(ix, "   ").total, 0);
  assert.equal(searchAll(ix, "zebra").total, 0);
  assert.equal(searchAll(ix, "!!!").total, 0, "punctuation alone finds nothing");
});

test("the limit cuts the list, not the count", () => {
  const f = searchAll(ix, "rent", 1);
  assert.equal(f.rows.length, 1);
  assert.equal(f.total, 2);
});

test("when the list is cut, every state keeps its newest matches", () => {
  const many = indexAll([
    { name: "Illinois", rows: Array.from({ length: 30 }, (_, i) => row("il", `HB ${i}`, "Act", { latest_action: `2026-06-${String(30 - i).padStart(2, "0")}` })) },
    { name: "Wyoming", rows: Array.from({ length: 3 }, (_, i) => row("wy", `HB ${i}`, "Act", { latest_action: `2025-01-0${i + 1}` })) },
  ]);
  const f = searchAll(many, "act", 12, 4);
  assert.equal(f.total, 33);
  assert.equal(f.rows.length, 12);
  assert.equal(f.rows.filter((r) => r.state === "wy").length, 3, "all three Wyoming bills are shown");
  assert.equal(f.rows.filter((r) => r.state === "il").length, 9);
  const il = f.rows.filter((r) => r.state === "il").map((r) => r.latest_action);
  assert.deepEqual(il, [...il].sort().reverse(), "newest first within a state");
  assert.deepEqual(f.rows.map((r) => r.latest_action), [...f.rows.map((r) => r.latest_action)].sort().reverse(), "still newest first overall");
});

test("a bill number in the cross-state box finds that bill first, in every state", () => {
  const nums = indexAll([
    { name: "Illinois", rows: [row("il", "HB 3041", "Zoning", { latest_action: "2026-06-01" }), row("il", "HB 304", "Parks", { latest_action: "2026-01-01" }), row("il", "SB 9", "Mentions HB 304 in passing", { latest_action: "2026-07-01" })] },
    { name: "Wyoming", rows: [row("wy", "HB0304", "Water", { latest_action: "2026-02-01" })] },
  ]);
  assert.deepEqual(searchAll(nums, "hb 304").rows.map((r) => `${r.state}:${r.id}`), ["wy:HB0304", "il:HB 304", "il:HB 3041"], "numbers start with it, exact first in every state (newest first), not titles");
  assert.deepEqual(searchAll(nums, "HB-304").rows.map((r) => r.id), ["HB0304", "HB 304", "HB 3041"]);
});

test("a bill-shaped word that is no bill number is read as words, like the single-state box", () => {
  const ix = indexAll([{ name: "Illinois", rows: [row("il", "SB 9", "Covid19 relief fund", { latest_action: "2026-01-01" })] }]);
  assert.deepEqual(searchAll(ix, "covid19").rows.map((r) => r.id), ["SB 9"]);
});

test("with many matching states every state still gets a row", () => {
  const codes = ["aa", "bb", "cc", "dd", "ee", "ff", "gg", "hh"];
  const many = indexAll(
    codes.map((c, k) => ({
      name: c,
      rows: Array.from({ length: 20 }, (_, i) => row(c, `HB ${i}`, "Act", { latest_action: `2026-${String(12 - k).padStart(2, "0")}-${String(28 - i).padStart(2, "0")}` })),
    })),
  );
  const f = searchAll(many, "act", 60, 10);
  assert.equal(f.rows.length, 60);
  assert.equal(new Set(f.rows.map((r) => r.state)).size, 8, "all eight states are on the list");
});
