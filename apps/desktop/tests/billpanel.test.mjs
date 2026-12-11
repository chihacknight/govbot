// `npm test`: the bill panel's logic (src/explorer/billPanel.ts).
// Node 22.18+ runs the .ts modules directly.
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  stageIndex, becameLaw, latestAction, newestFirst, sponsorGroups, docLinks, sourceLinks,
  countList, countSummary, votersByOption, votesNewestFirst, citationLine, STAGES, stageLabels,
} from "../src/explorer/billPanel.ts";

const act = (description, date = "2026-01-01") => ({ description, date });

test("the status timeline reads the furthest stage from the actions", () => {
  assert.equal(stageIndex([]), 0);
  assert.equal(stageIndex([act("Filed")]), 0);
  assert.equal(stageIndex([act("Introduced"), act("Referred to Rules Committee")]), 1);
  assert.equal(stageIndex([act("Assigned to Judiciary"), act("Passed the House 90-3")]), 2);
  assert.equal(stageIndex([act("House passed"), act("Passed Senate")]), 3);
  assert.equal(stageIndex([act("Passed Senate"), act("Delivered to the Governor")]), 4);
  assert.equal(stageIndex([act("Public Act 104-0001")]), 4, "a law is past every stage");
  assert.equal(STAGES[stageIndex([act("Signed into law")])], "Governor");
  assert.equal(stageIndex([act("PASSED THE SENATE")]), 3, "any case");
  assert.equal(stageIndex([{ description: undefined }, {}]), 0, "missing descriptions");
});

test("the status timeline reads classifications and chambers first (real IL HB3815, 104th)", () => {
  const il = [
    { date: "2025-02-18", chamber: "lower", classification: ["introduction"], description: "Filed with the Clerk by Rep. Michael J. Kelly" },
    { date: "2025-02-18", chamber: "lower", classification: ["reading-1"], description: "First Reading" },
    { date: "2026-03-25", chamber: "lower", classification: [], description: "Do Pass / Short Debate Labor & Commerce Committee;  018-010-000" },
    { date: "2026-04-17", chamber: "lower", classification: ["passage", "reading-3"], description: "Third Reading - Short Debate - Passed 095-009-000" },
    { date: "2026-04-21", chamber: "upper", classification: ["introduction"], description: "Arrive in Senate" },
    { date: "2026-07-02", chamber: "upper", classification: ["referral-committee"], description: "Referred to Assignments" },
  ];
  assert.equal(STAGES[stageIndex(il.slice(0, 3))], "Committee");
  assert.equal(STAGES[stageIndex(il.slice(0, 4))], "Passed House", "IL's 'Third Reading ... Passed'");
  assert.equal(STAGES[stageIndex(il)], "Senate", "an action in the other chamber after passing");
  // The same IL wording without classifications still reads right.
  const plain = il.map(({ description }) => ({ description }));
  assert.equal(STAGES[stageIndex(plain.slice(0, 4))], "Passed House");
  assert.equal(STAGES[stageIndex(plain)], "Senate");
  // A passage only in one chamber, with later actions in the same chamber, stays there.
  assert.equal(stageIndex([{ chamber: "upper", classification: ["passage"] }, { chamber: "upper", classification: ["reading-1"] }]), 2);
  // Governor actions aren't "the other chamber".
  assert.equal(stageIndex([{ chamber: "lower", classification: ["passage"] }, { chamber: "executive", classification: [] }]), 2);
  assert.equal(stageIndex([{ chamber: "executive", classification: ["executive-signature"] }]), 4);
});

test("a Senate bill's timeline names the Senate first (real IL SB8, 104th)", () => {
  const sb8 = [
    { date: "2025-01-13", chamber: "upper", classification: ["reading-1"], description: "First Reading" },
    { date: "2025-04-03", chamber: "upper", classification: [], description: "Do Pass as Amended Executive;  009-004-000" },
    { date: "2025-04-10", chamber: "upper", classification: ["passage", "reading-3"], description: "Third Reading - Passed; 033-019-000" },
    { date: "2025-04-10", chamber: "lower", classification: ["introduction"], description: "Arrived in House" },
  ];
  const label = (acts) => stageLabels("upper")[stageIndex(acts, undefined, "upper")];
  assert.equal(label(sb8.slice(0, 2)), "Committee");
  assert.equal(label(sb8.slice(0, 3)), "Passed Senate");
  assert.equal(label(sb8), "House");
  // Without classifications, the wording is read in the Senate-first order too.
  const plain = sb8.map(({ description }) => ({ description }));
  assert.equal(label(plain.slice(0, 3)), "Passed Senate");
  assert.equal(label(plain), "House", "'Arrived in House' is the second chamber for a Senate bill");
  assert.equal(stageIndex([{ description: "Passed the House" }], undefined, "upper"), 3, "a Senate bill passing the House is in its second chamber");
  // A House bill keeps the House-first labels.
  assert.deepEqual(stageLabels("lower"), STAGES);
  assert.deepEqual(stageLabels(undefined), STAGES);
});

test("a bill of Congress ends with the President, and Public Law means it became law", () => {
  // Congress's last actions, as the usa-legislation repo has them (classified).
  const acts = [
    { description: "Introduced in House", classification: ["introduction"], chamber: "lower" },
    { description: "On passage Passed by voice vote.", classification: ["passage"], chamber: "lower" },
    { description: "Passed Senate without amendment by Unanimous Consent.", classification: ["passage"], chamber: "upper" },
    { description: "Presented to President.", classification: ["executive-receipt"] },
    { description: "Became Public Law No: 119-131.", classification: ["became-law"] },
  ];
  assert.equal(stageLabels("lower", "usa")[stageIndex(acts, undefined, "lower")], "President");
  assert.deepEqual(stageLabels("upper", "usa"), ["Introduced", "Committee", "Passed Senate", "House", "President"]);
  assert.equal(stageLabels("lower", "il").at(-1), "Governor");
  assert.deepEqual(STAGES.at(-1), "Governor", "the shared list is not changed");
  assert.ok(becameLaw("Became Public Law No: 119-131."));
});

