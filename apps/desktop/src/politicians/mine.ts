// "My Politicians": where the person lives (as districts, never an address), the issues they
// care about, and the seats those districts give them. Kept free of Svelte so `npm test` can
// run it. The roster types are the Explorer's (src/explorer/people.ts).

import type { Person } from "../explorer/people.ts";

/** What is saved on this computer: districts only. The address, when one was looked up, is
 *  never kept. */
export type Mine = {
  state: string;
  /** State House / Assembly district, State Senate district, U.S. House district. */
  lower: string;
  upper: string;
  cd: string;
  issues: string[];
  /** When the dashboard was last opened (ISO), for "new since you last looked". */
  lastViewed?: string;
  /** The state and issues the bills were last scored for, so a return visit doesn't redo it. */
  scored?: string;
  /** What the person typed for each issue of their own (tag name to their words), to define it. */
  own?: Record<string, string>;
};

export const MINE_KEY = "govbot-my-politicians";

/** The issue chips offered first; free text adds more. */
export const ISSUES = [
  "housing",
  "schools",
  "policing",
  "climate",
  "taxes",
  "health",
  "transit",
  "guns",
  "abortion",
  "immigration",
  "labor",
  "voting",
] as const;

/** A free-text issue as a tag name: lower case, words joined by "-", nothing else. */
export function issueTag(text: string): string {
  return text
    .toLowerCase()
    .normalize("NFD")
    .replace(/[̀-ͯ]/g, "")
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 40);
}

/** The words kept for issues of one's own: only for chosen issues that aren't chips. */
function ownWords(v: unknown, issues: string[]): Record<string, string> | undefined {
  if (!v || typeof v !== "object") return undefined;
  const out: Record<string, string> = {};
  for (const [k, w] of Object.entries(v as Record<string, unknown>)) {
    if (typeof w === "string" && issues.includes(k) && !(ISSUES as readonly string[]).includes(k)) out[k] = w.trim().slice(0, 200);
  }
  return Object.keys(out).length ? out : undefined;
}

/** The saved settings, or null when there are none or they can't be used. */
export function readMine(text: string | null): Mine | null {
  if (!text) return null;
  try {
    const v = JSON.parse(text);
    if (typeof v?.state !== "string" || !/^[a-z]{2}$/.test(v.state)) return null;
    const s = (x: unknown) => (typeof x === "string" ? x : "");
    const issues = Array.isArray(v.issues) ? v.issues.filter((i: unknown) => typeof i === "string" && issueTag(i) === i) : [];
    return {
      state: v.state,
      lower: s(v.lower),
      upper: s(v.upper),
      cd: s(v.cd),
      issues,
      lastViewed: typeof v.lastViewed === "string" ? v.lastViewed : undefined,
      scored: typeof v.scored === "string" ? v.scored : undefined,
      own: ownWords(v.own, issues),
    };
  } catch {
    return null;
  }
}

/** One choice in a district list: "12" with "Jane Doe (Democratic)". */
export type Seat = { district: string; holder: string };

/** Natural order: "2" before "10", "at-large" last, letters after numbers ("12A"). */
function byDistrict(a: string, b: string): number {
  const na = parseInt(a, 10);
  const nb = parseInt(b, 10);
  if (Number.isNaN(na) !== Number.isNaN(nb)) return Number.isNaN(na) ? 1 : -1;
  return na - nb || a.localeCompare(b);
}

/** The districts of one chamber, each with who holds it, for the district pick. `state`
 *  filters the federal roster to one state's members. */
export function seats(people: Person[], chamber: "lower" | "upper", state?: string): Seat[] {
  const out = new Map<string, string[]>();
  for (const p of people) {
    if (p.chamber !== chamber || !p.district) continue;
    if (state && p.state !== state) continue;
    out.set(p.district, [...(out.get(p.district) ?? []), `${p.name} (${p.party})`]);
  }
  return [...out]
    .map(([district, h]) => ({ district, holder: h.join(", ") }))
    .sort((a, b) => byDistrict(a.district, b.district));
}

/** Everyone the saved districts give: state house and senate, U.S. House and both senators. */
export function myPeople(mine: Mine, state: Person[], us: Person[]): Person[] {
  const st = us.filter((p) => p.state === mine.state);
  return [
    ...state.filter((p) => p.chamber === "lower" && p.district === mine.lower),
    ...state.filter((p) => p.chamber === "upper" && p.district === mine.upper),
    ...st.filter((p) => p.chamber === "lower" && p.district === mine.cd),
    ...st.filter((p) => p.chamber === "upper"),
  ];
}

/** `govbot locate`'s answer as districts: the ids end in `sldl:12`, `sldu:6`, `cd:7`. Census
 *  pads some ("sldl:012"); the roster doesn't, so leading zeros go. */
export function fromLocate(text: string): Pick<Mine, "state" | "lower" | "upper" | "cd"> | null {
  try {
    const v = JSON.parse(text);
    if (typeof v?.state !== "string" || !Array.isArray(v.divisions)) return null;
    const out = { state: v.state.toLowerCase(), lower: "", upper: "", cd: "" };
    for (const d of v.divisions) {
      const m = /\/(sldl|sldu|cd):([^/]+)$/.exec(String(d?.ocd ?? ""));
      if (!m) continue;
      const n = m[2].replace(/^0+(?=\w)/, "");
      if (m[1] === "sldl") out.lower = n;
      else if (m[1] === "sldu") out.upper = n;
      else out.cd = n;
    }
    return out;
  } catch {
    return null;
  }
}

/** A `govbot tag` progress line in plain words, or null for lines not worth showing. */
export function tagProgress(line: string): string | null {
  const n = (s: string) => Number(s).toLocaleString("en-US");
  let m = /^Read (\d+) lines/.exec(line);
  if (m) return `${n(m[1])} bill records read`;
  m = /^Processed (\d+) entries/.exec(line);
  if (m) return `${n(m[1])} bill records checked`;
  if (/^Embedding files not found/.test(line)) return "downloading the matching model (about 90 MB, once)";
  if (/Tagging complete/.test(line)) return "done";
  return null;
}
