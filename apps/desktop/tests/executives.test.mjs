import { test } from "node:test";
import assert from "node:assert/strict";
import { countLine, lookedFor, sections, sourceLine, split, title } from "../src/home/executives.ts";
import { loadOrders } from "../src/home/execOrders.ts";

const cite = { repo: "il-104th", commit: "abc", path: "country:us/state:il/sessions/104th/bills/SB1/metadata.json", source_url: "https://ilga.gov/x" };
const bill = (id, tags) => ({ jurisdiction: "il", session: "104th", identifier: id, title: `${id} title`, deep_link: `govbot://bill/il/104th/${id}`, tags: tags.map((t) => ({ tag: t, score: 0.9 })) });
const official = (over = {}) => ({ office: "governor", label: "Governor", level: "state", place: "il", name: "J. B. Pritzker", party: "Democratic", start: "2019-01-14", end: "2027-01-04", source_url: "https://github.com/openstates/people/blob/main/data/il/executive/x.yml", source_note: "Open States people (CC0)", ...over });
const governor = {
  official: official(),
  covered: true,
  did: [
    { kind: "signed", date: "2026-08-21", text: 'J. B. Pritzker signed SB1 "SB1 title"', action: "Governor Approved", bill: bill("SB1", ["housing"]), match: { method: "executive_action" }, citation: cite },
    { kind: "vetoed", date: "2026-08-01", text: 'J. B. Pritzker vetoed SB2 "SB2 title"', action: "Governor Vetoed", bill: bill("SB2", ["housing", "transit"]), match: { method: "executive_action" }, citation: cite },
    { kind: "signed", date: "2026-07-01", text: 'J. B. Pritzker signed SB3 "SB3 title"', action: "Governor Approved", bill: bill("SB3", ["housing"]), match: { method: "executive_action" }, citation: cite },
  ],
  by_tag: { housing: { signed: 2, vetoed: 1 }, transit: { vetoed: 1 } },
  notes: [],
};
const order = (issue) => ({ document_number: "d1", number: "14441", title: "Housing Costs", signed: "2026-12-09", published: null, president: "Donald Trump", html_url: "https://www.federalregister.gov/d/1", pdf_url: null, matches: [{ issue, label: "Housing", keywords: ["housing"] }] });

test("counts read as plain words, singular and plural, executive orders only for the President", () => {
  assert.equal(countLine(governor, "housing"), "2 signed · 1 vetoed");
  assert.equal(countLine(governor, "transit"), "1 vetoed");
  assert.equal(countLine(governor, "schools"), "");
  assert.equal(countLine(governor, "housing", [order("housing")]), "2 signed · 1 vetoed", "a Governor has no executive orders here");
  const president = { ...governor, official: official({ office: "president", label: "President", level: "federal", place: "us" }), by_tag: { housing: { signed: 1 } } };
  assert.equal(countLine(president, "housing", [order("housing"), order("housing")]), "1 signed · 2 executive orders");
  assert.equal(countLine({ ...president, by_tag: {} }, "housing", [order("housing")]), "1 executive order");
  const vp = { ...governor, official: official({ office: "vice_president" }), by_tag: { housing: { tie_break: 1 } } };
  assert.equal(countLine(vp, "housing"), "1 tie-breaking vote");
});

test("titles say whose office it is", () => {
  assert.equal(title(official(), "Illinois"), "Governor of Illinois");
  assert.equal(title(official({ label: "Mayor", level: "city", place: "chi" }), "Illinois"), "Mayor of Chicago");
  assert.equal(title(official({ label: "President", level: "federal", place: "us" }), "Illinois"), "President");
});

test("a hand-checked name says when it was checked; an open roster says which", () => {
  assert.equal(sourceLine(official()), "Open States people (CC0)");
  assert.match(sourceLine(official({ source_note: "Illinois Comptroller's website", checked: "2026-12-13" })), /^Illinois Comptroller's website, checked Dec 13, 2026$/);
});

test("the drawer has who holds the office, then each issue with every item and what was looked for", () => {
  const s = sections(governor, ["housing", "schools"], "Illinois");
  assert.deepEqual(s.map((x) => x.id), ["who", "issue:housing", "issue:schools"]);
  assert.equal(s[0].evidence[0].url, governor.official.source_url);
  assert.equal(s[1].evidence.length, 3);
  assert.match(s[1].evidence[0].text, /Governor Approved/);
  assert.equal(s[1].evidence[0].citation, cite);
  assert.equal(s[2].value, "None found");
  assert.match(s[2].formula, /signed or vetoed/);
  assert.equal(s[2].evidence.length, 0);
  assert.ok(s[2].empty);
});

test("the President's drawer lists the matching executive orders with their Federal Register page", () => {
  const p = { ...governor, official: official({ office: "president", label: "President", level: "federal", place: "us" }) };
  const eo = { checked: ["housing"], orders: [order("housing")] };
  const s = sections(p, ["housing", "mine"], "Congress", eo);
  assert.ok(s[1].evidence.some((e) => e.url === "https://www.federalregister.gov/d/1"));
  assert.ok(s[2].notes.some((n) => /no built-in keywords/.test(n)));
});

test("offices the data can't see into are kept apart from the cards", () => {
  const ag = { official: official({ office: "attorney_general", label: "Attorney General" }), covered: false, did: [], by_tag: {}, notes: [] };
  const { cards, rest } = split({ officials: [governor, ag], notes: [] });
  assert.deepEqual(cards.map((e) => e.official.office), ["governor"]);
  assert.deepEqual(rest.map((e) => e.official.office), ["attorney_general"]);
  assert.deepEqual(split(undefined), { cards: [], rest: [] });
  assert.equal(lookedFor(ag, "Illinois"), "");
  assert.match(lookedFor({ ...ag, official: official({ office: "vice_president" }) }, "x"), /tied and passed/);
});

test("the orders section and the President's card share one call", async () => {
  let calls = 0;
  const call = async () => { calls += 1; return { orders: [] }; };
  const [a, b] = await Promise.all([loadOrders(["housing"], false, call), loadOrders(["housing"], false, call)]);
  assert.equal(calls, 1);
  assert.equal(a, b);
  await loadOrders(["housing"], false, call);
  assert.equal(calls, 2, "a later load asks again (the app's own cache answers it)");
});
