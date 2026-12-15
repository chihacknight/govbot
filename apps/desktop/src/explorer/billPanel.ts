// The bill panel's logic, free of Svelte so `npm test` can run it. The status timeline and
// the "Became law" chip are the website's Explore Legislation page's, ported from
// docs/src/dashboard/legislation.html at 8eeb27d (`billStageIndex`, the `law` test in
// `openDetails`). The shapes are `govbot query bill`'s (actions/govbot/src/query/bill.rs).

import { isWebUrl } from "./explorer.ts";

export type Link = { url?: string; media_type?: string; note?: string };
export type Doc = { note?: string; date?: string; classification?: string; links?: Link[] };
export type Action = { date?: string; description?: string; chamber?: string; classification?: string[] };
export type Sponsor = { name?: string; classification?: string; primary?: boolean; entity_type?: string };
export type Citation = { repo?: string; commit?: string; path?: string; source_url?: string };
export type MemberVote = { option?: string; voter_name?: string };
export type Vote = {
  chamber?: string;
  motion_text?: string;
  result?: string;
  start_date?: string;
  counts?: Record<string, number>;
  votes?: MemberVote[];
  citation?: Citation;
};
export type Bill = {
  state?: string;
  session?: string;
  id?: string;
  title?: string;
  chamber?: string;
  jurisdiction_name?: string;
  classification?: string[];
  actions?: Action[];
  sponsorships?: Sponsor[];
  versions?: Doc[];
  documents?: Doc[];
  sources?: Link[];
  citation?: Citation;
};
/** A summary `govbot summarize` wrote (schemas/govbot.query.bill.schema.json, `summary`). Machine
 *  written: it is always shown with its label and disclaimer, never as the bill's own words. */
export type AiSummary = {
  label: string;
  headline?: string;
  summary: string;
  based_on: string;
  truncated: boolean;
  model: string;
  generated_at: string;
  disclaimer: string;
};
/** `govbot query bill`'s answer, plus the app's `folder_on_disk` (absolute, or null). */
export type BillDetail = {
  bill: Bill;
  votes: Vote[];
  folder_on_disk: string | null;
  summary?: AiSummary;
  /** The summaries file is damaged or newer than this govbot; the bill is still here. */
  summary_error?: string;
};

/** The small print under an AI summary: what it read, which model, when. */
export function summaryDetails(s: AiSummary): string {
  const day = s.generated_at.slice(0, 10);
  const read = s.truncated ? `${s.based_on} (only the start of it, the bill is long)` : s.based_on;
  return `Based on ${read}. Model ${s.model}, ${day}.`;
}

export const STAGES = ["Introduced", "Committee", "Passed House", "Senate", "Governor"];
/** The stages for a bill that starts in the Senate (IL's SB, WY's SF): the chambers swap. */
export const SENATE_STAGES = ["Introduced", "Committee", "Passed Senate", "House", "Governor"];

/** The timeline's labels for a bill from this chamber (`upper` starts in the Senate). A bill
 *  of Congress (`usa`) ends with the President, not a governor. */
export function stageLabels(origin: string | undefined, state?: string): string[] {
  const labels = origin === "upper" ? SENATE_STAGES : STAGES;
  return state === "usa" ? [...labels.slice(0, -1), "President"] : labels;
}

/** How far the bill got (an index into `stageLabels(origin)`). Open States classifies most
 *  actions (`passage`, `referral-committee`, `executive-signature`, ...) and says which chamber
 *  took them, so those decide first: a passage is stage 2 (passed its first chamber), and any
 *  later action in the other chamber means it reached the second (stage 3). The site's wording
 *  rules stay as a fallback for actions without classifications, read for the bill's own
 *  chamber order: for a House bill "passed the house" is stage 2 and "arrive in senate" stage
 *  3; for a Senate bill (`origin` "upper") the other way round. IL writes "Third Reading -
 *  Short Debate - Passed" and "Arrive in Senate", which the site's rules never matched.
 *  Wording and classifications differ by state, so this is a guide, not a fact. */
