// The Explorer's people: the roster (who holds which seat) and matching a bill's sponsor
// names to it. Kept free of Svelte so `npm test` can run it.
//
// Matching is the website's `GB.matchLegislator` (docs/src/dashboard/assets/govbot-utils.js)
// plus the rule its search added (`rosterSearchName`): never guess. A surname shared by two
// legislators stays unmatched unless a first name or initial tells them apart, and when the
// sponsor's name has a first name or initial the roster person's must start with the same
// letter, so a former legislator is never read as a current namesake.

import type { Row } from "./explorer.ts";

/** One seat holder; mirrors `Person` in actions/govbot/src/roster.rs (schema 1). */
export type Person = {
  ocd_person: string;
  name: string;
  given: string;
  family: string;
  other_names?: string[];
  party: string;
  /** "upper" or "lower". */
  chamber: string;
  district?: string | null;
  /** Congress only: the member's state. */
  state?: string;
  start?: string;
  bioguide?: string;
};

export type Roster = { schema: number; state: string; generated_at: string; people: Person[] };

/** The roster file a jurisdiction's people come from: its two-letter code, and `us` for
 *  Congress (`usa`); null when there is none. */
export function rosterCode(code: string): string | null {
  if (code === "usa") return "us";
  return /^[a-z]{2}$/.test(code) ? code : null;
}

/** Lower-case surname without accents ("Peña" -> "pena"), the key people are looked up by. */
const fold = (s: string) =>
  s
    .normalize("NFD")
    .replace(/[̀-ͯ]/g, "")
    .toLowerCase()
    .trim();

export type RosterIndex = Map<string, Person[]>;

export function indexRoster(people: Person[]): RosterIndex {
  const ix: RosterIndex = new Map();
  for (const p of people) {
    const key = fold(p.family);
    if (!key) continue;
    ix.set(key, [...(ix.get(key) ?? []), p]);
  }
  return ix;
}

// A generational suffix needs a comma or a space before it, so "Pavlov" keeps its "v". "V" is
// left alone: after a comma it is far more often an initial ("Campbell, V") than "the fifth".
const SUFFIX = /(?:,\s*|\s+)(?:jr|sr|ii|iii|iv)\.?$/i;
const letters = (s: string) => s.replace(/[^\p{L}]/gu, "");

/** The one roster person a sponsor's name stands for, or null when it can't be pinned to a
 *  single person. Handles a surname alone ("Hall"), "Campbell, K", "K. Brown", "Last, First"
 *  and a full "First Last" (matched on the last word, or the last two for "Ochoa Bogh"). */
export function matchSponsor(ix: RosterIndex, name: string | undefined): Person | null {
  if (!name) return null;
  // A generational suffix and Missouri's district tag ("Gregory (21), Kurtis") are not part of the name.
  const raw = name.trim().replace(SUFFIX, "").replace(/\(\d+\)/g, "").replace(/\s+/g, " ").trim();
  if (!raw) return null;
  const parts = raw.split(" ");
  const comma = raw.indexOf(",");
  let family = raw;
  let first = "";
  if (comma !== -1) {
    family = raw.slice(0, comma).trim();
    first = letters(raw.slice(comma + 1));
  } else if (parts.length > 1) {
    first = letters(parts[0]);
    family = parts[parts.length - 1];
  }
  // The last word is the surname; for two-word surnames the roster keeps whole ("Ochoa
  // Bogh") the last two are tried too, and then a first name is whatever comes before them.
  const tries: { key: string; initial: string }[] = [{ key: fold(family), initial: fold(first).charAt(0) }];
  if (comma === -1 && parts.length >= 2) {
    const before = parts.length > 2 ? letters(parts[0]) : "";
    tries.push({ key: fold(`${parts[parts.length - 2]} ${parts[parts.length - 1]}`), initial: fold(before).charAt(0) });
  }
  for (const { key, initial } of tries) {
    const found = ix.get(key);
    if (!found?.length) continue;
    // The roster's given name can be empty or a legal name where sponsors use another
    // ("Robert" for "Bob Hall"), so the first name in the display name and in every other
    // name count too: after the comma in "Hall, R.", and none from a name that starts with
    // the surname ("Hall R"), which would only give the surname's own letter.
    const initials = (p: Person) =>
      [fold(p.given ?? "").charAt(0), ...[p.name, ...(p.other_names ?? [])].map((n) => firstInitial(n, p.family))].filter(Boolean);
    const sameInitial = (p: Person) => initials(p).includes(initial);
    if (found.length === 1) {
      // One current legislator with that surname: it is them unless the sponsor's own first
      // name says otherwise (then it is probably a former legislator, or a two-word surname
      // still to try).
      if (!initial || sameInitial(found[0])) return found[0];
      continue;
    }
    if (initial) {
      const hits = found.filter(sameInitial);
      if (hits.length === 1) return hits[0];
    }
  }
  return null;
}

