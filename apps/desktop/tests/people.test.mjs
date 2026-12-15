// `npm test`: the roster matching and people helpers (src/explorer/people.ts).
import { test } from "node:test";
import assert from "node:assert/strict";
import { indexRoster, matchSponsor, rosterCode, partyShort, seatLabel, sponsoredBills, filterPeople, parties } from "../src/explorer/people.ts";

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

test("a surname ending in v keeps it, and V after a comma is an initial", () => {
  const pv = indexRoster([P("Anna", "Pavlov", "Democratic"), P("Vera", "Campbell", "Republican")]);
  assert.equal(matchSponsor(pv, "Anna Pavlov")?.name, "Anna Pavlov");
  assert.equal(matchSponsor(pv, "Pavlov")?.name, "Anna Pavlov");
  assert.equal(matchSponsor(pv, "Campbell, V")?.name, "Vera Campbell");
  assert.equal(matchSponsor(pv, "Campbell, K"), null, "a different initial is someone else");
});

test("a sole match accepts the display name's and other names' first letter, and an empty given name", () => {
  const nick = indexRoster([
    { ...P("Robert", "Hall", "Republican"), name: "Bob Hall" },
    { ...P("", "Lee", "Democratic"), name: "Dana Lee" },
    { ...P("William", "Ortiz", "Democratic"), other_names: ["Bill Ortiz"] },
  ]);
  assert.equal(matchSponsor(nick, "Bob Hall")?.name, "Bob Hall");
  assert.equal(matchSponsor(nick, "Robert Hall")?.name, "Bob Hall");
  assert.equal(matchSponsor(nick, "Dana Lee")?.name, "Dana Lee", "no given name in the roster");
  assert.equal(matchSponsor(nick, "Bill Ortiz")?.name, "William Ortiz");
  assert.equal(matchSponsor(nick, "Tom Hall"), null, "still a different first name");
});

test("other names written surname first give the first name's initial, not the surname's", () => {
  // Published rosters write a third of their other names "Last, F." ("Hall, R.").
  const sole = indexRoster([{ ...P("Robert", "Hall", "Republican"), other_names: ["Hall, R.", "Hall R", "Hall"] }]);
  assert.equal(matchSponsor(sole, "Harold Hall"), null, "a former Harold Hall isn't today's Robert");
  assert.equal(matchSponsor(sole, "R. Hall")?.name, "Robert Hall");
  const two = indexRoster([
    { ...P("Sam", "Smith", "Democratic"), other_names: ["Smith, S."] },
    { ...P("Dana", "Smith", "Republican"), other_names: ["Smith, D.", "Smith, Dee"] },
  ]);
  assert.equal(matchSponsor(two, "Sam Smith")?.name, "Sam Smith", "the S of Smith doesn't make Dana a candidate");
  assert.equal(matchSponsor(two, "S. Smith")?.name, "Sam Smith");
  assert.equal(matchSponsor(two, "Smith, D")?.name, "Dana Smith");
});

test("a lone one-word namesake doesn't stop the two-word surname", () => {
  const two = indexRoster([P("Jane", "Bogh", "Democratic"), P("Marcela", "Ochoa Bogh", "Republican")]);
  assert.equal(matchSponsor(two, "Marcela Ochoa Bogh")?.name, "Marcela Ochoa Bogh");
  assert.equal(matchSponsor(two, "Jane Bogh")?.name, "Jane Bogh");
});

test("Congress reads the us roster; other codes are their own or none", () => {
  assert.equal(rosterCode("usa"), "us");
  assert.equal(rosterCode("il"), "il");
  assert.equal(rosterCode("dc"), "dc");
  assert.equal(rosterCode("../x"), null);
  assert.equal(rosterCode("ocd"), null);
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

test("a person's source link: Congress.gov by bioguide, Open States for a state", async () => {
  const { personSource } = await import("../src/explorer/people.ts");
  assert.deepEqual(personSource({ bioguide: "D000096" }, "usa"), { label: "Congress.gov", url: "https://bioguide.congress.gov/search/bio/D000096" });
  assert.equal(personSource({}, "usa"), null);
  assert.equal(personSource({ bioguide: "x/../y" }, "usa"), null);
  assert.deepEqual(personSource({}, "il"), { label: "Open States", url: "https://openstates.org/il/legislators/" });
  assert.equal(personSource({}, "chi"), null);
});
