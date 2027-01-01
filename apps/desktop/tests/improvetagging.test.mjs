import { test } from "node:test";
import assert from "node:assert/strict";
import { currentDefinition, handoffLine, improvePrompt } from "../src/home/improveTagging.ts";

const housing = {
  slug: "housing",
  label: "Housing",
  description: "Housing: rent and rental housing, tenants and landlords.",
  include_keywords: ["rent", "tenant", "eviction"],
  exclude_keywords: ["rental vehicle"],
  threshold: 0.72,
};

test("the request names the issue, the state, the definition and every tool in order", () => {
  const p = improvePrompt({ slug: "housing", label: "Housing", state: "il", stateName: "Illinois", preset: housing });
  assert.match(p, /my "Housing" issue \(topic name "housing"\) finds bills in Illinois \(il\)/);
  assert.match(p, /Keywords: rent, tenant, eviction\. Exclude words \(in a bill's title\): rental vehicle\. Threshold 0\.72\./);
  const at = (s) => p.indexOf(s);
  assert.ok(at("sample_topic_bills") < at("preview_topic_definition") && at("preview_topic_definition") < at("measure_topic_definition") && at("measure_topic_definition") < at("save_topic_definition"));
  assert.match(p, /only if I say yes/);
  assert.match(p, /not a side/);
  assert.match(p, /your judgements/);
});

test("the request says to use only the Govbot tools, with no Python or other script", () => {
  const p = improvePrompt({ slug: "housing", label: "Housing", state: "il", stateName: "Illinois", preset: housing });
  assert.match(p, /Use only the Govbot tools/);
  assert.match(p, /if a tool says it is still scoring, call it again/);
  assert.match(p, /don't run Python, Node, jq or any other script/);
});

test("an issue of the person's own is described in their words; a long keyword list is cut", () => {
  assert.match(currentDefinition("renter-protections", undefined, "rent caps and eviction limits"), /in my own words: "rent caps and eviction limits"/);
  assert.match(currentDefinition("x", undefined, undefined), /sample_topic_bills shows/);
  const many = { ...housing, include_keywords: Array.from({ length: 30 }, (_, i) => `word${i}`), exclude_keywords: [] };
  const d = currentDefinition("housing", many, undefined);
  assert.match(d, /word24 and 5 more\./);
  assert.doesNotMatch(d, /Exclude/);
});

test("the handoff line says what to do next", () => {
  assert.match(handoffLine(true, true), /Paste it into a new chat in Claude Desktop or Claude Code/);
  assert.match(handoffLine(true, false), /Connect Claude first/);
  assert.match(handoffLine(false, true), /Couldn't copy/);
});

test("an issue row's request names the bills its card counts", async () => {
  const { billsPlace } = await import("../src/home/improveTagging.ts");
  assert.deepEqual(billsPlace("state_house", "il", "Illinois"), { state: "il", stateName: "Illinois" });
  assert.deepEqual(billsPlace("us_senate", "il", "Illinois"), { state: "usa", stateName: "Congress" });
});

test("issue rows' sources offer Improve tagging quality; attendance doesn't", async () => {
  const { sections } = await import("../src/home/scorecard.ts");
  const g = { impact: null, value: null, formula: "", basis: { kind: "fixed", peers: 0, chamber: "State House" },
    areas: [{ key: "attendance", label: "Attendance", letter: null, value: null, formula: "", evidence: [] }, { key: "housing", label: "Housing", letter: "A", value: 1, formula: "", evidence: [] }] };
  const s = sections(g, (a) => (a.key === "attendance" ? undefined : { label: "Improve tagging quality", aria: `Improve tagging quality for ${a.label}`, run: async () => "Copied." }));
  assert.equal(s.find((x) => x.heading === "Attendance").action, undefined);
  assert.equal(s.find((x) => x.heading === "Housing").action.aria, "Improve tagging quality for Housing");
  assert.equal(await s.find((x) => x.heading === "Housing").action.run(), "Copied.");
  assert.equal(sections(g).find((x) => x.heading === "Housing").action, undefined, "nothing offered without a hand-off");
});
