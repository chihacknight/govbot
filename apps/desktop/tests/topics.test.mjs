// `npm test`: the Explorer's Topics tab counts (src/explorer/topics.ts).
import { test } from "node:test";
import assert from "node:assert/strict";
import { topicCounts } from "../src/explorer/topics.ts";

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
