// `npm test`: the Explorer's Topics tab counts (src/explorer/topics.ts).
import { test } from "node:test";
import assert from "node:assert/strict";
import { sortedState, topicCounts, topicSetOf } from "../src/explorer/topics.ts";

test("topics busiest first, places busiest first, untagged places named", () => {
  const byCode = new Map([
    ["il", [{ tags: ["housing", "taxes"] }, { tags: ["housing"] }, { tags: [] }]],
    ["wi", [{ tags: ["taxes"] }, { tags: ["housing"] }]],
    ["dc", [{}, { tags: [] }]],
  ]);
  const { topics, unsorted } = topicCounts(byCode);
  assert.deepEqual(topics.map((t) => [t.topic, t.total]), [["housing", 3], ["taxes", 2]]);
  assert.deepEqual(topics[0].places, [{ code: "il", bills: 2 }, { code: "wi", bills: 1 }]);
  assert.deepEqual(unsorted, ["dc"]);
});

test("a place sorted under an earlier topic set is offered again; the current set and never-sorted are told apart", () => {
  const set = topicSetOf(["b", "a", "c"]);
  assert.equal(set, "a,b,c");
  const keys = ["f|il|s1|a,b", "f|wi|s1|a,b,c", "f|dc|s1", "f|il|s0|a,b,c"];
  assert.equal(sortedState(keys, "f", "il", "s1", set), "older");
  assert.equal(sortedState(keys, "f", "wi", "s1", set), "current");
  assert.equal(sortedState(keys, "f", "dc", "s1", set), "older"); // a key from before the set was kept
  assert.equal(sortedState(keys, "f", "il", "s2", set), "never"); // new data: not sorted yet
  assert.equal(sortedState(keys, "g", "il", "s1", set), "never");
});
