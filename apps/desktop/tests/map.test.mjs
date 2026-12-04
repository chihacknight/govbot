// `npm test`: the Explorer map's rules (src/explorer/map.ts).
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { levels, offMap, listOrder, stateLabel, FILL } from "../src/explorer/map.ts";

test("heat levels: not here, empty, then quantiles of the non-zero counts", () => {
  const counts = new Map([["il", 12809], ["ma", 11287], ["mi", 6000], ["oh", 3000], ["pa", 5000], ["wy", 500], ["nc", 0]]);
  const lv = levels(["il", "ma", "mi", "oh", "pa", "wy", "nc", "tx"], counts);
  assert.equal(lv.get("tx"), -1, "not downloaded");
  assert.equal(lv.get("nc"), 0, "downloaded, no bills");
  // Non-zero, sorted: 500 3000 5000 6000 11287 12809; by nearest rank the 67th percentile
  // is the 5th (11287) and the 90th the 6th (12809).
  assert.deepEqual(["il", "ma", "mi", "pa", "oh", "wy"].map((c) => lv.get(c)), [3, 2, 1, 1, 1, 1]);
  // Every level has a fill.
  for (const v of lv.values()) assert.ok(FILL[v]);
});

test("two or three states get different shades", () => {
  const two = levels(["wy", "il"], new Map([["wy", 40], ["il", 12809]]));
  assert.deepEqual([two.get("wy"), two.get("il")], [1, 3]);
  const three = levels(["wy", "oh", "il"], new Map([["wy", 40], ["oh", 3000], ["il", 12809]]));
  assert.notEqual(three.get("oh"), three.get("il"), "OH and IL apart");
  assert.equal(three.get("il"), 3);
});

test("one downloaded state is the busiest; none is all hatched", () => {
  assert.equal(levels(["wy", "il"], new Map([["wy", 40]])).get("wy"), 3);
  assert.equal(levels(["wy", "il"], new Map([["wy", 40]])).get("il"), -1);
  assert.deepEqual([...levels(["wy"], new Map()).values()], [-1]);
});

test("off the map: Congress first, then by name; the list puts what's here first", () => {
  const all = [{ code: "pr", name: "Puerto Rico" }, { code: "il", name: "Illinois" }, { code: "usa", name: "United States" }, { code: "gu", name: "Guam" }, { code: "wy", name: "Wyoming" }, { code: "ak", name: "Alaska" }];
  assert.deepEqual(offMap(all, new Set(["il", "wy", "ak"])).map((j) => j.code), ["usa", "gu", "pr"]);
  const counts = new Map([["wy", 40], ["il", 12809], ["usa", 40]]);
  assert.deepEqual(listOrder(all, counts).map((j) => j.code), ["il", "usa", "wy", "ak", "gu", "pr"]);
});

test("a state's accessible name says its count or that it isn't here", () => {
  assert.equal(stateLabel("Illinois", 12809), "Illinois, 12,809 bills");
  assert.equal(stateLabel("Wyoming", 1), "Wyoming, 1 bill");
  assert.equal(stateLabel("Texas", undefined), "Texas, not downloaded");
  assert.equal(stateLabel("Maine", undefined, true), "Maine, downloaded but couldn't be read");
});

test("the outlines file has the 50 states and DC, each with a path", () => {
  const geo = JSON.parse(readFileSync(new URL("../src/explorer/us-states.json", import.meta.url), "utf8"));
  assert.equal(geo.states.length, 51);
  assert.ok(geo.viewBox.split(" ").length === 4);
  for (const s of geo.states) assert.ok(/^[A-Z]{2}$/.test(s.id) && s.name && s.d.startsWith("M"), s.id);
});
