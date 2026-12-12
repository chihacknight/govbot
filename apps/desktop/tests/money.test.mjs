import { test } from "node:test";
import assert from "node:assert/strict";
import { dollars, hasFec, isUnavailable, linkIssues, linkWord, moneySections, openSecretsUrl, topPacLine } from "../src/home/money.ts";

// Shaped like donors/<bioguide>.json (src-tauri/src/donors.rs), with real FEC names.
const d = {
  schema: 1,
  bioguide: "K000391",
  fec_candidate_id: "H6IL08147",
  committee: { id: "C00575092", name: "FRIENDS OF RAJA FOR CONGRESS", fec_url: "https://www.fec.gov/data/committee/C00575092/?cycle=2026" },
  cycle: 2026,
  fetched_at: 1765584000,
  fetched: "2026-12-12",
  source: "OpenFEC API, api.open.fec.gov",
  totals: { receipts: 3916222.12, individuals: 3163235.47, pacs: 366600, parties: 0, candidate: 0, coverage_start: "2025-01-01", coverage_end: "2026-09-30", last_report: "OCTOBER QUARTERLY" },
  top_pacs: [
    { name: "NATIONAL ASSOCIATION OF REALTORS PAC", committee_id: "C00030718", total: 5000, count: 2, fec_url: "https://www.fec.gov/data/committee/C00030718/", filings: ["https://docquery.fec.gov/a"] },
    { name: "AMALGAMATED TRANSIT UNION COPE", committee_id: "C00001", total: 2500, count: 1, fec_url: "https://www.fec.gov/data/committee/C00001/", filings: [] },
    { name: "ALLIANT CREDIT UNION PAC", committee_id: "C00002", total: 1000, count: 1, fec_url: null, filings: [] },
  ],
  pacs_read: { rows: 100, of: 121 },
  top_employers: [
    { name: "KIRKLAND & ELLIS", total: 171125, count: 65 },
    { name: "CHICAGO POLICE DEPARTMENT", total: 3000, count: 4 },
  ],
  links: { fec_candidate: "https://www.fec.gov/data/candidate/H6IL08147/", fec_pacs: "https://www.fec.gov/data/receipts/?x", fec_employers: "https://www.fec.gov/data/receipts/individual-contributions/?y", opensecrets: "https://www.opensecrets.org/members-of-congress/summary?cid=N00033240" },
};

test("only members of Congress with a bioguide id have FEC money", () => {
  assert.equal(hasFec({ office: "us_house", bioguide: "K000391" }), true);
  assert.equal(hasFec({ office: "us_senate", bioguide: "D000563" }), true);
  assert.equal(hasFec({ office: "state_house", bioguide: "K000391" }), false);
  assert.equal(hasFec({ office: "us_house", bioguide: null }), false);
  assert.equal(hasFec({ office: "us_house", bioguide: "../x" }), false);
});

test("names link to issues by whole words", () => {
  assert.equal(linkWord("NATIONAL ASSOCIATION OF REALTORS PAC", "housing"), "realtor*");
  assert.equal(linkWord("AMALGAMATED TRANSIT UNION COPE", "transit"), "transit");
  assert.equal(linkWord("AMALGAMATED TRANSIT UNION COPE", "labor"), "union");
  assert.equal(linkWord("ALLIANT CREDIT UNION PAC", "labor"), null, "a credit union isn't labor");
  assert.equal(linkWord("UNION PACIFIC CORP FUND", "labor"), null);
  assert.equal(linkWord("UNION PACIFIC CORP FUND", "transit"), "union pacific");
  assert.equal(linkWord("BUSINESS ROUNDTABLE", "transit"), null, "no word inside another");
  assert.equal(linkWord("TAXPAYERS FOR X", "taxes"), "tax*");
  assert.equal(linkWord("CHICAGO POLICE DEPARTMENT", "policing"), "police");
  assert.equal(linkWord("NATIONAL RIFLE ASSN", "guns"), "rifle");
  assert.equal(linkWord("SUNRISE BAKERY", "housing"), null);
  // An issue of one's own uses its own words.
  assert.equal(linkWord("AMERICAN BEEKEEPING FEDERATION PAC", "beekeeping-rules"), "beekeeping");
  assert.equal(linkWord("AMERICAN BEEKEEPING FEDERATION PAC", "bees"), null, "too short to match safely");
});