/** The first name's letter in one of a person's names: "Bob Hall" b, "Hall, R." r; "" for a
 *  name that starts with the surname ("Hall R", "Hall") or has no letters. */
function firstInitial(name: string | undefined, family: string | undefined): string {
  const n = fold(name ?? "");
  const comma = n.indexOf(",");
  const words = (t: string) => t.replace(/[^\p{L}]/gu, " ").trim().split(/\s+/).filter(Boolean);
  if (comma >= 0) return words(n.slice(comma + 1))[0]?.charAt(0) ?? "";
  const w = words(n);
  const fam = words(fold(family ?? ""))[0];
  return w.length && w[0] !== fam ? w[0].charAt(0) : "";
}

/** "D", "R", "I" for the usual three; the first letter otherwise; "" when unknown. */
export function partyShort(party: string | undefined): string {
  const p = (party ?? "").trim().toLowerCase();
  if (!p) return "";
  if (p.startsWith("democrat")) return "D";
  if (p.startsWith("republican")) return "R";
  if (p.startsWith("independent")) return "I";
  return p.charAt(0).toUpperCase();
}

/** "House · District 62A", "Senate · District 4"; Congress: "House · WY-at-large", "Senate · WY". */
export function seatLabel(p: Person): string {
  const house = p.chamber === "lower";
  const chamber = house ? "House" : p.chamber === "upper" ? "Senate" : p.chamber;
  const d = (p.district ?? "").trim();
  if (p.state) {
    const st = p.state.toUpperCase();
    return house ? `${chamber} · ${st}${d ? `-${d}` : ""}` : `${chamber} · ${st}`;
  }
  return d ? `${chamber} · District ${d}` : chamber;
}

/** Each person's sponsored bills (by ocd_person), newest last action first. A bill counts
 *  once per person, however many times the name appears. */
export function sponsoredBills(rows: Row[], ix: RosterIndex): Map<string, Row[]> {
  const out = new Map<string, Row[]>();
  for (const r of rows) {
    const seen = new Set<string>();
    for (const s of r.sponsors) {
      const p = matchSponsor(ix, s);
      if (!p || seen.has(p.ocd_person)) continue;
      seen.add(p.ocd_person);
      out.set(p.ocd_person, [...(out.get(p.ocd_person) ?? []), r]);
    }
  }
  for (const list of out.values()) list.sort((a, b) => (b.latest_action ?? "").localeCompare(a.latest_action ?? ""));
  return out;
}

export type PeopleFilters = { q: string; party: string; chamber: string };
export const NO_PEOPLE_FILTERS: PeopleFilters = { q: "", party: "", chamber: "" };

const collator = new Intl.Collator("en", { numeric: true, sensitivity: "base" });

/** People passing the filters, by surname then given name. Search: every word in the name,
 *  its other spellings or the district; accents and case ignored. */
export function filterPeople(people: Person[], f: PeopleFilters): Person[] {
  const words = fold(f.q).split(/\s+/).filter(Boolean);
  return people
    .filter((p) => (!f.party || p.party === f.party) && (!f.chamber || p.chamber === f.chamber))
    .filter((p) => {
      if (!words.length) return true;
      const hay = fold([p.name, ...(p.other_names ?? []), p.district ?? ""].join(" "));
      return words.every((w) => hay.includes(w));
    })
    .sort((a, b) => collator.compare(a.family, b.family) || collator.compare(a.given, b.given));
}

/** The parties present, most seats first, for the filter. */
export function parties(people: Person[]): string[] {
  const n = new Map<string, number>();
  for (const p of people) if (p.party) n.set(p.party, (n.get(p.party) ?? 0) + 1);
  return [...n.entries()].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0])).map(([k]) => k);
}

/** Where a seat holder is listed, for a "Source" link: a member of Congress on Congress.gov's
 *  biographical directory (by bioguide id), anyone else on Open States' page for the state's
 *  legislators (the roster comes from Open States). Null when there is nowhere sure to send. */
export function personSource(p: Pick<Person, "bioguide">, code: string): { label: string; url: string } | null {
  if (code === "usa") {
    return p.bioguide && /^[A-Z]\d{6}$/.test(p.bioguide)
      ? { label: "Congress.gov", url: `https://bioguide.congress.gov/search/bio/${p.bioguide}` }
      : null;
  }
  return /^[a-z]{2}$/.test(code) ? { label: "Open States", url: `https://openstates.org/${code}/legislators/` } : null;
}
