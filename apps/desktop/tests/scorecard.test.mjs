import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { readAudit } from "../src/politicians/audit.ts";
import { attendance, grade, issueArea, letterFor, sections, RULES } from "../src/home/scorecard.ts";
import { recommend, evidenceOf, RULE } from "../src/home/recommended.ts";
import { fileUrl, officialUrl } from "../src/home/sources.ts";

const il = readAudit(readFileSync(new URL("./fixtures/audit/audit.il.json", import.meta.url), "utf8"));
const cite = (n) => ({ repo: "il-104th", commit: "abc1234", path: `country:us/state:il/sessions/104th/bills/HB${n}/logs.json#L2`, source_url: `https://ilga.gov/${n}` });
const bill = (n, tags) => ({ jurisdiction: "il", session: "104th", identifier: `HB${n}`, title: `BILL ${n}`, deep_link: "", tags: tags.map((tag) => ({ tag, score: 0.8 })) });
const vote = (n, v, tags = ["housing"]) => ({ bill: bill(n, tags), vote: v, label: v, date: "2026-03-01", motion: "Third Reading", chamber: "lower", outcome: "pass", match: { confidence: "exact", method: "id" }, citation: cite(n) });
const spon = (n, role, tags = ["housing"]) => ({ bill: bill(n, tags), role, date: "2026-02-01", match: { confidence: "exact", method: "id" }, citation: cite(n) });
const person = (votes, sponsored, id = "p1") => ({
  politician: { id, name: "Pat Rep", party: "D", office: "state_house", office_label: "State House", chamber: "lower", district: "1", state: "il" },
  sponsored,
  votes,
  missed: { roll_calls: votes.length, not_voting: votes.filter((v) => v.vote === "not_voting").length, share: null },
  by_tag: {},
  notes: [],
});

test("letters follow the scorecard.v1 cutoffs", () => {
  assert.equal(RULES.version, "scorecard.v1");
  assert.deepEqual([0.95, 0.9, 0.85, 0.75, 0.65, 0.59, null].map(letterFor), ["A", "A", "B", "C", "D", "F", null]);
});

