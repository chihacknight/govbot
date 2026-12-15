// The Explorer's data logic: rows from `govbot query catalog`, and the filters, matching
// and sort the website's Explore Legislation page had (docs/src/dashboard/legislation.html
// at 8eeb27d, `filteredBills` and `renderTable`), kept free of Svelte so it can be tested
// with `node --test`.

/** One bill; mirrors `definitions.row` in schemas/govbot.query.catalog.schema.json. */
export type Row = {
  state: string;
  session: string;
  id: string;
  bill: string;
  title: string;
  chamber?: string;
  introduced?: string;
  latest_action?: string;
  latest_action_desc?: string;
  /** The newest action's Open States classifications (`passage`, `became-law`). */
  latest_action_class?: string[];
  sponsors: string[];
  tags?: string[];
  tags_below_threshold?: string[];
  url?: string;
  path: string;
};

export type TopicCoverage = {
  topic: string;
  sessions: { session: string; bills: number; scored: number | null }[];
};

export type CatalogJurisdiction = {
  locale: string;
  id: string;
  sessions: string[];
  topics: TopicCoverage[];
  repos: { repo: string; commit?: string; cache: "hit" | "built" | "off"; bills: number }[];
};

export type Catalog = {
  jurisdictions: CatalogJurisdiction[];
  total: number;
  bills: Row[];
  caveats?: string[];
};

export type Range = "" | "7d" | "30d" | "90d" | "365d" | "custom";
export const RANGES: { value: Range; label: string }[] = [
  { value: "", label: "Any date" },
  { value: "7d", label: "Last 7 days" },
  { value: "30d", label: "Last 30 days" },
  { value: "90d", label: "Last 3 months" },
  { value: "365d", label: "Last 12 months" },
  { value: "custom", label: "Custom range…" },
];

export type Filters = {
  q: string;
  session: string;
  chamber: string;
  range: Range;
  /** YYYY-MM-DD, used when range is "custom". */
  from: string;
  to: string;
  /** Any of these topics (the site's "any of"). */
  topics: string[];
};

export const NO_FILTERS: Filters = { q: "", session: "", chamber: "", range: "", from: "", to: "", topics: [] };

export function anyFilter(f: Filters): boolean {
  return Boolean(f.q.trim() || f.session || f.chamber || f.range || f.topics.length);
}

/** A catalog's rows with their search text built once (a big state has 12,000+ rows):
 *  `hay` is id, title and sponsors in lower case, `hayN` the same without spaces or
 *  punctuation, `ids` the bill number alone, squashed ("HB 304" -> "hb304"). */
export type Indexed = { rows: Row[]; hay: string[]; hayN: string[]; ids: string[] };

const squash = (s: string) => s.toLowerCase().replace(/[^a-z0-9]/g, "");
/** A bill number squashed, without leading zeros in the number: Wyoming's "HB0001" and a
 *  search for "hb 1" both become "hb1". */
export const billKey = (s: string) => squash(s).replace(/^([a-z]+)0+(?=\d)/, "$1");

export function index(rows: Row[]): Indexed {
  const hay = rows.map((r) => `${r.id} ${r.title} ${r.sponsors.join(" ")}`.toLowerCase());
  return { rows, hay, hayN: hay.map(squash), ids: rows.map((r) => billKey(r.id)) };
}

/** What the search box asks for. Something shaped like a bill number ("HB 304", "sb813",
 *  "hjr 12") matches bill numbers that start with it (leading zeros ignored); anything else
 *  is words, and every word must appear in the id, title or sponsors (as search.html did), so
 *  "harmon housing" finds Harmon's housing bills. A word also matches ignoring punctuation
 *  ("obrien"). A bill-shaped query that matches no bill number is searched as words
 *  ("covid19", "k12"): `words` carries it for that. */
export type Query =
  | { kind: "none" }
  | { kind: "bill"; id: string; words: string[] }
  | { kind: "words"; words: string[] };

export function parseQuery(q: string): Query {
  const text = q.trim().toLowerCase();
  if (!text) return { kind: "none" };
  const words = text.split(/\s+/);
  if (/^[a-z]{1,5}[\s.-]*\d+[a-z]?$/.test(text)) return { kind: "bill", id: billKey(text), words };
  return { kind: "words", words };
}

