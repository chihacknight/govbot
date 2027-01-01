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
  /** Chicago ward number, found on this computer from the address's point (never the address). */
  ward?: string;
  issues: string[];
  /** When the dashboard was last opened (ISO), for "new since you last looked". */
  lastViewed?: string;
  /** The state and issues the bills were last scored for, so a return visit doesn't redo it. */
  scored?: string;
  /** What the person typed for each issue of their own (tag name to their words), to define it. */
  own?: Record<string, string>;
  /** The `scored` value Congress was last scored for; it follows the state, in the background. */
  congress?: string;
  /** The fingerprint of govbot's built-in issue definitions the bills were scored with. */
  presets?: string;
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
  "lgbtq",
  "government",
  "technology",
] as const;

/** What a chip says where the slug alone reads badly (the labels `govbot issues --list` gives them);
 *  the others read fine as their slug. */
const ISSUE_LABELS: Record<string, string> = { lgbtq: "LGBTQ", government: "Government operations", technology: "Technology & AI" };
export const issueLabel = (slug: string): string => ISSUE_LABELS[slug] ?? slug;

/** A chip's words: the preset's label, else the slug as a sentence start ("renter-protections" reads
 *  "Renter protections"). Not CSS title case, which would turn "Technology & AI" into "And". */
export const chipText = (slug: string): string => {
  const l = issueLabel(slug);
  return l !== slug ? l : slug.charAt(0).toUpperCase() + slug.slice(1).replace(/-/g, " ");
};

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

/** The setup bills are scored for (state and issues), to tell when scoring must run again. */
export function scoredKey(m: Pick<Mine, "state" | "issues" | "presets">): string {
  return JSON.stringify([m.state, [...m.issues].sort(), m.presets ?? ""]);
}

/** Whether two setups ask about the same state and issues (districts aside). */
export function sameIssues(a: Pick<Mine, "state" | "issues">, b: Pick<Mine, "state" | "issues">): boolean {
  return a.state === b.state && [...a.issues].sort().join() === [...b.issues].sort().join();
}

/** Whether two setups are the same place too: the state, its districts and the ward. */
export function sameWhere(a: Pick<Mine, "state" | "lower" | "upper" | "cd" | "ward">, b: Pick<Mine, "state" | "lower" | "upper" | "cd" | "ward">): boolean {
  return a.state === b.state && a.lower === b.lower && a.upper === b.upper && a.cd === b.cd && (a.ward ?? "") === (b.ward ?? "");
}

/** What saving the setup again has to do: nothing (same place and issues), only look again (same issues,
 *  other districts: the bills are already scored), or get the data and score it. */
export function whatChanged(prev: Mine | null, next: Mine, haveData: boolean): "nothing" | "districts" | "everything" {
  if (!prev?.scored || !haveData || !sameIssues(prev, next)) return "everything";
  return sameWhere(prev, next) ? "nothing" : "districts";
}

/** Why the save button is off, in plain words, or "" when it can be pressed. One reason, the
 *  first that applies: nothing changed (editing), no state, the seat list loading or failed, a
 *  district still to pick, no issue. `seats`: how many seats each chamber has in the list. */
export function saveBlocker(a: {
  stateName: string;
  state: string;
  editing: boolean;
  /** Editing, and the place is the saved one: its districts are known to be valid. */
  placeSaved?: boolean;
  changed: boolean;
  rosterBusy: boolean;
  rosterReady: boolean;
  rosterError: boolean;
  seats: { lower: number; upper: number; cd: number };
  picked: { lower: boolean; upper: boolean; cd: boolean };
  issues: number;
}): string {
  if (a.editing && !a.changed) return "No changes yet.";
  if (!a.state) return "Choose where you live.";
  // An issue-only change doesn't need the seat list: the saved districts stand.
  if (a.editing && a.placeSaved) return a.issues ? "" : "Choose at least one issue.";
  if (a.rosterBusy || (!a.rosterReady && !a.rosterError)) return `Loading the list of ${a.stateName}'s seats…`;
  if (a.rosterError || !a.rosterReady) return `Couldn't load ${a.stateName}'s seats. Try again, or choose a different state.`;
  if (a.seats.lower && !a.picked.lower) return "Pick your State House district.";
  if (a.seats.upper && !a.picked.upper) return "Pick your State Senate district.";
  if (a.seats.cd && !a.picked.cd) return "Pick your U.S. House district.";
  if (!a.issues) return "Choose at least one issue.";
  return "";
}

