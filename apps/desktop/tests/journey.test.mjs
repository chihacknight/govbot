import { test } from "node:test";
import assert from "node:assert/strict";
import { parseProgress, duration, secondsLeft, leftLine, facts, currentStep, position } from "../src/home/journey.ts";

test("CLI progress lines read as plain words with real counts", () => {
  assert.deepEqual(parseProgress("Receiving objects: 120/456 (26%)\r"), { doing: "Downloading", done: 120, total: 456, unit: "files" });
  assert.equal(parseProgress("Read 1200 lines from stdin"), null, "log lines aren't bills");
  assert.deepEqual(parseProgress("Finding bills on your issues: 12400/33900 bills (37%)"), { doing: "Finding bills on your issues", done: 12400, total: 33900, unit: "bills" });
  assert.deepEqual(parseProgress("Reading bills on your issues: 120/1703 (7%)"), { doing: "Reading the bills on your issues", done: 120, total: 1703, unit: "bills" });
  assert.deepEqual(parseProgress("Counting roll calls: 4000/12780 bills (31%)"), { doing: "Counting every roll call, bill by bill", done: 4000, total: 12780, unit: "bills" });
  assert.equal(parseProgress("warning: something"), null);
});

test("times as people say them, and a time left only once there's a rate", () => {
  assert.deepEqual([8, 70, 120, 720, 3900].map(duration), ["8 s", "1 min 10 s", "2 min", "12 min", "1 h 5 min"]);
  const t0 = 1_000_000;
  assert.equal(secondsLeft(10, 100, t0, t0 + 2000), null, "under 5 s of counting");
  assert.equal(secondsLeft(1, 100, t0, t0 + 10_000), null, "under 2% done");
  assert.equal(secondsLeft(50, 100, t0, t0 + 30_000), 30);
  assert.equal(secondsLeft(10, undefined, t0, t0 + 30_000), null, "no total, no estimate");
  assert.equal(leftLine(30), "under a minute left");
  assert.equal(leftLine(130), "about 3 min left");
  assert.equal(leftLine(null), "");
});

test("the current step's facts, and where it is on the path", () => {
  const t0 = 1_000_000;
  const s = { id: "audit", label: "Check what your politicians did", state: "current", doing: "Counting", done: 3195, total: 12780, unit: "bills", startedAt: t0, countFrom: t0 };
  assert.deepEqual(facts(s, t0 + 20_000), { counts: "3,100 of 12,780 bills", percent: 25, elapsed: "20 s", left: "about 1 min left", mb: "" });
  const steps = [
    { id: "a", label: "A", state: "done" },
    { id: "s", label: "S", state: "skipped" },
    s,
    { id: "b", label: "B", state: "next" },
  ];
  assert.equal(currentStep(steps), s);
  assert.equal(position(steps, s), "Step 2 of 3");
  assert.equal(currentStep([{ ...s, state: "done" }]), null);
  const failed = { id: "f", label: "F", state: "failed", error: "x" };
  assert.equal(currentStep([s, failed]), failed, "a failure comes first");
});

const job = (over) => ({ id: "j1", key: "audit:il", kind: "audit", title: "Auditing", tab: "home", journey_id: "first-run", state: "running", steps: ["Reading bills on your issues", "Counting roll calls"], step: 0, line: null, counts: null, started: 1000, ended: null, eta_seconds: null, error: null, retryable: false, ...over });

test("a step's state comes from its newest job per key", async () => {
  const { stepFromJobs } = await import("../src/home/journey.ts");
  const def = { id: "audit", label: "Check what your politicians did", match: (k) => k.startsWith("audit:") };
  assert.equal(stepFromJobs(def, []).state, "next");
  assert.equal(stepFromJobs({ ...def, already: "already on this computer" }, []).state, "done");
  assert.equal(stepFromJobs({ ...def, doneLabel: "Checked", already: "x" }, []).label, "Checked");
  const raw = stepFromJobs({ ...def, doing: "Finding bills on Housing, Transit" }, [job({ counts: { done: 5000, total: null, unit: "items" } })]);
  assert.equal(raw.done, undefined, "no count without a total");
  assert.equal(raw.doing, "Finding bills on Housing, Transit");
  const run = stepFromJobs(def, [job({ step: 1, counts: { done: 4000, total: 12780, unit: "bills" } })]);
  assert.equal(run.state, "current");
  assert.equal(run.doing, "Counting roll calls");
  assert.deepEqual([run.done, run.total, run.unit], [4000, 12780, "bills"]);
  const failed = stepFromJobs(def, [job({ state: "failed", error: "govbot audit failed: disk full", ended: 2000 })]);
  assert.equal(failed.state, "failed");
  assert.equal(failed.error, "govbot audit failed: disk full");
  assert.equal(failed.job.id, "j1");
  // A retry is a new job with the same key: the newest one decides.
  const retried = stepFromJobs(def, [job({ state: "failed", error: "x" }), job({ id: "j2", started: 3000, state: "done", ended: 4000 })]);
  assert.equal(retried.state, "done");
});

