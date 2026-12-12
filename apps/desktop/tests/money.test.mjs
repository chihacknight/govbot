import { test } from "node:test";
import assert from "node:assert/strict";
import { cycleNote, dollars, hasFec, isUnavailable, moneySections, openSecretsUrl, pacShare, topPacLine } from "../src/home/money.ts";

// Shaped like donors/<bioguide>.json (src-tauri/src/donors.rs), with real FEC names.
const d = {
  schema: 1,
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

test("dollars", () => {
  assert.equal(dollars(3916222.12), "$3.9M");
  assert.equal(dollars(366600), "$366.6K");
  assert.equal(dollars(950.4), "$950");
  assert.equal(dollars(null), "not reported");
});

test("the drawer shows totals, the PAC share, givers, links and the fetch date", () => {
  const s = moneySections(d);
  assert.deepEqual(s.map((x) => x.heading), ["Raised this cycle", "Share from PACs", "Top PACs", "Top employers of individual donors"]);
  assert.equal(s[0].value, "$3.9M");
  assert.match(s[0].notes[0], /fetched 2025-12-13/);
  assert.match(s[0].formula, /2025-01-01 to 2026-09-30/);
  assert.equal(s[1].value, "9%");
  assert.match(s[1].formula, /\$366\.6K from PACs ÷ \$3\.9M/);
  assert.equal(s[2].evidence[0].url, "https://docquery.fec.gov/a", "a PAC links to its filing");
  assert.equal(s[2].evidence[2].url, undefined);
  assert.match(s[2].formula, /100 largest of 121 receipts, so these totals are a lower bound/);
  assert.ok(!JSON.stringify(s).includes("linked"), "no issue links in pass 1");
  const stale = moneySections({ ...d, stale: "demo key used up" });
  assert.match(stale[0].notes.at(-1), /demo key used up/);
  const none = moneySections({ ...d, top_pacs: [], top_employers: [] });
  assert.equal(none[2].evidence.length, 0);
});

test("the PAC share and a new cycle with no filings", () => {
  assert.equal(pacShare(d), 9);
  assert.equal(pacShare({ ...d, totals: { ...d.totals, receipts: 0 } }), null);
  assert.equal(pacShare({ ...d, totals: { ...d.totals, pacs: null } }), null);
  assert.equal(cycleNote(d), "");
  assert.equal(cycleNote({ ...d, current_cycle: 2026 }), "");
  const early = { ...d, current_cycle: 2028 };
  assert.equal(cycleNote(early), "No filings yet for 2027-2028; showing 2025-2026.");
  assert.ok(moneySections(early)[0].notes.includes(cycleNote(early)));
});

test("a tie at the top names no PAC", () => {
  assert.equal(topPacLine(d), "Top PAC: NATIONAL ASSOCIATION OF REALTORS PAC, $5.0K (of the 100 largest PAC receipts).");
  const pac = (name) => ({ name, total: 5000, count: 2 });
  const tied = { ...d, top_pacs: [pac("ABBVIE PAC"), pac("HUMANA PAC")], pacs_at_top: 14 };
  assert.equal(topPacLine(tied), "At least 14 PACs gave the most, $5.0K each (of the 100 largest PAC receipts).", "only 100 of 121 receipts read");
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