/** Why a place can't be kept yet (no state, the seat list loading or failed, a district still to
 *  pick), or "" when it can: the place half of `saveBlocker`, for Settings > You and the wizard. */
export function placeBlocker(a: { stateName: string; state: string; rosterBusy: boolean; rosterReady: boolean; rosterError: boolean; seats: { lower: number; upper: number; cd: number }; picked: { lower: boolean; upper: boolean; cd: boolean } }): string {
  return saveBlocker({ ...a, editing: false, changed: true, issues: 1 });
}

/** The `presets` fingerprint in an answer from `govbot issues --add` (via my_tag / my_issues). */
export function presetsOf(answer: unknown): string | undefined {
  const p = (answer as { presets?: unknown } | null)?.presets;
  return typeof p === "string" ? p : undefined;
}

/** Whether the definitions changed since the bills were scored, so they must be scored again. */
export function definitionsChanged(m: Pick<Mine, "presets">, answer: unknown): boolean {
  const updated = (answer as { updated?: unknown } | null)?.updated;
  return presetsOf(answer) !== m.presets || (Array.isArray(updated) && updated.length > 0);
}

/** The words for the issues of one's own that are still chosen. */
export function ownOf(m: Pick<Mine, "issues" | "own">): Record<string, string> {
  return Object.fromEntries(Object.entries(m.own ?? {}).filter(([t]) => m.issues.includes(t)));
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
      ...(s(v.ward) ? { ward: s(v.ward) } : {}),
      issues,
      lastViewed: typeof v.lastViewed === "string" ? v.lastViewed : undefined,
      scored: typeof v.scored === "string" ? v.scored : undefined,
      own: ownWords(v.own, issues),
      congress: typeof v.congress === "string" ? v.congress : undefined,
      presets: typeof v.presets === "string" ? v.presets : undefined,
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

/** An address lookup's answer (`govbot locate --dry-run`) as district numbers: "" for a district
 *  it didn't find. Only the numbers are kept, never the address. */
export function fromLocate(text: string): (Pick<Mine, "state" | "lower" | "upper" | "cd"> & { point?: { lat: number; lon: number } }) | null {
  try {
    const v = JSON.parse(text);
    if (typeof v?.state !== "string" || !Array.isArray(v.divisions)) return null;
    const out = { state: v.state.toLowerCase(), lower: "", upper: "", cd: "" };
    const field = { sldl: "lower", sldu: "upper", cd: "cd" } as const;
    for (const d of v.divisions) {
      const ocd = String(d?.ocd ?? "");
      const kind = typeof d?.kind === "string" ? d.kind : (/\/(sldl|sldu|cd):[^/]+$/.exec(ocd)?.[1] ?? "");
      if (!(kind in field)) continue;
      const n = ocd.slice(ocd.lastIndexOf(":") + 1).replace(/^0+(?=\w)/, "");
      if (n) out[field[kind as keyof typeof field]] = n;
    }
    const { lat, lon } = v.point ?? {};
    return typeof lat === "number" && typeof lon === "number" ? { ...out, point: { lat, lon } } : out;
  } catch {
    return null;
  }
}

/** The roster's spelling of a district the lookup found ("65b" is the roster's "65B"), or "". */
export function pickSeat(found: string, options: Seat[]): string {
  const f = found.toLowerCase();
  return options.find((o) => o.district.toLowerCase() === f)?.district ?? "";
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

/** The topics this tab added to govbot.yml (a list of names), so Forget me removes them and
 *  never one that was there before. Kept apart from the setup: a setup never saved still added them. */
export const OURS_KEY = "govbot-my-politicians-added";

/** The saved list plus the `ours` of a `my_tag`/`my_issues` answer. */
export function mergeOurs(saved: string | null, answer: unknown): string[] {
  let list: unknown = [];
  try {
    list = saved ? JSON.parse(saved) : [];
  } catch {
    list = [];
  }
  const out = Array.isArray(list) ? list.filter((s): s is string => typeof s === "string") : [];
  const more = (answer as { ours?: unknown } | null)?.ours;
  for (const s of Array.isArray(more) ? more : []) if (typeof s === "string" && !out.includes(s)) out.push(s);
  return out;
}