export function matchesQuery(ix: Indexed, i: number, q: Query): boolean {
  if (q.kind === "none") return true;
  if (q.kind === "bill") return ix.ids[i].startsWith(q.id);
  return q.words.every((w) => {
    if (ix.hay[i].includes(w)) return true;
    const n = squash(w);
    return n !== "" && ix.hayN[i].includes(n);
  });
}

/** For a bill-number search, the bill with exactly that number comes first. */
export function exactFirst(ix: Indexed, idx: number[], q: Query): number[] {
  if (q.kind !== "bill") return idx;
  const exact = idx.filter((i) => ix.ids[i] === q.id);
  return exact.length ? [...exact, ...idx.filter((i) => ix.ids[i] !== q.id)] : idx;
}

/** YYYY-MM-DD, `days` before `today` (YYYY-MM-DD), in UTC like the dates in the data. */
export function daysBefore(today: string, days: number): string {
  const t = new Date(`${today}T00:00:00Z`);
  t.setUTCDate(t.getUTCDate() - days);
  return t.toISOString().slice(0, 10);
}

/** The last-action window a filter asks for, as inclusive YYYY-MM-DD bounds. */
export function dateBounds(f: Filters, today: string): { from: string; to: string } {
  if (f.range === "custom") return { from: f.from, to: f.to };
  const days = { "7d": 7, "30d": 30, "90d": 90, "365d": 365 }[f.range as string];
  return days ? { from: daysBefore(today, days), to: "" } : { from: "", to: "" };
}

/** Indices of the rows that pass every filter, in catalog order (search: see `parseQuery`). */
export function filter(ix: Indexed, f: Filters, today: string): number[] {
  const q = parseQuery(f.q);
  const out = filterWith(ix, f, today, q);
  if (!out.length && q.kind === "bill") return filterWith(ix, f, today, { kind: "words", words: q.words });
  return out;
}

function filterWith(ix: Indexed, f: Filters, today: string, q: Query): number[] {
  const { from, to } = dateBounds(f, today);
  const topics = new Set(f.topics);
  const out: number[] = [];
  for (let i = 0; i < ix.rows.length; i++) {
    const r = ix.rows[i];
    if (f.session && r.session !== f.session) continue;
    if (f.chamber && r.chamber !== f.chamber) continue;
    if (topics.size && !(r.tags ?? []).some((t) => topics.has(t))) continue;
    // A bill with no recorded action has no date to place, so a date filter leaves it out.
    if (from || to) {
      const d = r.latest_action;
      if (!d || (from && d < from) || (to && d > to)) continue;
    }
    if (!matchesQuery(ix, i, q)) continue;
    out.push(i);
  }
  return out;
}

export type SortKey = "id" | "session" | "title" | "latest_action";
export type Sort = { key: SortKey; dir: 1 | -1 };
/** Newest activity first, as on the site. */
export const DEFAULT_SORT: Sort = { key: "latest_action", dir: -1 };

const collator = new Intl.Collator("en", { numeric: true, sensitivity: "base" });

/** Sort row indices: empty values last in either direction, ties by bill number
 *  (numeric, so HB 2 comes before HB 10). */
export function sort(rows: Row[], idx: number[], s: Sort): number[] {
  const byId = (a: Row, b: Row) => collator.compare(a.id, b.id) || collator.compare(a.session, b.session);
  return idx.slice().sort((ia, ib) => {
    const a = rows[ia];
    const b = rows[ib];
    const av = a[s.key] ?? "";
    const bv = b[s.key] ?? "";
    if (av === bv) return byId(a, b);
    if (av === "") return 1;
    if (bv === "") return -1;
    const c = s.key === "id" ? byId(a, b) : s.key === "title" ? collator.compare(av, bv) : av < bv ? -1 : 1;
    return c * s.dir;
  });
}

/** Clicking a column: the same column flips direction; a new one starts newest first for
 *  dates and A to Z otherwise. */
export function nextSort(current: Sort, key: SortKey): Sort {
  if (current.key === key) return { key, dir: current.dir === 1 ? -1 : 1 };
  return { key, dir: key === "latest_action" ? -1 : 1 };
}

