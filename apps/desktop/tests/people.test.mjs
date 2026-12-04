// `npm test`: the roster matching and people helpers (src/explorer/people.ts).
import { test } from "node:test";
import assert from "node:assert/strict";
import { indexRoster, matchSponsor, partyShort, seatLabel, sponsoredBills, filterPeople, parties } from "../src/explorer/people.ts";

const P = (given, family, party, chamber = "lower", district = "1", extra = {}) => ({
  ocd_person: `ocd-person/${given}-${family}`, name: `${given} ${family}`, given, family, party, chamber, district, ...extra,
});
const people = [
  P("Chip", "Neiman", "Republican", "lower", "1", { other_names: ["C. Neiman"] }),
  P("Ann", "Hall", "Democratic", "lower", "5"),
  P("Bob", "Hall", "Republican", "upper", "2"),
  P("Rod", "Bray", "Republican", "upper", "4"),
  P("Kyle", "Brown", "Republican", "lower", "7"),
  P("Marcela", "Ochoa Bogh", "Republican", "upper", "23"),
  P("Ángel", "Peña", "Democratic", "lower", "9"),
];
const ix = indexRoster(people);
const who = (n) => matchSponsor(ix, n)?.name ?? null;

test("a surname that is only one legislator matches; a shared one does not", () => {
  assert.equal(who("Neiman"), "Chip Neiman");
  assert.equal(who("Hall"), null, "two Halls: never guess");
  assert.equal(who("Nobody"), null);
  assert.equal(who(""), null);
  assert.equal(who(undefined), null);
});

test("a first name or initial tells shared surnames apart", () => {
  assert.equal(who("Hall, A"), "Ann Hall");
  assert.equal(who("Bob Hall"), "Bob Hall");
  assert.equal(who("B. Hall"), "Bob Hall");
  assert.equal(who("Hall, C"), null, "no Hall starts with C");
});

test("a first name that disagrees means a different (former) person", () => {
  assert.equal(who("Rod Bray"), "Rod Bray");
  assert.equal(who("Rodric Bray"), "Rod Bray", "same initial");
  assert.equal(who("Tom Bray"), null, "not the current Bray");
  assert.equal(who("K. Brown"), "Kyle Brown");
  assert.equal(who("Brown, Z."), null);
});

test("name shapes: suffix, district tag, two-word surname, accents", () => {
  assert.equal(who("Chip Neiman, Jr."), "Chip Neiman");
  assert.equal(who("Neiman Jr."), "Chip Neiman");
  assert.equal(who("Neiman (21), Chip"), "Chip Neiman");
  assert.equal(who("Marcela Ochoa Bogh"), "Marcela Ochoa Bogh");
  assert.equal(who("Ochoa Bogh"), "Marcela Ochoa Bogh");
  assert.equal(who("Pena"), "Ángel Peña", "accents ignored");
  assert.equal(who("Peña, Angel"), "Ángel Peña");
});

test("party and seat read as short labels", () => {
  assert.equal(partyShort("Democratic"), "D");
  assert.equal(partyShort("Republican"), "R");
  assert.equal(partyShort("Independent"), "I");
  assert.equal(partyShort("Green"), "G");
  assert.equal(partyShort(""), "");
  assert.equal(seatLabel(P("a", "b", "x", "lower", "62A")), "House · District 62A");
  assert.equal(seatLabel(P("a", "b", "x", "upper", "4")), "Senate · District 4");
  assert.equal(seatLabel(P("a", "b", "x", "lower", null)), "House");
  assert.equal(seatLabel(P("a", "b", "x", "lower", "at-large", { state: "wy" })), "House · WY-at-large");
  assert.equal(seatLabel(P("a", "b", "x", "upper", null, { state: "wy" })), "Senate · WY");
});

const bill = (id, sponsors, latest) => ({ state: "wy", session: "2026", id, bill: id, title: id, sponsors, path: "p", latest_action: latest });

test("each person's bills, once per bill, newest first", () => {
  const rows = [
    bill("HB1", ["Neiman", "Chip Neiman", "Kyle Brown"], "2026-01-02"),
    bill("HB2", ["Hall"], "2026-03-01"),
    bill("HB3", ["C. Neiman"], "2026-02-01"),
  ];
  const m = sponsoredBills(rows, ix);
  assert.deepEqual(m.get("ocd-person/Chip-Neiman").map((r) => r.id), ["HB3", "HB1"]);
  assert.deepEqual(m.get("ocd-person/Kyle-Brown").map((r) => r.id), ["HB1"]);
  assert.equal([...m.keys()].length, 2, "the ambiguous Hall is nobody's");
});

test("people filters: search, party, chamber, sorted by surname", () => {
  assert.deepEqual(filterPeople(people, { q: "", party: "", chamber: "" }).map((p) => p.family), ["Bray", "Brown", "Hall", "Hall", "Neiman", "Ochoa Bogh", "Peña"]);
  assert.deepEqual(filterPeople(people, { q: "hall", party: "Republican", chamber: "" }).map((p) => p.name), ["Bob Hall"]);
  assert.deepEqual(filterPeople(people, { q: "", party: "", chamber: "upper" }).map((p) => p.family), ["Bray", "Hall", "Ochoa Bogh"]);
  assert.deepEqual(filterPeople(people, { q: "c. neiman", party: "", chamber: "" }).map((p) => p.family), ["Neiman"], "other spellings");
  assert.deepEqual(filterPeople(people, { q: "pena", party: "", chamber: "" }).map((p) => p.family), ["Peña"]);
  assert.deepEqual(filterPeople(people, { q: "23", party: "", chamber: "" }).map((p) => p.family), ["Ochoa Bogh"], "district");
  assert.deepEqual(parties(people), ["Republican", "Democratic"]);
});