test("future-dated actions don't count yet, for the stage or the latest action", () => {
  const acts = [
    { date: "2026-03-01", description: "Passed the House 90-3" },
    { date: "2026-03-05", description: "Referred to Senate Judiciary" },
    { date: "2026-09-01", description: "Hearing scheduled; Public Act if signed" },
  ];
  assert.equal(stageIndex(acts, "2026-04-01"), 2, "the September action is in the future");
  assert.equal(stageIndex(acts), 4, "without a today every action counts");
  assert.equal(latestAction(acts, "2026-04-01").date, "2026-03-05");
  assert.equal(latestAction([{ description: "undated" }], "2026-04-01").description, "undated");
});

test("Became law follows the site's wording", () => {
  assert.ok(becameLaw("Public Act 104-0100"));
  assert.ok(becameLaw("Governor Approved"));
  assert.ok(becameLaw("Chaptered by Secretary of State"));
  assert.ok(becameLaw("Signed into law"));
  assert.ok(!becameLaw("Sent to the Governor"));
  assert.ok(!becameLaw(undefined));
});

test("the latest action is the newest date, and the last listed on a tie", () => {
  const a = [act("a", "2026-02-01"), act("b", "2026-03-01"), act("c", "2026-03-01")];
  assert.equal(latestAction(a).description, "c");
  assert.deepEqual(newestFirst(a).map((x) => x.description), ["c", "b", "a"]);
  assert.equal(latestAction([]), undefined);
});

test("sponsors are split into primary and the rest, nameless ones dropped", () => {
  assert.deepEqual(
    sponsorGroups([
      { name: "Doe", primary: true },
      { name: "Roe", classification: "cosponsor" },
      { name: "Poe", classification: "primary" },
      { classification: "primary" },
    ]),
    { primary: ["Doe", "Poe"], other: ["Roe"] },
  );
});

test("only http(s) links are shown, from versions, documents and sources", () => {
  const docs = [
    { note: "Introduced", links: [{ url: "https://x.gov/a.pdf", media_type: "application/pdf" }, { url: "javascript:alert(1)" }] },
    { note: "Fiscal", links: [{ url: "file:///etc/passwd" }, { url: " http://x.gov/f.html " }] },
    { links: [{ url: "data:text/html,hi" }] },
  ];
  assert.deepEqual(docLinks(docs), [
    { label: "Introduced", url: "https://x.gov/a.pdf", type: "PDF" },
    { label: "Fiscal", url: "http://x.gov/f.html", type: "Web page" },
  ]);
  assert.deepEqual(
    sourceLinks([{ url: "https://a.gov/1" }, { url: "ftp://a.gov/2" }, { url: "https://a.gov/1" }], "https://a.gov/1"),
    [{ label: "a.gov", url: "https://a.gov/1" }],
  );
  assert.deepEqual(sourceLinks([], "javascript:x"), []);
});

test("vote counts and voters come in yes, no, then the rest", () => {
  assert.deepEqual(countList({ absent: 2, no: 14, yes: 43, odd: 1 }), [["yes", 43], ["no", 14], ["absent", 2], ["odd", 1]]);
  assert.equal(countSummary({ yes: 6, no: 0, "not voting": 0, absent: 2 }), "6 yes, 0 no, 2 absent");
  assert.equal(countSummary(undefined), "");
  assert.deepEqual(
    votersByOption([
      { option: "no", voter_name: "Zed" },
      { option: "yes", voter_name: "Bo" },
      { option: "yes", voter_name: "Al" },
      { voter_name: "Mo" },
    ]),
    [["yes", ["Al", "Bo"]], ["no", ["Zed"]], ["other", ["Mo"]]],
  );
  const v = [{ start_date: "2026-01-02", motion_text: "a" }, { start_date: "2026-03-01", motion_text: "b" }, { start_date: "2026-03-01", motion_text: "c" }];
  assert.deepEqual(votesNewestFirst(v).map((x) => x.motion_text), ["c", "b", "a"]);
});

test("the citation is one readable line", () => {
  assert.equal(citationLine({ repo: "wy-legislation", path: "a/b/metadata.json" }, "1d446ba"), "wy-legislation @ 1d446ba · a/b/metadata.json");
  assert.equal(citationLine({ repo: "wy-legislation", path: "p" }), "wy-legislation · p");
  assert.equal(citationLine(undefined), "");
});


test("an AI summary's small print says what it read, the model and the day", async () => {
  const { summaryDetails } = await import("../src/explorer/billPanel.ts");
  const { readFileSync } = await import("node:fs");
  const s = JSON.parse(readFileSync(new URL("./fixtures/ai-summary.json", import.meta.url), "utf8"));
  assert.equal(s.label, "AI summary");
  assert.equal(summaryDetails(s), "Based on the bill text (only the start of it, the bill is long). Model gemma3:4b, 2026-12-05.");
  assert.equal(summaryDetails({ ...s, truncated: false, based_on: "the official abstract" }), "Based on the official abstract. Model gemma3:4b, 2026-12-05.");
});
