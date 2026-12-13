import { test } from "node:test";
import assert from "node:assert/strict";
import { coverageSections, sessionName } from "../src/home/coverage.ts";

const nameOf = (c) => ({ il: "Illinois" })[c] ?? c.toUpperCase();
const coverage = {
  sessions: ["il/104th", "usa/119"], bills_scanned: 33000, bills_tagged: 1949, tagged_fraction: 0.5, notes: [],
  unscored: [{ tag: "transit", session: "chi/2023-2027" }],
  read: [
    { session: "il/104th", tag: "housing", file: "country:us/state:il/sessions/104th/tags/housing.tag.json", scored: 12780, bills: 12780, on_issue: 400 },
    { session: "il/104th", tag: "transit", file: "country:us/state:il/sessions/104th/tags/transit.tag.json", scored: 6390, bills: 12780, on_issue: 120 },
    { session: "usa/119", tag: "housing", file: "country:us/state:usa/sessions/119/tags/housing.tag.json", scored: 20220, bills: 20220, on_issue: 300 },
  ],
};

test("sessions read as places", () => {
  assert.equal(sessionName("il/104th", nameOf), "Illinois 104th");
  assert.equal(sessionName("usa/119", nameOf), "Congress 119");
  assert.equal(sessionName("chi/2023-2027", nameOf), "Chicago City Council 2023-2027");
});

test("each number on the coverage line lists the tag files it came from", () => {
  const [tagged, checked, scored] = coverageSections(coverage, nameOf);
  assert.equal(tagged.value, "1,949");
  assert.equal(tagged.evidence.length, 3);
  assert.match(tagged.evidence[0].text, /Illinois 104th, Housing: 400 bills on the issue \(tag file country:us\/state:il\/sessions\/104th\/tags\/housing\.tag\.json\)/);
  assert.ok(tagged.notes.some((n) => /Transit in Chicago City Council 2023-2027/.test(n)), tagged.notes.join());
  assert.equal(checked.value, "33,000");
  assert.deepEqual(checked.evidence.map((e) => e.text), ["Illinois 104th: 12,780 bills", "Congress 119: 20,220 bills"]);
  assert.equal(scored.value, "50%");
  assert.match(scored.evidence[1].text, /6,390 of 12,780 scored/);
});

test("an audit from an older govbot says why no files are listed", () => {
  const [tagged] = coverageSections({ ...coverage, read: undefined, unscored: [] }, nameOf);
  assert.equal(tagged.evidence.length, 0);
  assert.match(tagged.notes[0], /older govbot/);
});
