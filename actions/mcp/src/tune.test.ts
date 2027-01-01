import assert from "node:assert/strict";
import { test } from "node:test";

import { chmodSync, existsSync, mkdirSync, readdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { brief, cacheDir, keywordTable, measure, NO_SCRIPTS, parseScores, pickSample, preview, previewTopicDefinition, sampleTopicBills, toJudge, wholeState, type ScoredBill, type Verdict } from "./tune.js";

const v = (score: number, match: boolean, excluded_by: string[] = []) => ({ score, match, keywords: match ? ["rent"] : [], excluded_by });

function bill(id: string, split: "train" | "heldout", now: [number, boolean], proposed?: [number, boolean], excluded: string[] = []): ScoredBill {
  return { id, title: `Bill ${id}`, identifier: id.toUpperCase(), url: `https://example.org/${id}`, split, current: v(now[0], now[1], excluded), proposed: proposed && v(proposed[0], proposed[1]) };
}

test("a sample uses train bills only, each once, in its groups", () => {
  const rows = [
    bill("a", "train", [0.9, true]),
    bill("b", "train", [0.72, true]),
    bill("c", "train", [0.7, false]),
    bill("d", "train", [0.2, false]),
    bill("e", "train", [0, false], undefined, ["commend*"]),
    bill("h", "heldout", [0.95, true]),
  ];
  const s = pickSample(rows, 1);
  assert.deepEqual(s.counts, { bills: 6, train: 5, matched_train: 2, matched_all: 3 });
  assert.deepEqual(s.strongest.map((r) => r.id), ["a"]);
  assert.deepEqual(s.weakest.map((r) => r.id), ["b"]);
  assert.deepEqual(s.near_misses.map((r) => r.id), ["c"]);
  assert.deepEqual(s.excluded.map((r) => r.id), ["e"]);
  const all = [s.strongest, s.weakest, s.near_misses, s.excluded].flat().map((r) => r.id);
  assert.ok(!all.includes("h"), "held-out bills are never shown in the sample");
  // With room for everything, a bill still appears in one group only.
  const big = pickSample(rows, 10);
  const ids = [big.strongest, big.weakest, big.near_misses, big.excluded].flat().map((r) => r.id);
  assert.equal(new Set(ids).size, ids.length);
});

test("bills to judge are held out, cover both definitions, and carry no verdicts", () => {
  const rows = [
    bill("t1", "train", [0.9, true], [0.9, true]),
    bill("both", "heldout", [0.9, true], [0.9, true]),
    bill("now", "heldout", [0.8, true], [0.1, false]),
    bill("new", "heldout", [0.1, false], [0.8, true]),
    bill("miss", "heldout", [0.6, false], [0.65, false]),
    bill("far", "heldout", [0.1, false], [0.1, false]),
  ];
  const picked = toJudge(rows, 1);
  assert.deepEqual(picked.map((r) => r.id).sort(), ["both", "miss", "new", "now"]);
  // Same input, same order (the second call must line up with the first).
  assert.deepEqual(toJudge([...rows].reverse(), 1).map((r) => r.id), picked.map((r) => r.id));
});

test("precision and recall come from the labels, with the bills that change", () => {
  const judged = [
    bill("both", "heldout", [0.9, true], [0.9, true]),
    bill("fp", "heldout", [0.8, true], [0.1, false]),
    bill("found", "heldout", [0.1, false], [0.8, true]),
    bill("lost", "heldout", [0.8, true], [0.1, false]),
  ];
  const r = measure(judged, [
    { id: "both", about_topic: true },
    { id: "fp", about_topic: false, reason: "a car rental bill" },
    { id: "found", about_topic: true, reason: "eviction notices" },
    { id: "lost", about_topic: true },
  ]);
  assert.equal(r.judged, 4);
  assert.deepEqual([r.current.precision, r.current.recall], [0.667, 0.667]);
  assert.deepEqual([r.proposed.precision, r.proposed.recall], [1, 0.667]);
  assert.equal(r.changes.length, 3);
  assert.equal(r.fixed, 2);
  assert.equal(r.broken, 1);
  assert.equal(r.changes.find((c) => c.id === "fp")?.reason, "a car rental bill");
  const partial = measure(judged, [{ id: "both", about_topic: true }]);
  assert.deepEqual(partial.not_judged, ["fp", "found", "lost"]);
  assert.equal(measure(judged, []).current.precision, null);
});

test("whole-state counts cover every bill, train and held-out, for both definitions", () => {
  const rows = [
    bill("a", "train", [0.9, true], [0.9, true]),
    bill("b", "heldout", [0.8, true], [0.1, false]),
    bill("c", "heldout", [0.1, false], [0.8, true]),
    bill("d", "train", [0.1, false], [0.8, true]),
    bill("e", "train", [0.1, false]),
  ];
  assert.deepEqual(wholeState(rows), { bills: 5, matched_now: 2, matched_proposed: 3 });
});

test("the CLI's score lines parse", () => {
  const line = JSON.stringify({ id: "x", title: "T", split: "train", current: { score: 0.72, match: true, keywords: ["rent"], excluded_by: [] } });
  assert.equal(parseScores(`${line}\n\n${line}\n`).length, 2);
});

test("the score cache is this user's own folder, and one others can write to is not used", { skip: process.getuid === undefined }, () => {
  const root = mkdtempSync(join(tmpdir(), "tune-cache-test-"));
  const before = process.env.TMPDIR;
  process.env.TMPDIR = root;
  try {
    const dir = cacheDir();
    assert.equal(dir, join(root, `govbot-tune-${process.getuid!()}`));
    chmodSync(dir!, 0o777);
    assert.equal(cacheDir(), null);
  } finally {
    if (before === undefined) delete process.env.TMPDIR;
    else process.env.TMPDIR = before;
    rmSync(root, { recursive: true, force: true });
  }
});

const kv = (score: number, match: boolean, keywords: string[] = [], excluded_by: string[] = []): Verdict => ({ score, match, keywords, excluded_by });
const scored = (id: string, split: "train" | "heldout", current: Verdict, proposed?: Verdict): ScoredBill => ({ id, title: `Bill ${id}`, url: `https://example.org/${id}`, split, current, proposed });

test("the keyword table counts train bills per keyword, alone, and per exclude word", () => {
  const rows = [
    scored("a", "train", kv(0.8, true, ["rent", "tenant"])),
    scored("b", "train", kv(0.72, true, ["rent"])),
    scored("c", "train", kv(0, false, [], ["rental car"])),
    scored("h", "heldout", kv(0.9, true, ["rent"])),
  ];
  const t = keywordTable(rows, (r) => r.current, { include_keywords: ["Rent", "tenant", "zoning"], exclude_keywords: ["rental car"] });
  assert.deepEqual(t.include.map((k) => [k.keyword, k.bills, k.only_this_keyword]), [["Rent", 2, 1], ["tenant", 1, 0], ["zoning", 0, 0]]);
  assert.ok(!t.include[0]!.titles.includes("Bill h"), "held-out bills are never counted or shown");
  assert.deepEqual(t.exclude, [{ keyword: "rental car", takes_off: 1, titles: ["Bill c"] }]);
});

test("a preview compares both definitions on train bills only, with what it adds and drops", () => {
  const rows = [
    scored("same", "train", kv(0.8, true, ["rent"]), kv(0.8, true, ["rent"])),
    scored("gain", "train", kv(0.3, false), kv(0.72, true, ["zoning"])),
    scored("lose", "train", kv(0.72, true, ["rental"]), kv(0, false, [], ["rental car"])),
    scored("hgain", "heldout", kv(0.3, false), kv(0.72, true, ["zoning"])),
  ];
  const p = preview(rows, { include_keywords: ["rent", "zoning"], exclude_keywords: ["rental car"] }, 10);
  assert.deepEqual(p.counts, { train: 3, matched_now: 2, matched_proposed: 2, added: 1, dropped: 1, matched_now_all_bills: 2, matched_proposed_all_bills: 3 });
  assert.deepEqual(p.added.map((r) => [r.id, r.keywords]), [["gain", ["zoning"]]]);
  assert.deepEqual(p.dropped.map((r) => [r.id, r.excluded_by]), [["lose", ["rental car"]]]);
  assert.deepEqual(p.keywords.include.map((k) => [k.keyword, k.bills]), [["rent", 1], ["zoning", 1]]);
  assert.deepEqual(p.keywords.exclude.map((k) => [k.keyword, k.takes_off]), [["rental car", 1]]);
});

test("the sample's topic keeps the definition and cuts the history to when and what", () => {
  const definition = { description: "Housing", include_keywords: ["rent"] };
  const history = Array.from({ length: 7 }, (_, i) => ({ n: i + 1, at: `t${i}`, action: "replace", evidence: { big: "x".repeat(1000) } }));
  const b = brief({ slug: "housing", definition, tuned: true, builtin: { definition }, history });
  assert.deepEqual(b.definition, definition);
  assert.equal(b.changes, 7);
  assert.deepEqual(b.recent_changes.map((e) => e.n), [3, 4, 5, 6, 7]);
  assert.ok(!JSON.stringify(b).includes("xxxx"), "no changelog evidence in the sample");
});

test("a slow scoring run answers 'still scoring' inside the client's timeout, runs once, and the next call gets it", { skip: process.platform === "win32" ? "the stub CLI is a sh script" : false }, async () => {
  const root = mkdtempSync(join(tmpdir(), "tune-slow-test-"));
  const ws = join(root, "ws");
  mkdirSync(join(ws, "govbot_data"), { recursive: true });
  writeFileSync(join(ws, "govbot.yml"), `tags:\n  housing:\n    description: H ${root}\n    include_keywords: [rent]\n`);
  const runs = join(root, "runs");
  const bin = join(root, "govbot");
  writeFileSync(
    bin,
    [
      "#!/bin/sh",
      'if [ "$1" = "--version" ]; then echo "govbot 9.9.9"; exit 0; fi',
      'case "$1 $2" in',
      `  "query catalog") echo '{"bills":[{"id":"a","bill":"HB1","title":"Rent caps","url":"u","state":"il","session":"1"}]}' ;;`,
      `  "issues --show") echo '{"slug":"housing","definition":{"description":"H","include_keywords":["rent"]},"tuned":false,"builtin":null,"history":[]}' ;;`,
      `  "issues --score") cat >/dev/null; echo run >> "${runs}"; sleep 1; echo '{"id":"a","title":"Rent caps","split":"train","current":{"score":0.72,"match":true,"keywords":["rent"],"excluded_by":[]}}' ;;`,
      "esac",
    ].join("\n") + "\n",
  );
  chmodSync(bin, 0o755);
  const saved = { ...process.env };
  Object.assign(process.env, { GOVBOT_WORKSPACE: ws, GOVBOT_BIN: bin, GOVBOT_TUNE_WAIT_MS: "100", GOVBOT_NO_UPDATE_CHECK: "1", TMPDIR: root });
  try {
    const first = await sampleTopicBills({ topic: "housing", jurisdiction: "il" });
    assert.ok(!first.isError, first.text);
    assert.match(first.text, /^Still scoring 1 il bills for housing/);
    assert.match(first.text, /call sample_topic_bills again with the same arguments/);
    const again = await sampleTopicBills({ topic: "housing", jurisdiction: "il" });
    assert.match(again.text, /^Still scoring/);
    await new Promise((r) => setTimeout(r, 1500));
    const done = await sampleTopicBills({ topic: "housing", jurisdiction: "il" });
    assert.match(done.text, /^housing in il: 1 of 1 bills match now/);
    assert.equal(readFileSync(runs, "utf8").trim().split("\n").length, 1, "calls made while it runs share one run");
  } finally {
    for (const k of ["GOVBOT_WORKSPACE", "GOVBOT_BIN", "GOVBOT_TUNE_WAIT_MS", "GOVBOT_NO_UPDATE_CHECK", "TMPDIR"]) {
      if (saved[k] === undefined) delete process.env[k];
      else process.env[k] = saved[k];
    }
    rmSync(root, { recursive: true, force: true });
  }
});

test("the tuning tools tell Claude not to reach for an interpreter", () => {
  assert.match(NO_SCRIPTS, /don't run Python, Node, jq/);
});

/** A workspace and a stub CLI whose scorer takes `seconds`, noting when it starts and (only if
 *  nothing kills it first) when it ends. */
function scoringStub(seconds: number) {
  const root = mkdtempSync(join(tmpdir(), "tune-one-run-test-"));
  const ws = join(root, "ws");
  mkdirSync(join(ws, "govbot_data"), { recursive: true });
  writeFileSync(join(ws, "govbot.yml"), `tags:\n  housing:\n    description: H ${root}\n    include_keywords: [rent]\n`);
  const started = join(root, "started");
  const ended = join(root, "ended");
  const bin = join(root, "govbot");
  const row = JSON.stringify({ id: "a", title: "Rent caps", split: "train", current: { score: 0.72, match: true, keywords: ["rent"], excluded_by: [] }, proposed: { score: 0.8, match: true, keywords: ["rent"], excluded_by: [] } });
  writeFileSync(
    bin,
    [
      "#!/bin/sh",
      'if [ "$1" = "--version" ]; then echo "govbot 9.9.9"; exit 0; fi',
      'case "$1 $2" in',
      `  "query catalog") echo '{"bills":[{"id":"a","bill":"HB1","title":"Rent caps","url":"u","state":"il","session":"1"}]}' ;;`,
      `  "issues --score") cat >/dev/null; echo "$3" >> "${started}"; sleep ${seconds}; echo "$3" >> "${ended}"; echo '${row}' ;;`,
      "esac",
    ].join("\n") + "\n",
  );
  chmodSync(bin, 0o755);
  const lines = (file: string) => (existsSync(file) ? readFileSync(file, "utf8").trim().split("\n").filter(Boolean) : []);
  const keys = ["GOVBOT_WORKSPACE", "GOVBOT_BIN", "GOVBOT_TUNE_WAIT_MS", "GOVBOT_NO_UPDATE_CHECK", "TMPDIR"];
  const saved = { ...process.env };
  Object.assign(process.env, { GOVBOT_WORKSPACE: ws, GOVBOT_BIN: bin, GOVBOT_TUNE_WAIT_MS: "100", GOVBOT_NO_UPDATE_CHECK: "1", TMPDIR: root });
  const done = () => {
    for (const k of keys) {
      if (saved[k] === undefined) delete process.env[k];
      else process.env[k] = saved[k];
    }
    rmSync(root, { recursive: true, force: true });
  };
  return { root, started: () => lines(started), ended: () => lines(ended), done };
}

const proposal = (word: string) => ({ description: "Housing", include_keywords: ["rent", word] });
const sleepMs = (ms: number) => new Promise((r) => setTimeout(r, ms));
const skipWin = { skip: process.platform === "win32" ? "the stub CLI is a sh script" : false };

test("a newer proposal for the same topic and state stops the older run, which leaves nothing behind", skipWin, async () => {
  const stub = scoringStub(2);
  try {
    // A call still waiting on the first proposal when the second arrives is told it was replaced.
    process.env.GOVBOT_TUNE_WAIT_MS = "10000";
    const waiting = previewTopicDefinition({ topic: "housing", jurisdiction: "il", definition: proposal("lease") });
    await sleepMs(300);
    process.env.GOVBOT_TUNE_WAIT_MS = "100";
    assert.equal(stub.started().length, 1);
    const second = await previewTopicDefinition({ topic: "housing", jurisdiction: "il", definition: proposal("tenant") });
    assert.match(second.text, /^Still scoring/);
    const replaced = await waiting;
    assert.ok(replaced.isError);
    assert.match(replaced.text, /newer proposal for this topic and state replaced this one/);
    assert.equal(stub.started().length, 2);
    // The same proposal again joins its run instead of starting a third.
    const again = await previewTopicDefinition({ topic: "housing", jurisdiction: "il", definition: proposal("tenant") });
    assert.match(again.text, /^Still scoring/);
    assert.equal(stub.started().length, 2, "an identical proposal reuses the run");
    await sleepMs(2500);
    assert.equal(stub.ended().length, 1, "the replaced run was killed before it could finish");
    const cacheFiles = readdirSync(cacheDir() ?? stub.root).filter((f) => f.endsWith(".jsonl") || f.endsWith(".tmp"));
    assert.equal(cacheFiles.length, 1, "only the finished run left scores behind");
    const done = await previewTopicDefinition({ topic: "housing", jurisdiction: "il", definition: proposal("tenant") });
    assert.match(done.text, /^housing in il, on /);
    assert.equal(stub.started().length, 2);
    // The replaced proposal was never scored, so asking for it again starts a run (replacing none).
    const back = await previewTopicDefinition({ topic: "housing", jurisdiction: "il", definition: proposal("lease") });
    assert.match(back.text, /^Still scoring/);
    assert.equal(stub.started().length, 3);
  } finally {
    stub.done();
  }
});

test("runs for other topics or states don't stop each other", skipWin, async () => {
  const stub = scoringStub(1);
  try {
    await Promise.all([
      previewTopicDefinition({ topic: "housing", jurisdiction: "il", definition: proposal("lease") }),
      previewTopicDefinition({ topic: "health", jurisdiction: "il", definition: proposal("lease") }),
      previewTopicDefinition({ topic: "housing", jurisdiction: "wi", definition: proposal("lease") }),
    ]);
    assert.equal(stub.started().length, 3);
    await sleepMs(1800);
    assert.equal(stub.ended().length, 3, "all three ran to the end");
  } finally {
    stub.done();
  }
});
