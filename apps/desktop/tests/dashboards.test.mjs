// `npm test`: the tab bar's dashboards (src/dashboards.ts).
import { test } from "node:test";
import assert from "node:assert/strict";
import { dashIdOf, dashScreen, menuMove, readListing, screenAfterList } from "../src/dashboards.ts";

const d = (id) => ({ id, name: id, version: "", description: "", icon: "" });

test("a dashboard's screen name round-trips, built-in screens are not dashboards", () => {
  assert.equal(dashIdOf(dashScreen("housing-votes")), "housing-votes");
  for (const s of ["home", "explorer", "settings", "add"]) assert.equal(dashIdOf(s), null);
});

test("a removed dashboard's tab sends you back to For You; others stay", () => {
  assert.equal(screenAfterList("dash:gone", [d("a")]), "home");
  assert.equal(screenAfterList("dash:a", [d("a")]), "dash:a");
  assert.equal(screenAfterList("explorer", []), "explorer");
  assert.equal(screenAfterList("add", []), "add");
});

test("a listing from the host keeps only well-formed entries", () => {
  assert.deepEqual(readListing(null), { dashboards: [], problems: [] });
  assert.deepEqual(readListing({ dashboards: "x", problems: 3 }), { dashboards: [], problems: [] });
  const l = readListing({ dashboards: [d("a"), { id: 1 }, null], problems: [{ folder: "b", message: "m" }, {}] });
  assert.deepEqual(l.dashboards.map((x) => x.id), ["a"]);
  assert.equal(l.problems.length, 1);
});

test("menu keys wrap, and other keys are left alone", () => {
  assert.equal(menuMove("ArrowDown", 3, 4), 0);
  assert.equal(menuMove("ArrowUp", 0, 4), 3);
  assert.equal(menuMove("ArrowUp", -1, 4), 3, "nothing focused yet: Up lands on the last item");
  assert.equal(menuMove("Home", 2, 4), 0);
  assert.equal(menuMove("End", 0, 4), 3);
  assert.equal(menuMove("a", 0, 4), null);
  assert.equal(menuMove("ArrowDown", 0, 0), null);
});
