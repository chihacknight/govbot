// `npm test`: the places downloaded on a first launch (src/starter.ts).
import { test } from "node:test";
import assert from "node:assert/strict";
import { starterPicks } from "../src/starter.ts";

const j = (code, parts) => ({ code, parts: parts.map((part) => ({ part, cloned: false })) });

test("the wanted five, a spare standing in for one with no current session", () => {
  const list = [j("il", ["current", "archive"]), j("wi", ["current"]), j("mi", ["current"]), j("mn", ["archive"]), j("dc", ["current"]), j("oh", ["current"]), j("in", ["current"])];
  assert.deepEqual(starterPicks(list), ["il", "wi", "mi", "dc", "oh"]);
});

test("nothing when something is downloaded already", () => {
  const list = [j("il", ["current"]), { code: "wy", parts: [{ part: "current", cloned: true }] }];
  assert.deepEqual(starterPicks(list), []);
});

test("never more than five, spares in order when several wanted places are missing", () => {
  const list = ["il", "wi", "mi", "mn", "dc", "oh", "in", "ia"].map((c) => j(c, c === "mn" || c === "mi" ? ["archive"] : ["current"]));
  assert.deepEqual(starterPicks(list), ["il", "wi", "dc", "oh", "in"]);
  const all = ["il", "wi", "mi", "mn", "dc", "oh", "in", "ia"].map((c) => j(c, ["current"]));
  assert.equal(starterPicks(all).length, 5);
});