test("several parts: '2 of 4 chambers', done only when all are", async () => {
  const { stepFromJobs } = await import("../src/home/journey.ts");
  const def = { id: "rank", label: "Rank them against their chambers", match: (k) => k.startsWith("chamber:"), parts: 4, partUnit: "chambers" };
  const two = [job({ id: "a", key: "chamber:lower", state: "done", ended: 1 }), job({ id: "b", key: "chamber:upper", state: "done", ended: 2 }), job({ id: "c", key: "chamber:us_house", started: 3 })];
  const s = stepFromJobs(def, two);
  assert.equal(s.state, "current");
  assert.equal(s.part, "2 of 4 chambers");
  const all = ["lower", "upper", "us_house", "us_senate"].map((c, i) => job({ id: c, key: `chamber:${c}`, state: "done", ended: i }));
  assert.equal(stepFromJobs(def, all).state, "done");
  assert.equal(stepFromJobs(def, [job({ key: "chamber:lower", state: "cancelled", ended: 5 })]).state, "failed");
  // Two chambers ranked now, two kept from last time (no job): done once the page has all four.
  const fresh = [job({ id: "a", key: "chamber:lower", state: "done", ended: 1 }), job({ id: "b", key: "chamber:upper", state: "done", ended: 2 })];
  assert.equal(stepFromJobs(def, fresh).doing, "Waiting for the next part", "without knowing, it waits");
  assert.equal(stepFromJobs({ ...def, complete: true }, fresh).state, "done");
  assert.equal(stepFromJobs({ ...def, complete: true }, [...fresh, job({ id: "c", key: "chamber:us_house", started: 3 })]).state, "current", "still running");
});

test("what can be done meanwhile, and the header's words", async () => {
  const { meanwhileLine } = await import("../src/home/journey.ts");
  const { headerLabel, jobLine } = await import("../src/jobs.ts");
  const steps = [
    { id: "get", label: "Download", state: "done" },
    { id: "audit", label: "Check what your politicians did", state: "done" },
    { id: "rank", label: "Ranking", state: "current" },
    { id: "congress", label: "Congress", state: "next" },
  ];
  assert.equal(meanwhileLine(steps, "audit", "Your Illinois cards are ready."), "Your Illinois cards are ready. Ranking and Congress keep going.");
  assert.equal(meanwhileLine(steps.map((s) => (s.id === "audit" ? { ...s, state: "current" } : s)), "audit", "x"), "");
  assert.equal(headerLabel([job({}), job({ id: "b", key: "tag:il" }), job({ id: "c", key: "chamber:x", state: "failed" }), job({ id: "d", key: "z", state: "done" })]), "2 running · 1 failed");
  assert.equal(headerLabel([]), "");
  assert.equal(jobLine(job({ step: 1, counts: { done: 4000, total: 12780, unit: "bills" } })), "Counting roll calls · 4,000 of 12,780 bills (31%)");
  assert.equal(jobLine(job({ state: "queued" })), "Waiting to start");
});

test("moving counts round so digits don't flicker; time left settles instead of jumping", async () => {
  const { readable, smoothLeft } = await import("../src/home/journey.ts");
  assert.equal(readable(12437, 33900), 12400);
  assert.equal(readable(437, 1703), 430);
  assert.equal(readable(33900, 33900), 33900, "exact once done");
  assert.equal(readable(55, 90), 55);
  const t0 = 0;
  const steady = Array.from({ length: 11 }, (_, i) => ({ t: t0 + i * 1000, done: i * 100 }));
  assert.equal(smoothLeft(steady.slice(0, 5), 10000, t0 + 4000, null), null, "under 8 s of samples");
  const first = smoothLeft(steady, 10000, t0 + 10_000, null);
  assert.equal(first, 90, "100 bills/s, 9,000 left");
  // A burst (the rate jumps 10x for a moment) moves the estimate a little, not to a tenth.
  const burst = [...steady.slice(1), { t: t0 + 11_000, done: 10_000 - 1 }];
  const next = smoothLeft(burst, 10000, t0 + 11_000, { left: first, at: t0 + 10_000 });
  assert.ok(next > 60 && next < 90, `smoothed: ${next}`);
});