export function stageIndex(actions: Action[] | undefined, today?: string, origin?: string): number {
  // A scheduled or future-dated action hasn't happened yet.
  const list = (actions ?? []).filter((a) => !today || !a.date || a.date.slice(0, 10) <= today);
  const all = list.map((a) => a.description ?? "").join(" | ").toLowerCase();
  const has = (a: Action, ...cs: string[]) => (a.classification ?? []).some((c) => cs.some((k) => c === k || c.startsWith(`${k}-`)));
  const legislative = (c: string | undefined) => c === "lower" || c === "upper";
  const [first, second, firstWord, secondWord] =
    origin === "upper" ? ["senate", "house", "upper", "lower"] : ["house", "senate", "lower", "upper"];
  let i = 0;
  if (/committee|referred|assigned to|first reading|second reading|do pass|reported/.test(all)) i = Math.max(i, 1);
  if (list.some((a) => has(a, "referral", "committee-passage", "reading-2"))) i = Math.max(i, 1);
  const passedFirst = new RegExp(`passed (the )?${first}|${first} passed|passed ${firstWord}|third reading[^|]*\\bpassed\\b`);
  if (passedFirst.test(all)) i = Math.max(i, 2);
  const firstPassage = list.findIndex((a) => has(a, "passage"));
  if (firstPassage >= 0) {
    i = Math.max(i, 2);
    const from = list[firstPassage].chamber;
    if (legislative(from) && list.slice(firstPassage + 1).some((a) => legislative(a.chamber) && a.chamber !== from)) i = Math.max(i, 3);
  }
  const reachedSecond = new RegExp(
    `passed (the )?${second}|${second} passed|passed ${secondWord}|concurred|sent to (the )?${second}|arrived? in (the )?${second}`,
  );
  if (reachedSecond.test(all)) i = Math.max(i, 3);
  if (/governor|signed into law|public act|chaptered|enacted|approved by governor|became law|delivered to (the )?governor/.test(all)) i = Math.max(i, 4);
  if (list.some((a) => has(a, "executive-receipt", "executive-signature", "became-law"))) i = Math.max(i, 4);
  return i;
}

const hasClass = (classes: string[] | undefined, ...cs: string[]) => (classes ?? []).some((c) => cs.some((k) => c === k || c.startsWith(`${k}-`)));

/** The site's "Became law" chip: the latest action says so. Open States' classification of
 *  that action (`became-law`, `executive-signature`) decides when it has one; otherwise its
 *  wording (IL "Public Act", Congress "Became Public Law No: ...", WY "Assigned Chapter Number", "Governor Signed"). */
export function becameLaw(latestAction: string | undefined, classes?: string[]): boolean {
  if (hasClass(classes, "became-law", "executive-signature")) return true;
  return /public act|governor approved|chaptered|signed into law|became public law|assigned chapter|became law|governor signed|signed by (the )?governor|approved by (the )?governor/i.test(
    latestAction ?? "",
  );
}

/** Passage by a whole chamber. A `passage` classification says so (committee passage and
 *  readings have their own); without classifications the wording decides ("Third Reading -
 *  Short Debate - Passed", "Passed both houses", "Motion to concur passed"), leaving out
 *  committee votes, failures, and steps on the way ("COW:Passed", "2nd Reading:Passed",
 *  "Passed to third reading", amendments, "non-concurred"). */
export function passedChamber(desc: string | undefined, classes?: string[]): boolean {
  if (classes && classes.length) return hasClass(classes, "passage") && !hasClass(classes, "committee-passage");
  const d = desc ?? "";
  return (
    /\b(passed|concurred|adopted)\b/i.test(d) &&
    !/committee|\bnot\b|\bfail|\bpostpone|\bcow\b|2nd reading|second reading|to (3rd|third) reading|amendment|non-?concur/i.test(d)
  );
}

/** Newest action: the latest date, and among equal dates the one listed last. */
export function latestAction(actions: Action[] | undefined, today?: string): Action | undefined {
  let best: Action | undefined;
  for (const a of actions ?? []) {
    if (today && a.date && a.date.slice(0, 10) > today) continue;
    if (!best || (a.date ?? "") >= (best.date ?? "")) best = a;
  }
  return best;
}

/** Actions newest first (the CLI prints oldest first), keeping listed order within a day
 *  reversed too, so the last thing that happened is first. */
export function newestFirst(actions: Action[] | undefined): Action[] {
  return (actions ?? [])
    .map((a, i) => ({ a, i }))
    .sort((x, y) => (y.a.date ?? "").localeCompare(x.a.date ?? "") || y.i - x.i)
    .map((x) => x.a);
}

/** Primary sponsors, then the rest (as written; no party is known here). */
export function sponsorGroups(s: Sponsor[] | undefined): { primary: string[]; other: string[] } {
  const primary: string[] = [];
  const other: string[] = [];
  for (const x of s ?? []) {
    if (!x.name) continue;
    (x.primary || x.classification === "primary" ? primary : other).push(x.name);
  }
  return { primary, other };
}

/** Every link of a list of documents (versions, documents) that is a web link, keeping the
 *  document's note as its label. */
export function docLinks(docs: Doc[] | undefined): { label: string; url: string; type: string }[] {
  const out: { label: string; url: string; type: string }[] = [];
  for (const d of docs ?? []) {
    for (const l of d.links ?? []) {
      if (!isWebUrl(l.url)) continue;
      out.push({ label: d.note || l.note || "Document", url: l.url.trim(), type: fileType(l.media_type, l.url.trim()) });
    }
  }
  return out;
}

