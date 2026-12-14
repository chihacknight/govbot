// `npm test`: the + tab's Browse list (src/dashboards/browse.ts).
import { test } from "node:test";
import assert from "node:assert/strict";
import { addLine, adding, buttonLabel, missing, percent, readItems, stateOf } from "../src/dashboards/browse.ts";

const item = (over = {}) => ({
  id: "demo", name: "Demo", version: "1.0.0", author: "A", description: "d", size_bytes: 23359, installed: null,
  catalogs: [{ id: "legislation-il", title: "Illinois legislation", required: true, installed: false }], ...over,
});
const job = (over = {}) => ({ id: "j1", key: "dashboard:demo", kind: "download", title: "Adding Demo", tab: "add", journey_id: null, state: "running", steps: ["Downloading", "Checking", "Getting its catalogs"], step: 0, line: null, counts: null, started: 1, ended: null, eta_seconds: null, error: null, retryable: false, ...over });

test("the host's list keeps only well-formed items and fills the gaps", () => {
  assert.deepEqual(readItems(null), []);
  const l = readItems([{ id: "a", name: "A" }, { name: "no id" }, null, { id: "b", name: "B", catalogs: [{ id: "x" }, {}, { id: "y", title: "Y", required: true, installed: true }], installed: "0.1.0", size_bytes: 5 }]);
  assert.deepEqual(l.map((i) => i.id), ["a", "b"]);
  assert.equal(l[0].installed, null);
  assert.deepEqual(l[1].catalogs.map((c) => [c.id, c.title, c.required, c.installed]), [["x", "x", false, false], ["y", "Y", true, true]]);
  assert.equal(l[1].installed, "0.1.0");
});

test("a dashboard is new, current or has an update", () => {
  assert.equal(stateOf(item()), "new");
  assert.equal(stateOf(item({ installed: "1.0.0" })), "added");
  assert.equal(stateOf(item({ installed: "0.9.0" })), "update");
  assert.equal(stateOf(item({ installed: "0.9.0", version: "" })), "added");
});

test("what Add will download is said before it starts", () => {
  assert.match(addLine(item()), /Adds the dashboard \(23 KB\), then downloads Illinois legislation, which is not on this computer yet\./);
  const here = item({ catalogs: [{ id: "a", title: "A", required: true, installed: true }, { id: "b", title: "B", required: true, installed: true }] });
  assert.match(addLine(here), /A and B are already on this computer/);
  assert.match(addLine(item({ catalogs: [] })), /needs no other data/);
  const two = item({ catalogs: [{ id: "a", title: "A", required: true, installed: false }, { id: "b", title: "B", required: true, installed: false }, { id: "c", title: "C", required: false, installed: false }] });
  assert.deepEqual(missing(two).map((c) => c.id), ["a", "b"]);
  assert.match(addLine(two), /then downloads A and B, which are not/);
});

test("the running add job is found by its key, and only while it runs", () => {
  const i = item();
  assert.equal(adding(i, [job()])?.id, "j1");
  assert.equal(adding(i, [job({ state: "done" })]), undefined);
  assert.equal(adding(i, [job({ key: "dashboard:other" })]), undefined);
});

test("the bar counts files while downloading and says nothing after", () => {
  assert.equal(percent(job({ counts: { done: 1, total: 4, unit: "files" } })), 25);
  assert.equal(percent(job({ step: 2, counts: { done: 1, total: 4, unit: "files" } })), null);
  assert.equal(percent(job()), null);
});

test("button words name the dashboard", () => {
  assert.equal(buttonLabel(item(), "new"), "Add Demo");
  assert.equal(buttonLabel(item(), "update"), "Update Demo");
  assert.equal(buttonLabel(item(), "added"), "Open Demo");
});