const CHAMBERS: Record<string, string> = { lower: "House", upper: "Senate", legislature: "Legislature" };
export const chamberLabel = (c: string) => CHAMBERS[c] ?? c.charAt(0).toUpperCase() + c.slice(1);

/** "2026-03-27" -> "Mar 27, 2026". */
export function formatDay(day: string | undefined): string {
  if (!day) return "";
  const d = new Date(`${day}T00:00:00Z`);
  if (Number.isNaN(d.getTime())) return day;
  return d.toLocaleDateString("en-US", { month: "short", day: "numeric", year: "numeric", timeZone: "UTC" });
}

/** Only http(s) links are ever opened (the CLI checks too; this is the window's own check). */
export const isWebUrl = (u: string | undefined): u is string => !!u && /^https?:\/\//i.test(u.trim());

/** For a topic filter: how many bills in scope were checked for the topics, when not all
 *  were. A topic `govbot tag` never scored a bill for is unknown for it, not "no". */
export function topicCoverage(
  topics: TopicCoverage[],
  chosen: string[],
  session: string,
): { checked: number; bills: number; unknown: boolean } | null {
  if (!chosen.length) return null;
  // Per session: its bills count once, however many topics are chosen, and a bill counts as
  // checked only as far as every chosen topic got (the smallest count; a guide, since the
  // topics may have scored different bills).
  const per = new Map<string, { bills: number; scored: number | null }>();
  for (const t of topics.filter((t) => chosen.includes(t.topic))) {
    for (const s of t.sessions) {
      if (session && s.session !== session) continue;
      const seen = per.get(s.session);
      if (!seen) per.set(s.session, { bills: s.bills, scored: s.scored });
      else seen.scored = seen.scored === null || s.scored === null ? null : Math.min(seen.scored, s.scored);
    }
  }
  let checked = 0;
  let bills = 0;
  let unknown = false;
  for (const s of per.values()) {
    bills += s.bills;
    if (s.scored === null) unknown = true;
    else checked += s.scored;
  }
  if (!unknown && checked >= bills) return null;
  return { checked, bills, unknown };
}

/** The bills in scope that were not checked for a chosen topic: a topic in a bill's `tags` (it
 *  cleared the threshold) or `tags_below_threshold` (checked, did not) means it was checked; a
 *  topic in neither means it was not. A bill missing any chosen topic is listed once. Only
 *  meaningful for tag files that record what was checked (`topicCoverage(...).unknown` is false). */
export function notChecked(rows: Row[], chosen: string[], session: string): Row[] {
  if (!chosen.length) return [];
  return rows.filter(
    (r) =>
      (!session || r.session === session) &&
      chosen.some((t) => !(r.tags ?? []).includes(t) && !(r.tags_below_threshold ?? []).includes(t)),
  );
}

export const thousands = (n: number) => n.toLocaleString("en-US");

/** One bill, as the bill panel is asked to open it: `state`, `session` and `bill` (the
 *  folder name) are what `govbot query bill` needs; `id` is the identifier for display. */
/** A downloaded jurisdiction. `stamp` changes when its data does (a download or update),
 *  so a list read before that is read again. */
export type Place = { code: string; name: string; stamp: string };

export type BillRef = {
  state: string;
  session: string;
  bill: string;
  id: string;
  /** The catalog row's latest action, so the panel agrees with the row it was opened from
   *  (the CLI's rule: newest by full timestamp, never after today). */
  latest_action?: string;
  latest_action_desc?: string;
};

/** Today on this computer's calendar, YYYY-MM-DD (toISOString would give UTC: tomorrow on
 *  a US evening). */
export function localToday(now = new Date()): string {
  return `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, "0")}-${String(now.getDate()).padStart(2, "0")}`;
}

/** The site's flag file for a jurisdiction (`docs/src/dashboard/flags/`): Congress uses the
 *  US flag, DC's is an SVG, everything else is `<code>.png`. Whether the file exists is up
 *  to the caller (flags.ts). */
export function flagFile(code: string): string {
  const c = code === "usa" ? "us" : code;
  return c === "dc" ? "dc.svg" : `${c}.png`;
}