/** The sources, web links only, one per address. */
export function sourceLinks(sources: Link[] | undefined, citationUrl?: string): { label: string; url: string }[] {
  const seen = new Set<string>();
  const out: { label: string; url: string }[] = [];
  for (const s of [...(sources ?? []), { url: citationUrl }]) {
    if (!isWebUrl(s.url) || seen.has(s.url.trim())) continue;
    seen.add(s.url.trim());
    out.push({ label: s.note || hostOf(s.url), url: s.url.trim() });
  }
  return out;
}

export function hostOf(url: string): string {
  try {
    return new URL(url).host;
  } catch {
    return url;
  }
}

function fileType(media: string | undefined, url: string): string {
  const m = (media ?? "").toLowerCase();
  if (m.includes("pdf") || /\.pdf($|\?)/i.test(url)) return "PDF";
  if (m.includes("html") || /\.html?($|\?)/i.test(url)) return "Web page";
  if (m.includes("word") || /\.docx?($|\?)/i.test(url)) return "Word";
  return "";
}

/** Counts in a stable order (yes, no, then the rest), e.g. [["yes", 43], ["no", 14]]. */
export function countList(counts: Record<string, number> | undefined): [string, number][] {
  const order = ["yes", "no", "not voting", "absent", "excused", "other"];
  const rank = (k: string) => (order.includes(k) ? order.indexOf(k) : order.length);
  return Object.entries(counts ?? {}).sort((a, b) => rank(a[0]) - rank(b[0]) || a[0].localeCompare(b[0]));
}

/** "43 yes, 14 no, 2 absent": zero counts are left out, except yes and no. */
export function countSummary(counts: Record<string, number> | undefined): string {
  return countList(counts)
    .filter(([k, n]) => n > 0 || k === "yes" || k === "no")
    .map(([k, n]) => `${n} ${k}`)
    .join(", ");
}

/** "" when a roll call's recorded totals and the members listed agree (or one of them is
 *  missing); else a plain line saying where they differ, so a count is never trusted over the
 *  names, or the names over the count, without being told. */
export function tallyDisagreement(v: Pick<Vote, "counts" | "votes">): string {
  if (!v.counts || !v.votes?.length) return "";
  // Only yes, no, and everyone else together: sources word the others differently (a count of
  // "absent" with names listed "not voting"), and that is not a disagreement.
  const split = (get: (k: string) => number, keys: string[]) => {
    const rest = keys.filter((k) => k !== "yes" && k !== "no").reduce((n, k) => n + get(k), 0);
    return { yes: get("yes"), no: get("no"), other: rest };
  };
  const listed: Record<string, number> = {};
  for (const m of v.votes) listed[m.option || "other"] = (listed[m.option || "other"] ?? 0) + 1;
  const keys = [...new Set([...Object.keys(v.counts), ...Object.keys(listed)])];
  const a = split((k) => v.counts?.[k] ?? 0, keys);
  const b = split((k) => listed[k] ?? 0, keys);
  const diffs = (["yes", "no", "other"] as const)
    .filter((k) => a[k] !== b[k])
    .map((k) => `${a[k]} ${k === "other" ? "other" : k} recorded, ${b[k]} named`);
  return diffs.length ? `The recorded totals and the names listed differ: ${diffs.join("; ")}.` : "";
}

/** Member votes grouped by option, in the same order as countList; names sorted. */
export function votersByOption(votes: MemberVote[] | undefined): [string, string[]][] {
  const groups = new Map<string, string[]>();
  for (const v of votes ?? []) {
    const k = v.option || "other";
    groups.set(k, [...(groups.get(k) ?? []), v.voter_name ?? "?"]);
  }
  const counts: Record<string, number> = {};
  for (const [k, names] of groups) counts[k] = names.length;
  return countList(counts).map(([k]) => [k, (groups.get(k) ?? []).sort((a, b) => a.localeCompare(b))]);
}

/** Roll calls newest first, as the actions are. */
export function votesNewestFirst(votes: Vote[] | undefined): Vote[] {
  return (votes ?? [])
    .map((v, i) => ({ v, i }))
    .sort((x, y) => (y.v.start_date ?? "").localeCompare(x.v.start_date ?? "") || y.i - x.i)
    .map((x) => x.v);
}

/** What the CLI cites for the bill, as one line a person can read. */
export function citationLine(c: Citation | undefined, commit?: string): string {
  if (!c?.repo) return "";
  return `${c.repo}${commit ? ` @ ${commit}` : ""} · ${c.path ?? ""}`.trim();
}
