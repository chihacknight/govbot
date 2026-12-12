// `npm test`: the Data list's download bar (src/progress.ts).
import { test } from "node:test";
import assert from "node:assert/strict";
import { downloadProgress } from "../src/progress.ts";

test("git's progress line becomes a percentage for the bar", () => {
  assert.deepEqual(downloadProgress("Receiving objects: 12/400 (  3%)"), { percent: 3, label: "Downloading… 3%" });
});

test("a finished download says the files are being set up", () => {
  const p = downloadProgress("Receiving objects: 400/400 (100%)... done.");
  assert.equal(p?.percent, 100);
  assert.match(p?.label ?? "", /Setting up/);
});

test("other lines are not progress", () => {
  assert.equal(downloadProgress("🔁 Syncing 1 repos"), null);
  assert.equal(downloadProgress("Receiving objects: 57..."), null);
});