test("only this setup's jobs make up its steps: an old failure or old chambers don't count", async () => {
  const { stepFromJobs } = await import("../src/home/journey.ts");
  const now = "home:new";
  const tag = { id: "tag", label: "Finding bills", match: (k) => k.startsWith("tag:il|"), journey: now };
  const oldFail = job({ id: "o", key: "tag:il|guns|", journey_id: "home:old", state: "failed", error: "x", started: 1, ended: 2 });
  const doneNow = job({ id: "n", key: "tag:il|housing|", journey_id: now, state: "done", started: 3, ended: 4 });
  assert.equal(stepFromJobs(tag, [oldFail, doneNow]).state, "done", "an earlier setup's failure doesn't keep it failed");
  assert.equal(stepFromJobs(tag, [oldFail]).state, "next");
  const fromSettings = job({ id: "s", key: "tag:il|housing|", journey_id: null, state: "running", started: 5 });
  assert.equal(stepFromJobs(tag, [fromSettings]).state, "current", "work with no journey still shows");

  const rank = { id: "rank", label: "Ranking", match: (k) => k.startsWith("chamber:il:"), journey: now, parts: 2, partUnit: "chambers" };
  const old = ["lower", "upper"].map((c, i) => job({ id: `old${i}`, key: `chamber:il:${c}|guns`, journey_id: "home:old", state: "done", ended: 1 }));
  const mine = [job({ id: "m1", key: "chamber:il:lower|housing", journey_id: now, state: "done", ended: 2 }), job({ id: "m2", key: "chamber:il:upper|housing", journey_id: now, started: 3 })];
  const s = stepFromJobs(rank, [...old, ...mine]);
  assert.equal(s.state, "current");
  assert.equal(s.part, "1 of 2 chambers", "old chambers don't inflate the count");
});

test("a step's doing words can depend on which of its jobs is running", async () => {
  const { stepFromJobs } = await import("../src/home/journey.ts");
  const def = { id: "c", label: "Congress", match: (k) => k.startsWith("tag:usa|") || k.startsWith("download:usa:"), doing: (k) => (k.startsWith("tag:") ? "Finding Congress's bills on Housing" : undefined) };
  assert.equal(stepFromJobs(def, [job({ key: "tag:usa|housing|", steps: ["Finding your bills"], started: 1 })]).doing, "Finding Congress's bills on Housing");
  assert.equal(stepFromJobs(def, [job({ key: "download:usa:current", steps: ["Downloading"], started: 1 })]).doing, "Downloading");
});

test("Cancel is offered only for running work that can stop", async () => {
  const { canCancel } = await import("../src/jobs.ts");
  assert.ok(canCancel(job({ state: "running" })));
  assert.ok(canCancel(job({ state: "queued", cancellable: true })));
  assert.ok(!canCancel(job({ state: "running", cancellable: false })), "removing data can't be cut off");
  assert.ok(!canCancel(job({ state: "done" })));
});

test("an older view of a job never replaces a newer one (the web view's reconnect)", async () => {
  const { isStale } = await import("../src/jobs.ts");
  const job = (over) => ({ id: "j9", key: "audit:il|1", state: "running", step: 1, counts: { done: 500, total: 1000, unit: "bills" }, ...over });
  const had = job({});
  assert.equal(isStale(had, job({ counts: { done: 400, total: 1000, unit: "bills" } })), true, "a smaller count, same step");
  assert.equal(isStale(had, job({ step: 0, counts: { done: 900, total: 900, unit: "" } })), true, "an earlier step");
  assert.equal(isStale(had, job({ counts: { done: 600, total: 1000, unit: "bills" } })), false);
  assert.equal(isStale(had, job({ state: "done" })), false);
  assert.equal(isStale(job({ state: "done" }), had), true, "ended jobs don't run again");
  assert.equal(isStale(had, job({ id: "j10", counts: { done: 1, total: 1000, unit: "bills" } })), false, "a new job is news");
  assert.equal(isStale(undefined, had), false);
});

test("a step's parts never count past its total", async () => {
  const { stepFromJobs } = await import("../src/home/journey.ts");
  const job = (key, state) => ({ id: key, key, state, journey_id: null, step: 0, steps: ["x"], started: 1, ended: 2, counts: null, title: "t" });
  const jobs = ["a", "b", "c", "d", "e", "f"].map((k) => job(`chamber:il:${k}|x`, "done"));
  jobs.push({ ...job("chamber:il:g|x", "running"), ended: null });
  const s = stepFromJobs({ id: "rank", label: "Ranking", match: (k) => k.startsWith("chamber:il:"), parts: 4, partUnit: "chambers" }, jobs);
  assert.equal(s.part, "4 of 4 chambers");
});