test("linked givers add up per issue, issues with none left out", () => {
  const l = linkIssues(d, ["housing", "transit", "policing", "climate"]);
  assert.deepEqual(l.map((x) => [x.issue, x.total]), [["housing", 5000], ["transit", 2500], ["policing", 3000]]);
  assert.equal(l[2].givers[0].kind, "employer");
  assert.equal(l[2].givers[0].url, d.links.fec_employers);
  assert.equal(l[0].givers[0].url, "https://www.fec.gov/data/committee/C00030718/");
});

test("dollars", () => {
  assert.equal(dollars(3916222.12), "$3.9M");
  assert.equal(dollars(366600), "$366.6K");
  assert.equal(dollars(950.4), "$950");
  assert.equal(dollars(null), "not reported");
});

test("the drawer shows totals, givers, links and the fetch date", () => {
  const s = moneySections(d, ["housing", "voting"], (i) => i.toUpperCase());
  assert.deepEqual(s.map((x) => x.heading), ["Raised this cycle", "Top PACs", "Top employers of individual donors", "Linked by name to HOUSING"]);
  assert.equal(s[0].value, "$3.9M");
  assert.match(s[0].notes[0], /fetched 2026-12-12/);
  assert.match(s[0].formula, /2025-01-01 to 2026-09-30/);
  assert.equal(s[1].evidence[0].url, "https://docquery.fec.gov/a", "a PAC links to its filing");
  assert.equal(s[1].evidence[2].url, undefined);
  assert.match(s[1].formula, /100 largest of 121/);
  assert.match(s[3].formula, /says nothing about how anyone voted/);
  assert.match(s[3].evidence[0].text, /matched "realtor"/);
  const stale = moneySections({ ...d, stale: "demo key used up" }, [], String);
  assert.match(stale[0].notes[1], /demo key used up/);
  const none = moneySections({ ...d, top_pacs: [], top_employers: [] }, ["housing"], String);
  assert.equal(none.length, 3);
  assert.equal(none[1].evidence.length, 0);
});

test("a tie at the top names no PAC", () => {
  assert.equal(topPacLine(d), "Top PAC: NATIONAL ASSOCIATION OF REALTORS PAC ($5.0K).");
  const pac = (name) => ({ name, total: 5000, count: 2 });
  const tied = { ...d, top_pacs: [pac("ABBVIE PAC"), pac("HUMANA PAC")], pacs_at_top: 14 };
  assert.equal(topPacLine(tied), "At least 14 PACs gave the most, $5.0K each.", "only 100 of 121 receipts read");
  assert.equal(topPacLine({ ...tied, pacs_read: { rows: 50, of: 50 } }), "14 PACs gave the most, $5.0K each.");
  const old = { ...tied, pacs_at_top: undefined, pacs_read: { rows: 2, of: 2 } };
  assert.equal(topPacLine(old), "2 PACs gave the most, $5.0K each.", "older saved files count the list");
  assert.equal(topPacLine({ ...d, top_pacs: [] }), "");
});

test("with no FEC data the row still links to OpenSecrets", () => {
  const limited = { schema: 1, bioguide: "D000096", unavailable: "FEC limit reached, try again in an hour.", limited: true, error: "x", links: { opensecrets: null } };
  assert.equal(isUnavailable(limited), true);
  assert.equal(isUnavailable(d), false);
  assert.equal(openSecretsUrl(limited, "Danny K. Davis"), "https://www.opensecrets.org/search?q=Danny%20K.%20Davis");
  assert.equal(openSecretsUrl({ ...limited, links: { opensecrets: "https://os/x" } }, "n"), "https://os/x");
  assert.equal(openSecretsUrl(d, "n"), d.links.opensecrets);
  assert.match(openSecretsUrl(null, "Tammy Duckworth"), /q=Tammy%20Duckworth$/);
});