test("attendance counts every answer as voting and lists the missed votes", () => {
  const p = person([vote(1, "yes"), vote(2, "no"), vote(3, "other"), vote(4, "not_voting")], []);
  const a = attendance(p);
  assert.equal(a.value, 0.75);
  assert.equal(a.letter, "C");
  assert.equal(a.evidence.length, 1);
  assert.match(a.evidence[0].text, /^Didn't vote on HB4 BILL 4: Third Reading, 2026-03-01$/);
  assert.match(a.formula, /Voted on 3 of 4 recorded votes \(75%\)/);
  assert.equal(attendance(person([], [])).letter, null);
});

test("an issue grade is 60% voting on it and 40% writing its bills, a no counting like a yes", () => {
  // 3 of 4 votes (75%); 1 sponsored + 1 co-sponsored = 5 of 6 points.
  const p = person([vote(1, "yes"), vote(2, "no"), vote(3, "yes"), vote(4, "not_voting"), vote(5, "yes", ["schools"])], [spon(6, "primary"), spon(7, "cosponsor"), spon(8, "primary", ["schools"])]);
  const h = issueArea(p, "housing");
  assert.ok(Math.abs(h.value - (0.6 * 0.75 + 0.4 * (5 / 6))) < 1e-9);
  assert.equal(h.letter, "C");
  assert.equal(h.evidence.length, 6, "2 bills and 4 votes, the schools ones left out");
  assert.ok(h.evidence.every((e) => e.citation), "every item is cited");
  const allYes = issueArea(person([vote(1, "yes"), vote(2, "yes")], [spon(3, "primary"), spon(4, "primary")]), "housing");
  const allNo = issueArea(person([vote(1, "no"), vote(2, "no")], [spon(3, "primary"), spon(4, "primary")]), "housing");
  assert.equal(allYes.value, allNo.value, "involvement, never a stance");
  assert.equal(allYes.letter, "A");
});

test("an issue with no recorded votes has no letter, but says what they wrote", () => {
  const a = issueArea(person([vote(1, "yes", ["schools"])], [spon(2, "cosponsor")]), "housing");
  assert.equal(a.letter, null);
  assert.match(a.formula, /^Not enough data: no recorded votes on housing/);
  assert.match(a.formula, /0 bills sponsored and 1 co-sponsored on housing: 2 of 6 points/);
});

test("Politician Impact is 40% attendance and 60% the issue average, with what's there", () => {
  const p = person([vote(1, "yes"), vote(2, "not_voting", ["transit"])], [spon(3, "primary"), spon(4, "primary")]);
  const g = grade({ ...il, politicians: [p] }, ["housing", "transit", "guns"]).p1;
  // attendance 50%; housing 100%; transit 0% (missed its only vote, wrote nothing); guns: no data.
  assert.ok(Math.abs(g.value - (0.4 * 0.5 + 0.6 * 0.5)) < 1e-9);
  assert.equal(g.impact, "F");
  assert.deepEqual(g.areas.map((a) => a.letter), ["F", "A", "F", null]);
  const s = sections(g);
  assert.equal(s[0].heading, "Politician Impact");
  assert.equal(s.at(-1).letter, "Not enough data");
});

test("the IL fixture grades every politician with an impact letter and cited evidence", () => {
  const g = grade(il, il.tags);
  assert.equal(Object.keys(g).length, il.politicians.length);
  for (const p of il.politicians) {
    const card = g[p.politician.id];
    assert.equal(card.areas[0].key, "attendance");
    assert.equal(card.areas.length, 1 + il.tags.length);
    assert.ok(card.impact, `${p.politician.name} has an impact letter`);
    for (const a of card.areas) for (const e of a.evidence) assert.ok(e.citation?.path, `${a.label} evidence is cited`);
  }
});

test("recommendations: one per bill on your issues, newest action first, at most five", () => {
  const recs = recommend(il, il.tags);
  assert.ok(recs.length > 0 && recs.length <= 5);
  const keys = recs.map((r) => r.key);
  assert.equal(new Set(keys).size, keys.length);
  for (let i = 1; i < recs.length; i++) assert.ok(recs[i - 1].latest.date.slice(0, 10) >= recs[i].latest.date.slice(0, 10));
  for (const r of recs) {
    assert.ok(r.issues.length && r.issues.every((t) => il.tags.includes(t)));
    assert.ok(r.who.length);
    assert.ok(evidenceOf(r).every((e) => e.citation));
  }
  assert.deepEqual(recommend(il, ["guns"]), []);
  assert.match(RULE, /newest action/);
});

test("ties go to the bill more of your politicians acted on", () => {
  const f = (id, n, pid) => ({ date: "2026-05-01", kind: "voted", politician_id: pid, text: `x ${n}`, bill: bill(n, ["housing"]), citation: cite(n) });
  const a = { ...il, politicians: [person([], [], "a"), person([], [], "b")], feed: [f(1, 1, "a"), f(2, 2, "a"), f(3, 2, "b")] };
  assert.deepEqual(recommend(a, ["housing"]).map((r) => r.key), ["il/104th/HB2", "il/104th/HB1"]);
});

test("sources link the official record and the govbot data file at its commit", () => {
  assert.equal(fileUrl(cite(5)), "https://github.com/govbot-data/il-104th/blob/abc1234/country%3Aus/state%3Ail/sessions/104th/bills/HB5/logs.json#L2");
  assert.match(fileUrl({ repo: "il-legislation-data", path: "a/b.json" }), /^https:\/\/github.com\/govbot-history\/il-legislation-data\/blob\/HEAD\/a\/b.json$/);
  assert.equal(fileUrl(undefined), null);
  assert.equal(officialUrl({ text: "x", citation: cite(5) }), "https://ilga.gov/5");
  assert.equal(officialUrl({ text: "x", url: "javascript:alert(1)" }), null);
});

test("with 5+ in a chamber, letters go by rank: top 10% A ... bottom 15% F", async () => {
  const { percentile, peerLetter, basisLine } = await import("../src/home/scorecard.ts");
  assert.equal(percentile(5, [1, 2, 3, 4, 5]), 0.9);
  assert.equal(percentile(1, [1, 2, 3, 4, 5]), 0.1);
  assert.deepEqual([5, 4, 3, 2, 1].map((v) => peerLetter(v, [1, 2, 3, 4, 5])), ["A", "B", "C", "D", "F"]);
  // Five state reps with attendance 100, 90, 80, 70, 60 percent.
  const reps = [10, 9, 8, 7, 6].map((n, i) => person(Array.from({ length: 10 }, (_, j) => vote(j, j < n ? "yes" : "not_voting")), [], `r${i}`));
  const g = grade({ ...il, politicians: reps }, ["housing"]);
  assert.deepEqual(reps.map((_, i) => g[`r${i}`].areas[0].letter), ["A", "B", "C", "D", "F"]);
  assert.equal(g.r0.basis.kind, "peers");
  assert.match(basisLine(g.r0), /rank among the 5 State House members/);
  // Fewer than five: fixed cutoffs, and the drawer says why.
  const few = grade({ ...il, politicians: reps.slice(0, 2) }, ["housing"]);
  assert.equal(few.r1.areas[0].letter, "A", "90% is an A by the fixed cutoffs");
  assert.equal(few.r1.basis.kind, "fixed");
  assert.match(basisLine(few.r1), /only 2 State House members to rank against, fewer than 5/);
  assert.match(sections(few.r1)[0].notes[0], /fixed cutoffs/);
});

test("a cited commit GitHub no longer has links the file at HEAD", async () => {
  const { commitGone } = await import("../src/home/sources.ts");
  const calls = [];
  const fake = (status) => async (url) => (calls.push(url), { status });
  const c = { ...cite(9), commit: "gone123" };
  assert.equal(await commitGone(c, fake(404)), true);
  assert.equal(await commitGone(c, fake(200)), true, "cached per repo and commit");
  assert.equal(calls.length, 1);
  assert.equal(calls[0], "https://api.github.com/repos/govbot-data/il-104th/commits/gone123");
  assert.equal(await commitGone({ ...cite(9), commit: "here456" }, fake(200)), false);
  assert.equal(await commitGone({ ...cite(9), commit: "limited" }, fake(403)), false, "rate limited counts as there");
  assert.equal(await commitGone({ ...cite(9), commit: "offline" }, async () => { throw new Error("offline"); }), false);
  assert.match(fileUrl(c, true), /\/blob\/HEAD\//);
});
