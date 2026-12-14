import { test } from "node:test";
import assert from "node:assert/strict";
import { SECTION, cycleNote, dollars, employersRead, hasFec, individualShare, isUnavailable, moneySections, openSecretsUrl, pacShare, tieNote } from "../src/home/money.ts";
const sec = (s, id) => s.find((x) => x.id === id);

// Shaped like donors/<bioguide>.json (src-tauri/src/catalogs/donors.rs), with real FEC names.
const d = {
  schema: 1,
  shape: 3,
  bioguide: "K000391",
  fec_candidate_id: "H6IL08147",
  committee: { id: "C00575092", name: "FRIENDS OF RAJA FOR CONGRESS", fec_url: "https://www.fec.gov/data/committee/C00575092/?cycle=2026" },
  cycle: 2026,
  fetched_at: 1765584000,
  fetched: "2025-12-13",
  source: "OpenFEC API, api.open.fec.gov",
  totals: { receipts: 3916222.12, individuals: 3163235.47, pacs: 366600, parties: 0, candidate: 0, coverage_start: "2025-01-01", coverage_end: "2026-09-30", last_report: "OCTOBER QUARTERLY" },
  top_pacs: [
    { name: "NATIONAL ASSOCIATION OF REALTORS PAC", committee_id: "C00030718", total: 5000, count: 2, fec_url: "https://www.fec.gov/data/committee/C00030718/", filings: ["https://docquery.fec.gov/a"] },
    { name: "AMALGAMATED TRANSIT UNION COPE", committee_id: "C00001", total: 2500, count: 1, fec_url: "https://www.fec.gov/data/committee/C00001/", filings: [] },
    { name: "ALLIANT CREDIT UNION PAC", committee_id: "C00002", total: 1000, count: 1, fec_url: null, filings: [] },
  ],
  pacs_read: { rows: 20, of: 121 },
  employers_read: { rows: 40, of: 102 },
  top_employers: [
    { name: "KIRKLAND & ELLIS", total: 171125, count: 65 },
    { name: "CHICAGO POLICE DEPARTMENT", total: 3000, count: 4 },
  ],
  links: { fec_candidate: "https://www.fec.gov/data/candidate/H6IL08147/", fec_pacs: "https://www.fec.gov/data/receipts/?x", fec_employers: "https://www.fec.gov/data/receipts/individual-contributions/?y", fec_individuals: "https://www.fec.gov/data/receipts/individual-contributions/?z", opensecrets: "https://www.opensecrets.org/members-of-congress/summary?cid=N00033240" },
};

test("only members of Congress with a bioguide id have FEC money", () => {
  assert.equal(hasFec({ office: "us_house", bioguide: "K000391" }), true);
  assert.equal(hasFec({ office: "us_senate", bioguide: "D000563" }), true);
  assert.equal(hasFec({ office: "state_house", bioguide: "K000391" }), false);
  assert.equal(hasFec({ office: "us_house", bioguide: null }), false);
  assert.equal(hasFec({ office: "us_house", bioguide: "../x" }), false);
});

test("dollars", () => {
  assert.equal(dollars(3916222.12), "$3.9M");
  assert.equal(dollars(366600), "$366.6K");
  assert.equal(dollars(950.4), "$950");
  assert.equal(dollars(null), "not reported");
});

test("the drawer shows totals, both shares, givers, employers, the FEC's donor list and the fetch date", () => {
  const s = moneySections(d);
  assert.deepEqual(s.map((x) => x.heading), ["Raised in 2025-2026", "Share from PACs and from individuals", "Top PACs", "Top employers of individual donors", "Individual donors"]);
  assert.equal(new Set(s.map((x) => x.id)).size, 5, "each section has its own id for showAt");
  assert.equal(sec(s, SECTION.raised).value, "$3.9M");
  assert.match(s[0].notes[0], /fetched 2025-12-13/);
  assert.match(s[0].formula, /2025-01-01 to 2026-09-30/);
  assert.equal(sec(s, SECTION.share).value, "9% PACs, 81% individuals");
  assert.match(s[1].formula, /\$366\.6K from PACs ÷ \$3\.9M/);
  assert.equal(sec(s, SECTION.pacs).evidence[0].url, "https://docquery.fec.gov/a", "a committee links to its filings");
  assert.match(s[2].formula, /line 11C.*Read the 20 largest of 121 gifts/);
  assert.match(sec(s, SECTION.employers).formula, /over \$200.*Read the 40 largest of 102 employer names/);
  assert.equal(employersRead({ rows: 34, of: 34 }), "all 34 employer names");
  assert.equal(sec(s, SECTION.individuals).evidence[0].url, d.links.fec_individuals);
  assert.match(s[4].formula, /doesn't show donors' names/);
  const old = moneySections({ ...d, shape: 2 });
  assert.match(old[2].formula, /older saved copy/);
  const many = { ...d, top_pacs: Array.from({ length: 8 }, (_, i) => ({ name: `P${i}`, total: 1, count: 1 })) };
  assert.equal(moneySections(many)[2].evidence.length, 5, "five listed");
  const stale = moneySections({ ...d, stale: "demo key used up" });
  assert.match(stale[0].notes.at(-1), /demo key used up/);
  const none = moneySections({ ...d, top_pacs: [], top_employers: [] });
  assert.equal(none[2].evidence.length, 0);
});

test("the shares, and a cycle other than the current one", () => {
  assert.equal(pacShare(d), 9);
  assert.equal(individualShare(d), 81);
  assert.equal(pacShare({ ...d, totals: { ...d.totals, receipts: 0 } }), null);
  assert.equal(pacShare({ ...d, totals: { ...d.totals, pacs: null } }), null);
  assert.equal(cycleNote(d), "");
  assert.equal(cycleNote({ ...d, current_cycle: 2026 }), "");
  const early = { ...d, current_cycle: 2028, cycle_reason: "previous" };
  assert.equal(cycleNote(early), "No filings yet for 2027-2028; showing 2025-2026.");
  assert.ok(moneySections(early)[0].notes.includes(cycleNote(early)));
  const durbin = { ...d, cycle: 2020, current_cycle: 2026, cycle_reason: "last_election", current_receipts: 84100 };
  assert.equal(cycleNote(durbin), "2025-2026 so far: $84.1K. Showing 2019-2020, their last election.");
});

test("a tie at the top says how many, not who", () => {
  assert.equal(tieNote(d), "");
  assert.equal(tieNote({ ...d, pacs_at_top: 1 }), "");
  assert.equal(tieNote({ ...d, pacs_at_top: 14, pacs_read: { rows: 121, of: 121 } }), "14 committees gave $5.0K each, the most; 3 are listed.");
  assert.equal(tieNote({ ...d, pacs_at_top: 2, pacs_read: { rows: 121, of: 121 } }), "2 committees gave $5.0K each, the most.");
  assert.equal(tieNote({ ...d, pacs_at_top: 15, pacs_read: { rows: 100, of: 733 } }), "At least 15 committees gave $5.0K each, the most; 3 are listed.");
  assert.equal(tieNote({ ...d, top_pacs: [], pacs_at_top: 3 }), "");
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
