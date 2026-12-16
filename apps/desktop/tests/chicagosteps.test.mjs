import { test } from "node:test";
import assert from "node:assert/strict";
import { chicagoSteps } from "../src/politicians/chicagoSteps.ts";
import { stepFromJobs } from "../src/home/journey.ts";

const job = (key, over = {}) => ({ id: key, key, kind: "download", title: key, tab: "home", journey_id: "home:x", state: "running", steps: ["Downloading", "Unpacking", "Checking"], step: 0, line: null, counts: null, started: 1000, ended: null, eta_seconds: null, error: null, retryable: false, bytes: null, ...over });
const defs = (have) => chicagoSteps({ have, journey: "home:x", sorting: "Finding Chicago council matters on Housing" });

test("the Chicago data download is its own named row, before the sorting row", () => {
  const [get, sort] = defs(false);
  assert.equal(get.label, "Downloading Chicago City Council data");
  assert.equal(sort.label, "Finding Chicago council matters on your issues");
  assert.ok(get.match("download:chi:current") && !get.match("download:il:current") && !get.match("tag:chi|housing|"));
  assert.ok(sort.match("tag:chi|housing|") && !sort.match("download:chi:current"));
});

test("not downloaded yet: next; running: current with MB; done: Downloaded …; failed: failed with the job for Retry", () => {
  const [get] = defs(false);
  assert.equal(stepFromJobs(get, []).state, "next");
  const run = stepFromJobs(get, [job("download:chi:current", { bytes: { done: 12e6, total: 40e6 } })]);
  assert.equal(run.state, "current");
  assert.equal(run.mb, "12.0 of 40.0 MB downloaded");
  const done = stepFromJobs(get, [job("download:chi:current", { state: "done", ended: 2000 })]);
  assert.deepEqual([done.state, done.label], ["done", "Downloaded Chicago City Council data"]);
  const bad = stepFromJobs(get, [job("download:chi:current", { state: "failed", error: "Couldn't reach the Chicago data", ended: 2000 })]);
  assert.equal(bad.state, "failed");
  assert.equal(bad.error, "Couldn't reach the Chicago data");
  assert.ok(bad.job);
});

test("already on this computer: the row shows as done, with no job", () => {
  const [get] = defs(true);
  const s = stepFromJobs(get, []);
  assert.deepEqual([s.state, s.note, s.label], ["done", "already downloaded", "Downloaded Chicago City Council data"]);
});

test("a download that starts after the others still lands on the row (any journey, or none)", () => {
  const [get] = defs(false);
  assert.equal(stepFromJobs(get, [job("download:chi:current", { journey_id: null })]).state, "current");
});

test("while the ward waits for the data, neither row is assumed done", () => {
  const [get, sort] = chicagoSteps({ have: false, journey: "home:x", sorting: "x", pending: true });
  assert.equal(stepFromJobs(get, []).state, "next");
  assert.equal(stepFromJobs(sort, []).state, "next", "no 'read with your politicians' before anything was read");
  const running = stepFromJobs(get, [job("download:chi:current", { bytes: { done: 5e6, total: 100e6 } })]);
  assert.deepEqual([running.state, running.mb], ["current", "5.0 of 100.0 MB downloaded"]);
  // Once the ward is found (pending off) and the data is here, the usual notes return.
  const [g2] = chicagoSteps({ have: true, journey: "home:x", sorting: "x", pending: false });
  assert.equal(stepFromJobs(g2, []).state, "done");
});

test("while it isn't known yet whether the data is here, the download row waits instead of showing as next", () => {
  const [get] = chicagoSteps({ have: false, checking: true, journey: "home:x", sorting: "x" });
  assert.equal(stepFromJobs(get, []).state, "skipped");
  // A ward still to find: the download is coming, whatever is known.
  const [pending] = chicagoSteps({ have: false, checking: true, pending: true, journey: "home:x", sorting: "x" });
  assert.equal(stepFromJobs(pending, []).state, "next");
});
