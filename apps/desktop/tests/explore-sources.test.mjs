import { test } from "node:test";
import assert from "node:assert/strict";
import { countSections, topicSections } from "../src/explorer/sourcing.ts";
import { ordinal } from "../src/format.ts";

const il = { locale: "il", id: "x", sessions: ["104th"], repos: [{ repo: "il-104th", commit: "61bc7fb", cache: "hit", bills: 13252 }], topics: [{ topic: "housing", sessions: [{ session: "104th", bills: 13252, scored: 13000 }] }, { topic: "voting", sessions: [{ session: "104th", bills: 13252, scored: null }] }] };
const meta = (c) => (c === "il" ? il : undefined);
const places = [{ code: "il", name: "Illinois", stamp: "s" }, { code: "wy", name: "Wyoming", stamp: "s" }];

test("a place's count lists its repositories at their commits, with a link", () => {
  const [a, b] = countSections(places, meta);
  assert.equal(a.value, "13,252 bills");
  assert.equal(a.evidence[0].text, "il-104th @ 61bc7fb: 13,252 bills");
  assert.equal(a.evidence[0].url, "https://github.com/govbot-data/il-104th/tree/61bc7fb");
  assert.equal(b.evidence.length, 0, "unread place: nothing listed");
  assert.equal(b.empty, "Not read yet.");
});

test("topics: the rule first, then each place and session with how many were checked", () => {
  const s = topicSections(places, meta, (t) => t.toUpperCase());
  assert.equal(s[0].heading, "How topics are decided");
  assert.match(s[0].formula, /title, subjects and summary against the topic's keywords/);
  assert.match(s[0].formula, /counted under each/);
  assert.match(s[0].formula, /Only bills that were checked/);
  assert.equal(s[1].heading, "HOUSING");
  assert.equal(s[1].evidence[0].text, "Illinois, 104th: 13,252 bills, 13,000 checked");
  assert.equal(s[2].evidence[0].text, "Illinois, 104th: 13,252 bills, not checked for this topic");
});

test("a session number reads as an ordinal", () => {
  assert.deepEqual(["84", "1", "2", "3", "11", "12", "13", "21", "104", "112", "2025-2026", "current"].map(ordinal), ["84th", "1st", "2nd", "3rd", "11th", "12th", "13th", "21st", "104th", "112th", "2025-2026", "current"]);
});

test("a roll call whose totals and listed names disagree says so", async () => {
  const { tallyDisagreement } = await import("../src/explorer/billPanel.ts");
  const names = (o, n) => Array.from({ length: n }, () => ({ option: o, voter_name: "x" }));
  assert.equal(tallyDisagreement({ counts: { yes: 2, no: 1 }, votes: [...names("yes", 2), ...names("no", 1)] }), "");
  assert.equal(tallyDisagreement({ counts: { yes: 2 } }), "", "no names listed: nothing to compare");
  assert.equal(tallyDisagreement({ counts: { yes: 3, no: 1 }, votes: [...names("yes", 2), ...names("no", 1)] }), "The recorded totals and the names listed differ: 3 yes recorded, 2 named.");
  // Congress counts "absent", the names say "not voting": the same people, not a disagreement.
  assert.equal(tallyDisagreement({ counts: { yes: 2, no: 1, absent: 4 }, votes: [...names("yes", 2), ...names("no", 1), ...names("not voting", 4)] }), "");
  assert.equal(tallyDisagreement({ counts: { yes: 2, "not voting": 3 }, votes: [...names("yes", 2), ...names("abstain", 1), ...names("absent", 2)] }), "");
  assert.equal(tallyDisagreement({ counts: { yes: 2, absent: 4 }, votes: [...names("yes", 2), ...names("not voting", 3)] }), "The recorded totals and the names listed differ: 4 other recorded, 3 named.");
});

test("Chicago is credited to DataMade and has no repository link", () => {
  const chi = { locale: "chi", id: "y", sessions: [], topics: [], repos: [{ repo: "chi-legislation", commit: "abc1234", cache: "hit", bills: 40 }] };
  const [c] = countSections([{ code: "chi", name: "Chicago City Council", stamp: "s" }], () => chi);
  assert.equal(c.evidence[0].text, "chi-legislation @ abc1234: 40 bills");
  assert.equal(c.evidence[0].url, undefined);
  assert.match(c.notes[0], /DataMade/);
  assert.doesNotMatch(c.notes[0], /Open States/);
});

test("bills not checked for a chosen topic are those in neither tags nor tags_below_threshold", async () => {
  const { notChecked } = await import("../src/explorer/explorer.ts");
  const r = (id, session, tags, below) => ({ state: "usa", session, id, bill: id, title: id, sponsors: [], path: "p", tags, tags_below_threshold: below });
  const rows = [r("A", "119", ["housing"], []), r("B", "119", [], ["housing"]), r("C", "119", [], []), r("D", "119", ["voting"], []), r("E", "118", [], [])];
  assert.deepEqual(notChecked(rows, ["housing"], "").map((x) => x.id), ["C", "D", "E"]);
  assert.deepEqual(notChecked(rows, ["housing"], "119").map((x) => x.id), ["C", "D"]);
  assert.deepEqual(notChecked(rows, ["housing", "voting"], "119").map((x) => x.id), ["A", "B", "C", "D"], "missing any chosen topic");
  assert.deepEqual(notChecked(rows, [], ""), []);
});
