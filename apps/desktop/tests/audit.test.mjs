import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { askClaude, billRef, day, sourceLine, byOffice, coverageLine, initials, matchNote, missedLine, readAudit } from "../src/politicians/audit.ts";

const text = readFileSync(new URL("./fixtures/audit/audit.il.json", import.meta.url), "utf8");

test("the IL fixture reads, cards in office order", () => {
  const a = readAudit(text);
  const order = [...a.politicians].sort(byOffice).map((p) => p.politician.office);
  assert.deepEqual(order, ["state_house", "state_senate", "us_house", "us_senate", "us_senate"]);
  assert.throws(() => readAudit(JSON.stringify({ schema: 2 })), /can't read/);
});

test("a feed item opens its bill in the panel", () => {
  const a = readAudit(text);
  assert.deepEqual(billRef(a.feed[0].bill), {
    state: "usa", session: "119", bill: "SJRES 213", id: "SJRES 213",
    latest_action: "2026-12-02T05:00:00+00:00",
    latest_action_desc: "Motion to proceed to consideration of measure rejected in Senate by Yea-Nay Vote. 46 - 52. Record Vote Number: 285.",
  });
});

test("plain lines: missed votes, matches, coverage, initials, the question for Claude", () => {
  assert.equal(missedLine({ roll_calls: 2, not_voting: 1, share: 0.5 }), "Didn't vote in 1 of 2 recorded votes (50%)");
  assert.equal(missedLine({ roll_calls: 0, not_voting: 0, share: null }), "No recorded votes on your issues yet");
  assert.equal(missedLine({ roll_calls: 1, not_voting: 0, share: 0 }), "Voted in the one recorded vote on your issues");
  assert.equal(matchNote({ confidence: "exact", method: "bioguide" }), "");
  assert.equal(matchNote({ confidence: "high", method: "exact_name", as_written: "Margaret Croke" }, "Margaret Croke"), "");
  assert.equal(matchNote({ confidence: "high", method: "reversed_name", as_written: "Croke, Margaret" }, "Margaret Croke"), 'Name matched (written "Croke, Margaret")');
  assert.equal(matchNote({ confidence: "medium", method: "unique_surname", as_written: "Croke" }), 'Likely match (written "Croke"), check the record');
  assert.equal(coverageLine({ sessions: [], bills_scanned: 11200, bills_tagged: 142, tagged_fraction: 0.62, notes: [] }),
    "142 bills on your issues, out of 11,200 checked, 62% of them scored for your issues so far.");
  assert.match(coverageLine({ sessions: [], bills_scanned: 33106, bills_tagged: 60, tagged_fraction: 0.0047, notes: [] }), /under 1% of them scored/);
  assert.equal(initials("Margaret Croke"), "MC");
  assert.equal(initials("Dick Durbin Jr."), "DJ");
  const p = readAudit(text).politicians[0].politician;
  assert.match(askClaude(p, ["housing", "renter-protections"]), /^Use Govbot: audit Margaret Croke \(State House, district 12, IL\) on housing, renter protections\./);
});

test("what's missing is said plainly: seats, votes, bills on your issues", async () => {
  const { gaps } = await import("../src/politicians/audit.ts");
  const a = readAudit(text);
  assert.deepEqual(gaps(a, "Illinois"), [], "the fixture has every seat, votes and tagged bills");
  const noHouse = { ...a, politicians: a.politicians.filter((p) => p.politician.office !== "state_house") };
  assert.match(gaps(noHouse, "Illinois")[0], /State House seat in Illinois's list of legislators/);
  const oneSenator = { ...a, politicians: a.politicians.filter((p) => p.politician.name !== "Dick Durbin") };
  assert.match(gaps(oneSenator, "Illinois")[0], /U\.S\. Senate seat in Congress's list/);
  const noVotes = { ...a, politicians: a.politicians.map((p) => ({ ...p, votes: [], missed: { roll_calls: 0, not_voting: 0, share: null } })) };
  assert.deepEqual(gaps(noVotes, "Illinois"), ["The downloaded data has no recorded votes on your issues, so the cards show only what was sponsored."]);
  const unscored = { ...a, coverage: { ...a.coverage, bills_tagged: 0, tagged_fraction: null } };
  assert.match(gaps(unscored, "Illinois")[0], /has been checked against your issues yet/);
  const none = { ...a, coverage: { ...a.coverage, bills_tagged: 0, tagged_fraction: 1 } };
  assert.equal(gaps(none, "Illinois")[0], "None of the 33,106 downloaded bills matched your issues.");
  const partly = { ...a, coverage: { ...a.coverage, bills_tagged: 0, tagged_fraction: 0.4 } };
  assert.equal(gaps(partly, "Illinois")[0], "None of the bills checked so far matched your issues (40% of the downloaded bills have been checked).");
});

test("a card lists the bills they led first, then the newest", async () => {
  const { sponsoredFirst } = await import("../src/politicians/audit.ts");
  const s = (role, date, id) => ({ role, date, bill: { identifier: id } });
  assert.deepEqual(sponsoredFirst([s("cosponsor", "2026-03-01", "A"), s("primary", "2025-01-01", "B"), s("cosponsor", "2026-05-01", "C"), s("primary", "2026-01-01", "D")]).map((x) => x.bill.identifier), ["D", "B", "C", "A"]);
});

test("a vote or feed item repeated word for word is shown once", () => {
  const v = JSON.parse(text);
  const p = v.politicians.find((x) => x.votes.length);
  p.votes.push(structuredClone(p.votes[0]));
  v.feed.push(structuredClone(v.feed[0]));
  const a = readAudit(JSON.stringify(v));
  const q = a.politicians.find((x) => x.politician.id === p.politician.id);
  assert.equal(q.votes.length, p.votes.length - 1);
  assert.equal(a.feed.length, v.feed.length - 1);
  const keys = q.votes.map((x) => x.citation.path + x.date + x.motion);
  assert.equal(new Set(keys).size, keys.length, "the page's keys stay unique");
});

test("dates read as the day", () => {
  assert.equal(day("2026-06-18T15:01:00+00:00"), "2026-06-18");
  assert.equal(day("2025-02-07"), "2025-02-07");
  assert.equal(day(null), "");
});

test("a feed item says where it comes from in words", () => {
  const bill = { jurisdiction: "il" };
  assert.equal(sourceLine({ bill, citation: { repo: "il-104th", path: "country:us/state:il/sessions/104th/bills/SB1/metadata.json" } }, "Illinois"), "Source: Illinois bill record");
  assert.equal(sourceLine({ bill, citation: { repo: "il-104th", path: "country:us/state:il/sessions/104th/bills/SB1/vote_event_logs.jsonl#L3" } }, "Illinois"), "Source: Illinois vote record");
});

test("gaps explain seats a place doesn't have instead of calling the card missing", async () => {
  const { gaps } = await import("../src/politicians/audit.ts");
  const a = readAudit(readFileSync(new URL("./fixtures/audit/audit.il.json", import.meta.url), "utf8"));
  const ne = { ...a, state: "ne", politicians: a.politicians.filter((p) => p.politician.office !== "state_house") };
  assert.deepEqual(gaps(ne, "Nebraska", { state_house: false }), ["Nebraska has no State House, so there's no State House card."]);
  const dc = { ...a, state: "dc", politicians: a.politicians.filter((p) => p.politician.office === "us_house") };
  assert.deepEqual(gaps(dc, "District of Columbia", { state_house: false, state_senate: false }), [
    "District of Columbia has no State House, so there's no State House card.",
    "District of Columbia has no State Senate, so there's no State Senate card.",
    "District of Columbia has no U.S. Senators, so there are no U.S. Senate cards.",
  ]);
  const illinoisNoHouse = { ...a, politicians: a.politicians.filter((p) => p.politician.office !== "state_house") };
  assert.match(gaps(illinoisNoHouse, "Illinois", { state_house: true })[0], /card is missing/);
});
