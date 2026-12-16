import { test } from "node:test";
import assert from "node:assert/strict";
import { fecStep } from "../src/home/fecStep.ts";
import { stepFromJobs } from "../src/home/journey.ts";

const at = (s) => `T${s}`;
const st = (o) => ({ congress: true, keySaved: true, limitedUntil: null, settled: false, ...o });
const job = (over) => ({ id: "f", key: "fec:K000391,A000001", kind: "fec", title: "Campaign money from the FEC", tab: "home", journey_id: null, state: "running", steps: ["Reading FEC filings"], step: 0, line: null, counts: { done: 1, total: 4, unit: "members" }, started: 1, ended: null, eta_seconds: null, error: null, retryable: false, bytes: null, ...over });

test("no row until the politicians are known", () => assert.equal(fecStep(st({ congress: null }), at), null));

test("while the first fetch only reads the saved copies, the row waits instead of showing as next", () => {
  assert.equal(stepFromJobs(fecStep(st({ checking: true }), at), []).state, "skipped");
  assert.equal(stepFromJobs(fecStep(st({ checking: false }), at), []).state, "next");
});

test("it names the FEC download and shows real counts while it runs", () => {
  const d = fecStep(st(), at);
  assert.equal(d.label, "Downloading election donor data (FEC)");
  const s = stepFromJobs(d, [job()]);
  assert.deepEqual([s.state, s.done, s.total, s.unit], ["current", 1, 4, "members"]);
  assert.equal(stepFromJobs(d, [job({ state: "done", ended: 2 })]).label, "Downloaded election donor data (FEC)");
});

test("not needed, paused by the FEC's limit, the demo key, and an already-saved copy are said plainly", () => {
  assert.match(stepFromJobs(fecStep(st({ congress: false }), at), []).note, /none of your politicians are in Congress/);
  const lim = stepFromJobs(fecStep(st({ limitedUntil: 99 }), at), []);
  assert.deepEqual([lim.state, lim.note], ["skipped", "paused: the FEC's hourly limit was reached; trying again at T99"]);
  const demo = stepFromJobs(fecStep(st({ keySaved: false }), at), [job()]);
  assert.match(demo.doing, /shared demo key/);
  assert.doesNotMatch(JSON.stringify(demo), /api_key|DEMO_KEY/);
  const saved = stepFromJobs(fecStep(st({ settled: true }), at), []);
  assert.deepEqual([saved.state, saved.note], ["done", "already on this computer"]);
  assert.equal(stepFromJobs(fecStep(st(), at), []).state, "next");
});

test("a failed fetch shows as failed with its reason", () => {
  const s = stepFromJobs(fecStep(st(), at), [job({ state: "failed", error: "Couldn't get FEC data right now.", ended: 3 })]);
  assert.deepEqual([s.state, s.error], ["failed", "Couldn't get FEC data right now."]);
});
