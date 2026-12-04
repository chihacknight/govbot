// `npm test`: the bill panel's logic (src/explorer/billPanel.ts) and cross-state search
// (src/explorer/search.ts). Node 22.18+ runs the .ts modules directly.
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  stageIndex, becameLaw, latestAction, newestFirst, sponsorGroups, docLinks, sourceLinks,
  countList, countSummary, votersByOption, votesNewestFirst, citationLine, STAGES,
} from "../src/explorer/billPanel.ts";
import { indexAll, searchAll } from "../src/explorer/search.ts";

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

const row = (state, id, title, extra = {}) => ({ state, session: "2025", id, bill: id.replace(/\s/g, ""), title, sponsors: [], path: "p", ...extra });
const ix = indexAll([
  { name: "Illinois", rows: [row("il", "SB 813", "Rent control", { sponsors: ["Jane Doe"], tags: ["housing"], latest_action: "2026-03-01" }), row("il", "HB 1", "Budget", { latest_action: "2026-05-01" })] },
  { name: "Wyoming", rows: [row("wy", "HB0001", "Rent stabilisation study", { tags: ["housing"], latest_action: "2026-04-01" })] },
]);

test("cross-state search needs every word and puts the newest first", () => {
  const f = searchAll(ix, "rent");
  assert.deepEqual(f.rows.map((r) => `${r.state}:${r.id}`), ["wy:HB0001", "il:SB 813"]);
  assert.equal(f.total, 2);
  assert.deepEqual(f.byState, { wy: 1, il: 1 });
  assert.deepEqual(searchAll(ix, "rent doe").rows.map((r) => r.id), ["SB 813"]);
  assert.deepEqual(searchAll(ix, "HOUSING illinois").rows.map((r) => r.id), ["SB 813"], "topic and state name, any case");
});

test("an id matches with or without its space, and nothing typed finds nothing", () => {
  assert.deepEqual(searchAll(ix, "sb813").rows.map((r) => r.id), ["SB 813"]);
  assert.deepEqual(searchAll(ix, "hb1").rows.map((r) => r.id), ["HB 1", "HB0001"].filter((x) => x === "HB 1"), "HB 1, not HB0001");
  assert.equal(searchAll(ix, "   ").total, 0);
  assert.equal(searchAll(ix, "zebra").total, 0);
  assert.equal(searchAll(ix, "!!!").total, 0, "punctuation alone finds nothing");
});

test("the limit cuts the list, not the count", () => {
  const f = searchAll(ix, "rent", 1);
  assert.equal(f.rows.length, 1);
  assert.equal(f.total, 2);
});

test("when the list is cut, every state keeps its newest matches", () => {
  const many = indexAll([
    { name: "Illinois", rows: Array.from({ length: 30 }, (_, i) => row("il", `HB ${i}`, "Act", { latest_action: `2026-06-${String(30 - i).padStart(2, "0")}` })) },
    { name: "Wyoming", rows: Array.from({ length: 3 }, (_, i) => row("wy", `HB ${i}`, "Act", { latest_action: `2025-01-0${i + 1}` })) },
  ]);
  const f = searchAll(many, "act", 12, 4);
  assert.equal(f.total, 33);
  assert.equal(f.rows.length, 12);
  assert.equal(f.rows.filter((r) => r.state === "wy").length, 3, "all three Wyoming bills are shown");
  assert.equal(f.rows.filter((r) => r.state === "il").length, 9);
  const il = f.rows.filter((r) => r.state === "il").map((r) => r.latest_action);
  assert.deepEqual(il, [...il].sort().reverse(), "newest first within a state");
  assert.deepEqual(f.rows.map((r) => r.latest_action), [...f.rows.map((r) => r.latest_action)].sort().reverse(), "still newest first overall");
});
