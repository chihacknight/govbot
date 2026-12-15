import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { readAudit } from "../src/politicians/audit.ts";
import { attendance, grade, issueArea, letterFor, sections, RULES } from "../src/home/scorecard.ts";
import { recommend, evidenceOf, RULE } from "../src/home/recommended.ts";
import { fileUrl, linkLabel, officialLink } from "../src/home/sources.ts";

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

test("attendance counts every answer as voting and lists the missed votes; under 5 roll calls, no letter", () => {
  const p = person([vote(1, "yes"), vote(2, "no"), vote(3, "other"), vote(4, "not_voting"), vote(5, "yes")], []);
  const a = attendance(p);
  assert.equal(a.value, 0.8);
  assert.equal(a.letter, "B");
  assert.equal(a.evidence.length, 1);
  assert.match(a.evidence[0].text, /^Didn't vote on HB4 BILL 4: Third Reading, 2026-03-01$/);
  assert.match(a.formula, /Voted on 4 of 5 roll calls on your issues only/);
  const few = attendance(person([vote(1, "yes"), vote(2, "yes")], []));
  assert.equal(few.letter, null);
  assert.match(few.formula, /^Not enough data: 2 recorded votes .*fewer than 5/);
});

test("attendance comes from every roll call of the session when govbot gives it, whatever the issues", () => {
  const p = person([vote(1, "yes")], []);
  p.attendance = { roll_calls: 200, not_voting: 10, share: 0.05, sessions: ["il/104th"], missed_votes: [{ bill: bill(7, []), date: "2026-01-02", motion: "Third Reading", citation: cite(7) }] };
  const a = attendance(p);
  assert.equal(a.value, 0.95);
  assert.equal(a.letter, "A");
  assert.match(a.formula, /Voted on 190 of 200 roll calls in il\/104th, on every bill \(95%\)/);
  assert.equal(a.evidence[0].text, "Didn't vote on HB7 BILL 7: Third Reading, 2026-01-02");
  assert.ok(a.evidence[0].citation);
  assert.deepEqual(a.notes, ["1 of the 10 missed votes are listed."]);
  // The same person graded on other issues: attendance doesn't move.
  assert.equal(grade({ ...il, politicians: [p] }, ["guns"]).p1.areas[0].value, grade({ ...il, politicians: [p] }, ["housing"]).p1.areas[0].value);
});

test("an issue grade is 60% voting on it and 40% writing its bills, a no counting like a yes", () => {
  // 3 of 4 votes (75%); 1 sponsored + 1 co-sponsored = 5 of 6 points.
  const p = person([vote(1, "yes"), vote(2, "no"), vote(3, "yes"), vote(4, "not_voting"), vote(5, "yes", ["schools"])], [spon(6, "primary"), spon(7, "cosponsor"), spon(8, "primary", ["schools"])]);
  const h = issueArea(p, "housing");
  assert.ok(Math.abs(h.value - (0.6 * 0.75 + 0.4 * (5 / 6))) < 1e-9);
  assert.equal(h.letter, "C");
  assert.equal(h.evidence.length, 6, "2 bills and 4 votes, the schools ones left out");
  assert.ok(h.evidence.every((e) => e.citation), "every item is cited");
  const allYes = issueArea(person([vote(1, "yes"), vote(2, "yes"), vote(5, "yes")], [spon(3, "primary"), spon(4, "primary")]), "housing");
  const allNo = issueArea(person([vote(1, "no"), vote(2, "no"), vote(5, "no")], [spon(3, "primary"), spon(4, "primary")]), "housing");
  assert.equal(allYes.value, allNo.value, "involvement, never a stance");
  assert.equal(allYes.letter, "A");
});

test("an issue needs a recorded vote and 5 votes and bills together for a letter", () => {
  const none = issueArea(person([vote(1, "yes", ["schools"])], [spon(2, "cosponsor")]), "housing");
  assert.equal(none.letter, null);
  assert.match(none.formula, /^Not enough data: no recorded votes on housing/);
  assert.match(none.formula, /0 bills sponsored and 1 co-sponsored on housing: 2 of 6 points/);
  const thin = issueArea(person([vote(1, "yes"), vote(2, "yes")], [spon(3, "primary")]), "housing");
  assert.equal(thin.letter, null);
  assert.match(thin.formula, /2 recorded votes and 1 bill on housing, fewer than 5 together/);
});

test("Politician Impact is 40% attendance and 60% the graded issues, and needs both", () => {
  const votes = [1, 2, 3, 4].map((n) => vote(n, "yes")).concat([5, 6, 7, 8, 9, 10].map((n) => vote(n, "not_voting", ["transit"])));
  const p = person(votes, [spon(11, "primary"), spon(12, "primary")]);
  const g = grade({ ...il, politicians: [p] }, ["housing", "transit", "guns"]).p1;
  // attendance 40%; housing 100%; transit 0%; guns: no data.
  assert.ok(Math.abs(g.value - (0.4 * 0.4 + 0.6 * 0.5)) < 1e-9);
  assert.deepEqual(g.areas.map((a) => a.letter), ["F", "A", "F", null]);
  const s = sections(g);
  assert.equal(s[0].heading, "Overall involvement");
  assert.equal(s.at(-1).letter, "Too little to rate");
  const noIssue = grade({ ...il, politicians: [p] }, ["guns"]).p1;
  assert.equal(noIssue.impact, null);
  assert.match(noIssue.formula, /needs at least one of your issues rated/);
  const noAtt = grade({ ...il, politicians: [person([vote(1, "yes")], [spon(2, "primary"), spon(3, "primary"), spon(4, "primary"), spon(5, "primary")])] }, ["housing"]).p1;
  assert.equal(noAtt.impact, null);
  assert.match(noAtt.formula, /needs an attendance rating/);
});

test("the IL fixture grades every politician, each grade or 'not enough data' explained and cited", () => {
  const g = grade(il, il.tags);
  assert.equal(Object.keys(g).length, il.politicians.length);
  for (const p of il.politicians) {
    const c = g[p.politician.id];
    assert.equal(c.areas[0].key, "attendance");
    assert.equal(c.areas.length, 1 + il.tags.length);
    assert.ok(c.impact || /^Not enough data/.test(c.formula));
    for (const a of c.areas) {
      assert.ok(a.letter || /^Not enough data/.test(a.formula), `${a.label}: a letter or why not`);
      for (const e of a.evidence) assert.ok(e.citation?.path, `${a.label} evidence is cited`);
    }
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
  assert.deepEqual(officialLink({ text: "x", citation: cite(5) }), { url: "https://ilga.gov/5", host: "ilga.gov", official: true });
  assert.equal(officialLink({ text: "x", url: "javascript:alert(1)" }), null);
  assert.equal(officialLink({ text: "x", url: "https://user@evil.example/x" }), null);
  const other = officialLink({ text: "x", url: "https://evil.example/www.ilga.gov/x" });
  assert.equal(linkLabel(other), "Source page (evil.example)", "a host that isn't a government site is never called official");
  assert.equal(linkLabel(officialLink({ text: "x", url: "https://ilga.gov.evil.example/x" })), "Source page (ilga.gov.evil.example)");
  for (const u of ["https://www.federalregister.gov/d/1", "https://www.congress.gov/bill/1", "https://legis.state.ak.us/x", "https://www.chicityclerk.com/x", "https://chicityclerkelms.chicago.gov/Matter/?matterId=1"]) {
    assert.equal(officialLink({ text: "x", url: u }).official, true, u);
  }
  for (const u of ["https://www.opensecrets.org/x", "https://chicago.councilmatic.org/x", "https://example.com/x"]) {
    assert.equal(officialLink({ text: "x", url: u }).official, false, u);
  }
});

test("ranked against the whole chamber: top 10% A ... bottom 15% F; fewer than 5, fixed cutoffs", async () => {
  const { percentile, peerLetter, basisLine } = await import("../src/home/scorecard.ts");
  assert.equal(percentile(5, [1, 2, 3, 4, 5]), 1);
  assert.equal(percentile(1, [1, 2, 3, 4, 5]), 0);
  assert.equal(percentile(1, [1, 1, 1, 0.5, 0.2]), 1, "a tie at the top is still the top");
  assert.equal(peerLetter(1, [1, 1, 1, 1, 0.5, 0.2, 0.9, 1, 1, 1]), "A");
  assert.deepEqual([5, 4, 3, 2, 1].map((v) => peerLetter(v, [1, 2, 3, 4, 5])), ["A", "B", "C", "D", "F"]);
  // The chamber: five reps with attendance 100, 90, 80, 70, 60 percent.
  const reps = [10, 9, 8, 7, 6].map((n, i) => person(Array.from({ length: 10 }, (_, j) => vote(j, j < n ? "yes" : "not_voting")), [], `r${i}`));
  const chamber = { ...il, politicians: reps };
  // The person's own look has only their rep (r1, 90%): by the fixed cutoffs an A.
  const mine = { ...il, politicians: [reps[1]] };
  const fixed = grade(mine, ["housing"]);
  assert.equal(fixed.r1.areas[0].letter, "A");
  assert.equal(fixed.r1.basis.kind, "fixed");
  assert.match(basisLine(fixed.r1), /Fixed cutoffs, because no other State House member is here to rank against \(ranking needs 5\)/);
  // With the chamber: second of five, a B.
  const { peerTable } = await import("../src/home/scorecard.ts");
  const ranked = grade(mine, ["housing"], { state_house: peerTable(chamber, ["housing"]) });
  assert.equal(ranked.r1.areas[0].letter, "B");
  assert.equal(ranked.r1.basis.kind, "peers");
  assert.match(basisLine(ranked.r1), /rank among all 5 State House members/);
  assert.match(sections(ranked.r1)[0].notes[1], /rank among all 5/);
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

test("chamber rankings: one stamp per data and issues, kept as small tables between launches", async () => {
  const { stampOf, readRanks, withRank, CHAMBER_OF } = await import("../src/home/chambers.ts");
  const { peerTable } = await import("../src/home/scorecard.ts");
  assert.equal(CHAMBER_OF.state_house, "lower");
  assert.equal(stampOf(il, "state_house", ["schools", "housing"]), stampOf(il, "state_house", ["housing", "schools"]));
  assert.notEqual(stampOf(il, "state_house", ["housing"]), stampOf({ ...il, coverage: { ...il.coverage, bills_tagged: 1 } }, "state_house", ["housing"]));
  assert.notEqual(stampOf(il, "state_house", ["housing"], "a"), stampOf(il, "state_house", ["housing"], "b"), "new definitions never reuse an older ranking");
  const t = peerTable(il, il.tags);
  assert.equal(t.members, il.politicians.length);
  assert.deepEqual(t.keys, ["impact", "attendance", ...il.tags]);
  assert.ok(JSON.stringify(t).length < 2000, "a few numbers per member");
  // Ranking with the table gives the same letters as ranking with the full look.
  const five = { ...il, politicians: [0, 1, 2, 3, 4].map((i) => ({ ...il.politicians[0], politician: { ...il.politicians[0].politician, id: `x${i}`, office: "state_house" } })) };
  assert.deepEqual(grade(five, il.tags), grade(five, il.tags, { state_house: peerTable(five, il.tags) }));
  let saved = readRanks("not json");
  assert.deepEqual(saved, []);
  for (let i = 0; i < 15; i++) saved = withRank(saved, `s${i}`, t);
  assert.equal(saved.length, 12);
  assert.equal(saved.at(-1)[0], "s14");
  assert.equal(readRanks(JSON.stringify(withRank(saved, "s14", t))).length, 12, "the same stamp replaces, not adds");
});

test("the rule says who was ranked when some members have too few records", async () => {
  const { rankedAmong } = await import("../src/home/scorecard.ts");
  assert.equal(rankedAmong({ kind: "peers", peers: 59, graded: 59, chamber: "State Senate" }), "all 59 State Senate members");
  assert.equal(rankedAmong({ kind: "peers", peers: 118, graded: 75, chamber: "State House" }), "the 75 of 118 State House members with enough records");
});

test("#502 re-review: an empty column is no letter; the stamp moves with new roll calls; the drawer says who was ranked", async () => {
  const { peerLetter, peerTable, sections } = await import("../src/home/scorecard.ts");
  const { stampOf } = await import("../src/home/chambers.ts");
  assert.equal(peerLetter(1, []), null, "no one to rank against is not an A");
  assert.equal(peerLetter(null, [1, 2]), null);

  const office = "state_house";
  const p0 = person([1, 2, 3, 4, 5, 6].map((n) => vote(n, "yes")), [spon(7, "primary")]);
  const before = stampOf({ ...il, politicians: [p0] }, office, ["housing"]);
  const p1 = { ...p0, attendance: { roll_calls: 40, not_voting: 0, share: 0 } };
  assert.notEqual(stampOf({ ...il, politicians: [p1] }, office, ["housing"]), before, "new roll calls, new stamp");

  const people = [0, 1, 2, 3, 4, 5].map((i) => ({ ...p0, politician: { ...p0.politician, id: `m${i}`, name: `Member ${i}` } }));
  people[5] = { ...people[5], votes: [], sponsored: [], attendance: { roll_calls: 0, not_voting: 0, share: 0 } };
  const chamber = { ...il, politicians: people };
  const t = peerTable(chamber, ["housing"]);
  assert.deepEqual(t.left_out, ["Member 5: too few records"]);
  const g = grade({ ...il, politicians: [people[0]] }, ["housing"], { [office]: t })["m0"];
  assert.equal(g.basis.kind, "peers");
  const s = sections(g);
  assert.equal(s[1].heading, "Compared with");
  assert.equal(s[1].value, "5 of 6");
  assert.deepEqual(s[1].evidence.map((e) => e.text), ["Left out: Member 5: too few records"]);
});

test("no roll calls at all: the reason in words, and no number or letter anywhere on the card", async () => {
  const { noRollCalls, longDate, peerTable } = await import("../src/home/scorecard.ts");
  const none = (reason) => ({ ...person([], [spon(1, "primary"), spon(2, "primary")]), attendance: { roll_calls: 0, not_voting: 0, share: null, reason } });
  const speaker = none({ code: "speaker_not_listed", latest_roll_call: "2026-05-31" });
  const late = none({ code: "joined_after_latest_votes", started: "2026-06-25", latest_roll_call: "2026-05-31" });
  const missing = none({ code: "none_found", latest_roll_call: "2026-05-31" });
  assert.equal(longDate("2026-06-25"), "Jun 25, 2026");
  assert.equal(noRollCalls(speaker, "Illinois"), "Illinois's floor votes list every member but one, and it's this seat; the Speaker's votes usually aren't listed.");
  assert.equal(noRollCalls(late, "Illinois"), "Joined Jun 25, 2026, after the latest votes in the data (May 31, 2026).");
  assert.equal(noRollCalls(missing, "Illinois"), "No roll calls for them in the data on this computer (the latest is from May 31, 2026).");
  assert.equal(noRollCalls({ ...speaker, attendance: { ...speaker.attendance, roll_calls: 3, reason: null } }, "Illinois"), "");
  const g = grade({ ...il, politicians: [speaker] }, ["housing"], {}, "Illinois").p1;
  assert.equal(g.why, "Illinois's floor votes list every member but one, and it's this seat; the Speaker's votes usually aren't listed.");
  assert.equal(g.impact, null);
  assert.ok(g.areas.every((a) => a.letter === null && a.value === null), "no 0% and no letter");
  assert.match(sections(g)[1].formula, /^No rating: Illinois's floor votes list every member but one/);
  const fed = { ...late, politician: { ...late.politician, office: "us_house" } };
  assert.equal(grade({ ...il, politicians: [fed] }, ["housing"], {}, "Illinois").p1.why.startsWith("Joined"), true);
  assert.deepEqual(peerTable({ ...il, politicians: [speaker] }, ["housing"]).left_out, ["Pat Rep: the one seat the floor votes don't list (usually the Speaker's)"]);
});

test("a chamber with no roll calls at all: said once, no attendance grade, issues on sponsorship only", async () => {
  const { billsOnly, billsOnlyLine, noRollCalls } = await import("../src/home/scorecard.ts");
  const ma = (sponsored, id) => ({ ...person([], sponsored, id), attendance: { roll_calls: 0, not_voting: 0, share: null, reason: { code: "none_found" } } });
  const busy = ma([1, 2, 3, 4, 5].map((n) => spon(n, n < 3 ? "primary" : "cosponsor")), "a");
  const quiet = ma([spon(9, "primary")], "b");
  assert.ok(billsOnly(busy));
  assert.equal(noRollCalls(busy, "Massachusetts"), "", "no per-member none_found sentence");
  const g = grade({ ...il, state: "ma", politicians: [busy, quiet] }, ["housing"], {}, "Massachusetts");
  assert.equal(g.a.billsOnly, billsOnlyLine("Massachusetts"));
  assert.match(g.a.billsOnly, /^Massachusetts's records in govbot have no roll-call votes yet, so there's no attendance rating/);
  assert.equal(g.a.why, undefined);
  const [att, housing] = g.a.areas;
  assert.equal(att.letter, null);
  assert.ok(att.billsOnly);
  assert.equal(housing.billsOnly, true);
  assert.equal(housing.value, 1, "2 sponsored + 3 co-sponsored = 12 points, full marks at 6");
  assert.equal(housing.letter, "A");
  assert.match(housing.formula, /^Sponsorship only/);
  assert.equal(g.a.impact, null);
  assert.equal(g.b.areas[1].letter, null, "one bill is under the minimum");
  // A member whose chamber has roll calls but who has none is still explained per member.
  const solo = { ...person([], []), attendance: { roll_calls: 0, not_voting: 0, share: null, reason: { code: "none_found", latest_roll_call: "2026-05-31" } } };
  assert.ok(!billsOnly(solo));
  assert.match(noRollCalls(solo, "Illinois"), /^No roll calls for them/);
});

test("an alderperson's record is the Chicago City Council's, never Illinois's", async () => {
  const { placeOf } = await import("../src/home/scorecard.ts");
  assert.equal(placeOf("alderperson", "Illinois"), "Chicago City Council");
  assert.equal(placeOf("us_senate", "Illinois"), "Congress");
  assert.equal(placeOf("state_house", "Illinois"), "Illinois");
  const ald = { ...person([], []), politician: { ...person([], []).politician, office: "alderperson", office_label: "Alderperson" }, attendance: { roll_calls: 0, not_voting: 0, share: null, reason: { code: "none_found" } } };
  const g = grade({ ...il, politicians: [ald] }, ["housing"], {}, "Illinois").p1;
  assert.match(g.billsOnly, /^Chicago City Council's records in govbot/);
  assert.doesNotMatch(JSON.stringify(g), /Illinois/);
});

test("cards say issue names as the chips do, and a ranked row says its place", async () => {
  const { issueLabel, ordinal, place } = await import("../src/home/scorecard.ts");
  assert.equal(issueLabel("lgbtq"), "LGBTQ");
  assert.equal(issueLabel("technology"), "Technology & AI");
  assert.equal(issueLabel("renter-protections"), "Renter protections");
  assert.deepEqual([1, 2, 3, 4, 11, 12, 13, 21, 22, 23, 101, 111, 280].map(ordinal), ["1st", "2nd", "3rd", "4th", "11th", "12th", "13th", "21st", "22nd", "23rd", "101st", "111th", "280th"]);
  assert.deepEqual(place(0.97, [1, 1, 0.99, 0.97, 0.5]), { pos: 4, of: 5 });
  assert.deepEqual(place(1, [1, 1, 0.5]), { pos: 1, of: 3 }, "ties share the better place");
});

test("unscored notes become one plain line per place, with Sort them now", async () => {
  const { plainNotes } = await import("../src/home/notes.ts");
  const notes = [
    '"lgbtq" has not been scored for CHI 2023-2027 yet, so nothing there is counted for it.',
    '"israel" has not been scored for CHI 2023-2027 yet, so nothing there is counted for it.',
    '"israel" has not been scored for IL 103rd yet, so nothing there is counted for it.',
    "No usa bills are downloaded yet, so nothing from there is counted.",
  ];
  const out = plainNotes(notes, (c) => ({ il: "Illinois" })[c] ?? c);
  assert.equal(out.length, 3);
  assert.equal(out[0].text, notes[3]);
  assert.match(out[1].text, /^Chicago council matters aren't sorted by your issues yet/);
  assert.equal(out[1].sort, "chi");
  assert.match(out[2].text, /^Illinois's bills aren't sorted by one of your issues \(Israel\) yet/);
  assert.doesNotMatch(JSON.stringify(out.slice(1)), /CHI|scored/);
});

test("a ranked row's place has its source: what's ranked, among whom, everyone's number", async () => {
  const { peerTable, sections } = await import("../src/home/scorecard.ts");
  const p0 = person([1, 2, 3, 4, 5, 6].map((n) => vote(n, "yes")), [spon(7, "primary")]);
  const people = [0, 1, 2, 3, 4, 5].map((i) => ({ ...p0, politician: { ...p0.politician, id: `m${i}`, name: `Member ${i}` }, votes: p0.votes.map((v, k) => (k < i ? { ...v, vote: "not_voting" } : v)) }));
  const t = peerTable({ ...il, politicians: people }, ["housing"]);
  const g = grade({ ...il, politicians: [people[2]] }, ["housing"], { state_house: t }).m2;
  const housing = g.areas.find((a) => a.key === "housing");
  assert.deepEqual([housing.rank.pos, housing.rank.of], [3, 6]);
  const all = sections(g);
  const i = all.findIndex((s) => s.id === "place:housing");
  assert.equal(all[i].heading, "Housing: place in the State House");
  assert.equal(all[i].value, "3rd of 6");
  assert.match(all[i].formula, /^Ranked by Housing score, highest first, among the 6 State House members with this number/);
  assert.equal(all[i].evidence.length, 6);
  assert.match(all[i].evidence[2].text, /^3rd\. Member 2: \d+% \(this card\)$/);
  assert.match(all.find((s) => s.id === "place:attendance").formula, /^Ranked by attendance/);
  // A table kept from before names: the place still has its rule, and says the list comes later.
  const old = { ...t, names: undefined, ids: undefined };
  const s2 = sections(grade({ ...il, politicians: [people[2]] }, ["housing"], { state_house: old }).m2);
  assert.match(s2.find((s) => s.id === "place:housing").notes[1], /appears after the next ranking/);
  assert.match(all[i].notes[0], /^This card: \d+%, 3rd of 6\.$/);
});

test("no votes but 5+ bills: graded on the bills, marked bills only; fewer bills stay ungraded", () => {
  const five = [3, 4, 6, 7, 8].map((n) => spon(n, "primary"));
  const none = issueArea(person([], five), "housing");
  assert.equal(none.billsOnly, true);
  assert.equal(none.letter, "A");
  assert.equal(none.value, 1);
  assert.match(none.formula, /^Bills only: no recorded votes on housing in the downloaded data, so it's rated on the 5 bills they sponsored or co-sponsored/);
  assert.match(none.formula, /5 bills sponsored and 0 co-sponsored on housing: 15 points \(counted up to 6\) \(100%\)/);
  const two = issueArea(person([vote(1, "yes"), vote(2, "yes")], five), "housing");
  assert.ok(!two.billsOnly, "a few votes plus bills: graded on both, as before");
  assert.equal(two.letter, "A");
  const four = issueArea(person([], five.slice(0, 4)), "housing");
  assert.equal(four.letter, null, "the minimum stays 5");
  assert.ok(!four.billsOnly);
  const voted = issueArea(person([1, 2, 5, 9, 10].map((n) => vote(n, "yes")), five), "housing");
  assert.ok(!voted.billsOnly, "5 votes: graded on votes and bills as before");
});

test("a non-voting House delegate's attendance says why, not 'Not enough data'", async () => {
  const { isDelegate } = await import("../src/home/scorecard.ts");
  const at = (state, office = "us_house") => {
    const p = person([], []);
    return { ...p, politician: { ...p.politician, state, office } };
  };
  for (const s of ["dc", "as", "gu", "mp", "vi", "pr"]) assert.ok(isDelegate(at(s)), s);
  assert.ok(!isDelegate(at("il")));
  assert.ok(!isDelegate(at("dc", "state_house")));
  const a = attendance(at("dc"));
  assert.equal(a.letter, null);
  assert.equal(a.instead, "Can't vote on the floor");
  assert.match(a.formula, /^No attendance rating: Delegates can't vote on the House floor/);
  assert.match(attendance(at("pr")).formula, /Puerto Rico's Resident Commissioner can't vote/);
  const { peerTable } = await import("../src/home/scorecard.ts");
  assert.match(peerTable({ ...il, politicians: [at("dc")] }, ["housing"]).left_out[0], /: a delegate, who can't vote on the House floor$/);
});

test("bills-only rows rank only among bills-only rows; under 5 of them, fixed cutoffs, said so", async () => {
  const { peerTable, sections } = await import("../src/home/scorecard.ts");
  // m0-m5 voted on housing; b0-b(n-1) have no housing votes but 5+ housing bills.
  const voter = (i) => {
    const p = person([1, 2, 3, 4, 5, 6].map((n) => vote(n, i % 2 ? "yes" : "not_voting")), [spon(7, "primary")], `m${i}`);
    return { ...p, politician: { ...p.politician, name: `Voter ${i}` } };
  };
  const writer = (i) => {
    const p = person([1, 2, 3, 4, 5].map((n) => vote(n, "yes", ["schools"])), [10, 11, 12, 13, 14].map((n) => spon(n, i ? "cosponsor" : "primary")), `b${i}`);
    return { ...p, politician: { ...p.politician, name: `Writer ${i}` } };
  };
  const run = (n) => {
    const people = [...[0, 1, 2, 3, 4, 5].map(voter), ...Array.from({ length: n }, (_, i) => writer(i))];
    const t = peerTable({ ...il, politicians: people }, ["housing"]);
    return grade({ ...il, politicians: [people[6]] }, ["housing"], { state_house: t }).b0;
  };
  const g = run(5);
  const h = g.areas.find((a) => a.key === "housing");
  assert.equal(h.billsOnly, true);
  assert.equal(h.rank.billsOnly, true);
  assert.deepEqual([h.rank.pos, h.rank.of], [1, 5]);
  assert.ok(h.rank.list.every((m) => m.name.startsWith("Writer")), "no voters in a bills-only ranking");
  const sec = sections(g).find((s) => s.id === "place:housing");
  assert.equal(sec.heading, "Housing: place among bills-only members");
  assert.match(sec.value, /on bills only$/);
  assert.match(sec.formula, /members also rated on Housing by bills alone/);
  // The voters rank among voters only.
  const t2 = peerTable({ ...il, politicians: [...[0, 1, 2, 3, 4, 5].map(voter), writer(0)] }, ["housing"]);
  const v = grade({ ...il, politicians: [voter(1)] }, ["housing"], { state_house: t2 }).m1.areas.find((a) => a.key === "housing");
  assert.ok(v.rank.list.every((m) => m.name.startsWith("Voter")));
  // Fewer than 5 bills-only: fixed cutoffs, no place, a note.
  const few = run(2).areas.find((a) => a.key === "housing");
  assert.equal(few.rank, undefined);
  assert.equal(few.letter, "A");
  assert.match(few.notes.at(-1), /^Only \d+ State House members? (is|are) rated on Housing by bills alone, fewer than 5, so this level uses the fixed cutoffs/);
});

test("issues graded on bills alone stay out of Politician Impact", () => {
  const five = (tag) => [3, 4, 6, 7, 8].map((n) => spon(n, "primary", [tag]));
  const votes = [1, 2, 5, 9, 10].map((n) => vote(n, "yes"));
  // Housing from votes and bills; schools from bills alone.
  const p = person(votes, [...five("housing"), ...five("schools")].map((x, i) => ({ ...x, bill: { ...x.bill, id: `b${i}`, identifier: `HB${i}` } })));
  const g = grade({ ...il, politicians: [p] }, ["housing", "schools"]).p1;
  const [att, housing, schools] = g.areas;
  assert.ok(!housing.billsOnly);
  assert.ok(schools.billsOnly);
  assert.equal(g.value, 0.4 * att.value + 0.6 * housing.value, "only the vote-based issue is averaged");
  assert.match(g.formula, /average of 1 rated issue .*One issue rated on bills alone is left out of it/);
  // Only bills-only issues: no Impact, and it says why.
  const q = person(votes.map((v) => ({ ...v, bill: { ...v.bill, tags: ["other"] } })), five("schools"));
  const h = grade({ ...il, politicians: [q] }, ["schools"]).p1;
  assert.equal(h.areas[1].billsOnly, true);
  assert.equal(h.impact, null);
  assert.match(h.formula, /^Not enough data: Overall involvement needs at least one of your issues rated on votes, and none is\. One issue rated on bills alone is left out/);
});

test("a chamber ranking is dropped when its place's bills were being re-scored while it read them", async () => {
  const { scoringSince, taggedPlace } = await import("../src/home/chambers.ts");
  assert.equal(taggedPlace("us_house", "il"), "usa");
  assert.equal(taggedPlace("lower", "il"), "il");
  const j = (key, state, ended) => ({ key, state, ended });
  assert.equal(scoringSince([j("tag:usa|a,b|", "running", null)], "usa", 1000), true, "still running");
  assert.equal(scoringSince([j("tag:usa|a|", "done", 1500)], "usa", 1000), true, "finished while it read");
  assert.equal(scoringSince([j("tag:usa|a|", "done", 900)], "usa", 1000), false, "finished before it started");
  assert.equal(scoringSince([j("tag:il|a|", "running", null)], "usa", 1000), false, "another place");
  assert.equal(scoringSince([j("audit:il|x", "running", null)], "il", 1000), false, "not a tag job");
});

test("every row of a card opens the drawer at its own section", async () => {
  const { peerTable } = await import("../src/home/scorecard.ts");
  for (const peers of [false, true]) {
    const p = person([1, 2, 3, 4, 5, 6].map((n) => vote(n, "yes")), [spon(7, "primary")]);
    const people = peers ? [0, 1, 2, 3, 4, 5].map((i) => ({ ...p, politician: { ...p.politician, id: `m${i}` } })) : [p];
    const t = peerTable({ ...il, politicians: people }, ["housing", "schools"]);
    const g = Object.values(grade({ ...il, politicians: [people[0]] }, ["housing", "schools"], peers ? { state_house: t } : {}))[0];
    assert.equal(g.basis.kind, peers ? "peers" : "fixed");
    const all = sections(g);
    for (const a of g.areas) {
      assert.equal(all.find((s) => s.id === `area:${a.key}`)?.heading, a.label);
      if (a.rank) assert.match(all.find((s) => s.id === `place:${a.key}`).heading, new RegExp(`^${a.label}: place`));
    }
    assert.equal(all.some((s) => s.id === "ranked"), peers);
    assert.equal(new Set(all.map((s) => s.id)).size, all.length, "ids are unique");
  }
});

test("involvement, not merit: a letter shows as dots and a level word, and the card's words never grade", async () => {
  const { LEVELS, levelFor, legendLine, CUTOFFS_LINE, RANK_LINE, MIN_LINE } = await import("../src/home/scorecard.ts");
  assert.deepEqual(["A", "B", "C", "D", "F"].map((l) => levelFor(l)), [
    { dots: 5, word: "Very involved" },
    { dots: 4, word: "More involved" },
    { dots: 3, word: "Typical" },
    { dots: 2, word: "Less involved" },
    { dots: 1, word: "Least involved" },
  ]);
  assert.equal(levelFor(null), null);
  assert.equal(Object.keys(LEVELS).length, 5);
  for (const line of [CUTOFFS_LINE, RANK_LINE, MIN_LINE, legendLine("U.S. Senate")]) {
    assert.doesNotMatch(line, /\bgrade|\bletter|\bbeat|\bscore|impact\b|\b[ABCDF] (from|when)/i, line);
  }
  assert.equal(RANK_LINE, "Levels by rank among all members: Very involved when at or above 90% of the others, More involved 70%, Typical 40%, Less involved 15%, Least involved below.");
  assert.equal(CUTOFFS_LINE, "Levels by fixed cutoffs: Very involved from 90%, More involved 80%, Typical 70%, Less involved 60%, Least involved below.");
  assert.match(legendLine("U.S. Senate"), /other U\.S\. Senate members\. It says nothing about whether they voted well or got results\.$/);
});

test("95%+ attendance shows at least Typical, said so in the drawer; the letter and issue rows don't change", async () => {
  const { levelFor } = await import("../src/home/scorecard.ts");
  assert.deepEqual(levelFor("D", { key: "attendance", value: 0.97 }), { dots: 3, word: "Typical", note: "Shown as Typical: they voted on 97% of roll calls, and most members voted on even more." });
  assert.equal(levelFor("F", { key: "attendance", value: 0.95 }).word, "Typical");
  assert.equal(levelFor("D", { key: "attendance", value: 0.94 }).word, "Less involved", "under 95%: the level as ranked");
  assert.equal(levelFor("A", { key: "attendance", value: 0.99 }).word, "Very involved", "never lowers a level");
  assert.equal(levelFor("D", { key: "housing", value: 0.97 }).word, "Less involved", "issues: no floor");
  const p = person(Array.from({ length: 20 }, (_, i) => vote(i + 1, i === 0 ? "not_voting" : "yes")), []);
  const g = grade({ ...il, politicians: [p] }, ["housing"]).p1;
  g.areas[0].letter = "D"; // as a chamber ranking could give it
  const s = sections(g).find((x) => x.id === "area:attendance");
  assert.equal(s.letter, "Typical");
  assert.equal(s.notes.at(-1), "Shown as Typical: they voted on 95% of roll calls, and most members voted on even more.");
  assert.equal(g.areas[0].letter, "D", "the letter itself is untouched");
});

test("a row shows its counts, not a blended percent", () => {
  const five = [2, 3, 4, 5, 6].map((n) => spon(n, "primary"));
  assert.equal(issueArea(person([vote(1, "yes"), vote(7, "no"), vote(8, "not_voting")], [spon(2, "primary"), spon(3, "cosponsor")]), "housing").counts, "3 votes (1 missed), 2 bills");
  assert.equal(issueArea(person([vote(1, "yes")], [spon(2, "primary")]), "housing").counts, "1 vote, 1 bill");
  assert.equal(issueArea(person([], five), "housing").counts, "5 bills, no votes in data");
  const att = attendance(person([1, 2, 3, 4, 5].map((n) => vote(n, "yes")), []));
  assert.equal(att.counts, "Voted on 100% of roll calls");
});

test("a row's text: counts, then money linked by name beside them when there is some", async () => {
  const { rowText } = await import("../src/home/scorecard.ts");
  assert.equal(rowText({ value: 0.6, counts: "18 votes, 0 bills" }), "18 votes, 0 bills");
  assert.equal(rowText({ value: 0.6, counts: "18 votes, 0 bills", money: "$12k linked" }), "18 votes, 0 bills · $12k linked");
  assert.equal(rowText({ value: null, counts: "2 votes, 1 bill", money: "$12k linked" }), "Too little to rate");
  assert.equal(rowText({ value: null, instead: "Can't vote on the floor" }), "Can't vote on the floor");
});

test("a term that already ended is said on the card, with the date", async () => {
  const { termEndedLine } = await import("../src/home/scorecard.ts");
  assert.equal(termEndedLine("2026-12-05", "2026-12-14"), "Term ended Dec 5, 2026; the records haven't caught up yet.");
  assert.equal(termEndedLine("2027-05-17", "2026-12-14"), "", "not yet ended");
  assert.equal(termEndedLine("2026-12-14", "2026-12-14"), "", "the last day itself is still the term");
  assert.equal(termEndedLine(undefined, "2026-12-14"), "");
  assert.equal(termEndedLine("", "2026-12-14"), "");
  assert.equal(termEndedLine("soon", "2026-12-14"), "");
  assert.equal(termEndedLine("2026-12-05T00:00:00Z", "2026-12-14"), "Term ended Dec 5, 2026; the records haven't caught up yet.");
});

test("today is the person's own day, read when asked", async () => {
  const { todayLocal } = await import("../src/home/scorecard.ts");
  assert.match(todayLocal(), /^\d{4}-\d{2}-\d{2}$/);
});

test("the card says when the city's own list names someone else for the ward", async () => {
  const { cityListLine } = await import("../src/home/scorecard.ts");
  const c = { name: "Tester, Casey", checked_at: "2026-12-14T08:00:00Z", source_name: "City of Chicago Data Portal", source_url: "https://data.cityofchicago.org/d/x" };
  assert.equal(cityListLine({ name: "Old Alder", city_list: c }), "The city's own list shows Casey Tester for this ward, not Old Alder (checked Dec 14, 2026, from City of Chicago Data Portal).");
  assert.equal(cityListLine({ name: "Old Alder" }), "", "the city agrees: nothing");
  assert.equal(cityListLine({ name: "A", city_list: { ...c, name: "Madonna" } }).includes("shows Madonna for"), true, "no comma: as written");
  assert.match(cityListLine({ name: "A", city_list: { ...c, name: "Smith, Jr., Pat" } }), /shows Smith, Jr., Pat for/, "more than one comma: as written");
});
