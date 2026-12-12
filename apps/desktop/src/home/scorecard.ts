// The scorecard on Home: a letter for each politician's involvement, worked out from
// `govbot audit`'s answer on this computer. Involvement only, never a stance: a "yes" and a
// "no" count the same. Every count is a count of cited items (votes, bills), so the
// (sources) drawer can list exactly what was counted.
//
// The rules are scorecard.v1 (below). Pass 2 moves them into `govbot scorecard`, with grades
// against chamber peers; until then the letters use the fixed cutoffs here.

import type { Audit, Audited, Sponsorship, Vote } from "../politicians/audit.ts";
import type { Evidence, SourceSection } from "./sources.ts";

export type { Evidence } from "./sources.ts";
export type Letter = "A" | "B" | "C" | "D" | "F";
export type Area = { key: "attendance" | string; label: string; letter: Letter | null; value: number | null; formula: string; evidence: Evidence[]; notes?: string[]; empty?: string };
export type Grades = {
  [politicianId: string]: {
    impact: Letter | null;
    value: number | null;
    formula: string;
    areas: Area[];
    /** How the letters were given: by rank among `peers` in the same chamber, or by the
     *  fixed cutoffs when the audit has fewer than RULES.peers.min of them. */
    basis: { kind: "peers"; peers: number; graded: number; chamber: string; leftOut: string[] } | { kind: "fixed"; peers: number; chamber: string };
  };
};

/** scorecard.v1: every weight and cutoff in one place, named in the drawer. */
export const RULES = {
  version: "scorecard.v1",
  /** A score (0 to 1) at or above each cutoff gets that letter; below the last, F. */
  cutoffs: [
    ["A", 0.9],
    ["B", 0.8],
    ["C", 0.7],
    ["D", 0.6],
  ] as [Letter, number][],
  /** An issue's score: voting on its roll calls, and writing its bills. */
  issue: { voting: 0.6, authoring: 0.4, sponsored: 3, cosponsored: 2, fullMarks: 6 },
  /** Fewer roll calls (attendance), or votes and bills together (an issue): no letter. */
  min: 5,
  /** Politician Impact: attendance, and the average of the issue scores. */
  impact: { attendance: 0.4, issues: 0.6 },
  /** With at least this many in the same chamber (the politician included), letters go by
   *  rank among them instead of the fixed cutoffs: A when they match or beat 90% of the
   *  others, B 70%, C 40%, D 15%, F below (about the top 10%, next 20%, middle 30%, next 25%,
   *  bottom 15%). */
  peers: {
    min: 5,
    cutoffs: [
      ["A", 0.9],
      ["B", 0.7],
      ["C", 0.4],
      ["D", 0.15],
    ] as [Letter, number][],
  },
} as const;

/** Where `value` ranks among `values` (its own included): the share of the others it matches
 *  or beats, so a tie never counts against anyone (many members score 100% on an issue).
 *  The best of five distinct values is at 1, the worst at 0; alone, 1. */
export function percentile(value: number, values: number[]): number {
  if (values.length <= 1) return 1;
  let atMost = 0;
  for (const v of values) if (v <= value + 1e-9) atMost++;
  return (atMost - 1) / (values.length - 1);
}

/** A letter by rank among chamber peers (RULES.peers). */
export function peerLetter(value: number | null, values: number[]): Letter | null {
  // No one to rank against (no member has this number): not enough data, never a top rank.
  if (value === null || values.length === 0) return null;
  const p = percentile(value, values);
  for (const [l, min] of RULES.peers.cutoffs) if (p >= min - 1e-9) return l;
  return "F";
}

export function letterFor(score: number | null): Letter | null {
  if (score === null || !Number.isFinite(score)) return null;
  for (const [l, min] of RULES.cutoffs) if (score >= min - 1e-9) return l;
  return "F";
}

const co = (n: number) => `${n} co-sponsored`;
const pct = (x: number) => `${Math.round(x * 100)}%`;
const plural = (n: number, one: string, many = `${one}s`) => `${n.toLocaleString("en-US")} ${n === 1 ? one : many}`;

/** "renter-protections" as "Renter protections". */
export function issueLabel(tag: string): string {
  const s = tag.replace(/-/g, " ");
  return s.charAt(0).toUpperCase() + s.slice(1);
}

const onIssue = (tags: { tag: string }[] | undefined, issue: string) => (tags ?? []).some((t) => t.tag === issue);
const billName = (b: { identifier: string; title: string }) => `${b.identifier} ${b.title}`.trim();
const when = (d?: string | null) => (d ? d.slice(0, 10) : "date not recorded");
const uncertain = (m?: { confidence: string }) => (m && m.confidence === "medium" ? " (name match not certain)" : "");

function voteEvidence(v: Vote, missed: boolean): Evidence {
  const did = missed ? "Didn't vote on" : v.vote === "yes" ? "Voted yes on" : v.vote === "no" ? "Voted no on" : `Voted (${v.label || "other"}) on`;
  return { text: `${did} ${billName(v.bill)}: ${v.motion || "roll call"}, ${when(v.date)}${uncertain(v.match)}`, citation: v.citation };
}
function sponsorEvidence(s: Sponsorship): Evidence {
  return { text: `${s.role === "primary" ? "Sponsored" : "Co-sponsored"} ${billName(s.bill)}, ${when(s.date)}${uncertain(s.match)}`, citation: s.citation };
}

/** Attendance: the share of all the session's roll calls they voted on (any answer counts as
 *  voting), from `attendance` (every bill's roll calls, whatever the issues). An older govbot
 *  without it: the roll calls on the person's issues, said so. Fewer than RULES.min: no letter. */
export function attendance(p: Audited): Area {
  const all = p.attendance;
  const total = all ? all.roll_calls : p.votes.length;
  const missed: Evidence[] = all
    ? (all.missed_votes ?? []).map((m) => ({ text: `Didn't vote on ${billName(m.bill)}: ${m.motion || "roll call"}, ${when(m.date)}`, citation: m.citation }))
    : p.votes.filter((v) => v.vote === "not_voting").map((v) => voteEvidence(v, true));
  const missedN = all ? all.not_voting : missed.length;
  const scope = all ? `${all.sessions?.length ? `in ${all.sessions.join(", ")}` : "in the downloaded sessions"}, on every bill` : "on your issues only (this version of govbot doesn't count every roll call yet)";
  const notes = all && all.missed_votes && all.missed_votes.length < missedN ? [`${missed.length} of the ${missedN} missed votes are listed.`] : undefined;
  const base = { key: "attendance", label: "Attendance", evidence: missed, empty: "They missed none.", notes };
  if (total < RULES.min) {
    return { ...base, letter: null, value: null, formula: `Not enough data: ${plural(total, "recorded vote")} ${scope}, fewer than ${RULES.min}.` };
  }
  const value = (total - missedN) / total;
  return {
    ...base,
    letter: letterFor(value),
    value,
    formula: `Voted on ${(total - missedN).toLocaleString("en-US")} of ${plural(total, "roll call")} ${scope} (${pct(value)}). Listed below: the ${plural(missedN, "vote")} they missed.`,
  };
}

/** One issue: 60% voting on its roll calls, 40% writing its bills (sponsored 3 points,
 *  co-sponsored 2, full marks at 6). No roll calls on it, or fewer than RULES.min votes and
 *  bills together: not enough data for a letter. */
export function issueArea(p: Audited, issue: string): Area {
  const r = RULES.issue;
  const words = issue.replace(/-/g, " ");
  const votes = p.votes.filter((v) => onIssue(v.bill.tags, issue));
  const missed = votes.filter((v) => v.vote === "not_voting").length;
  const voted = votes.length - missed;
  const bills = p.sponsored.filter((s) => onIssue(s.bill.tags, issue));
  const led = bills.filter((s) => s.role === "primary").length;
  const joined = bills.length - led;
  const points = led * r.sponsored + joined * r.cosponsored;
  const authoring = Math.min(1, points / r.fullMarks);
  const evidence = [...bills.map(sponsorEvidence), ...votes.map((v) => voteEvidence(v, v.vote === "not_voting"))];
  const wrote = `${plural(led, "bill")} sponsored and ${co(joined)} on ${words}: ${points} of ${r.fullMarks} points`;
  const base = { key: issue, label: issueLabel(issue), evidence };
  if (votes.length === 0) {
    return { ...base, letter: null, value: null, formula: `Not enough data: no recorded votes on ${words} in the downloaded data. For the record, ${wrote}.` };
  }
  if (votes.length + bills.length < RULES.min) {
    return {
      ...base,
      letter: null,
      value: null,
      formula: `Not enough data: ${plural(votes.length, "recorded vote")} and ${plural(bills.length, "bill")} on ${words}, fewer than ${RULES.min} together.`,
    };
  }
  const voting = voted / votes.length;
  const value = r.voting * voting + r.authoring * authoring;
  return {
    ...base,
    letter: letterFor(value),
    value,
    formula: `Voted on ${voted} of ${plural(votes.length, "recorded vote")} on ${words} (${pct(voting)}, 60% of the grade); ${wrote} (${pct(authoring)}, 40%). Score ${pct(value)}.`,
  };
}

type Card = Grades[string];

/** One politician's numbers with the fixed-cutoff letters. Politician Impact needs graded
 *  attendance and at least one graded issue. */
function card(p: Audited, issues: string[], chamber: string): Card {
  const att = attendance(p);
  const areas = [att, ...issues.map((i) => issueArea(p, i))];
  const scored = areas.slice(1).filter((a) => a.value !== null) as (Area & { value: number })[];
  const w = RULES.impact;
  let value: number | null = null;
  let formula: string;
  if (att.value === null) {
    formula = "Not enough data: Politician Impact needs an attendance grade, and there isn't one.";
  } else if (!scored.length) {
    formula = "Not enough data: Politician Impact needs at least one of your issues graded, and none has enough votes and bills.";
  } else {
    const avg = scored.reduce((s, a) => s + a.value, 0) / scored.length;
    value = w.attendance * att.value + w.issues * avg;
    formula = `40% attendance (${pct(att.value)}) and 60% the average of ${plural(scored.length, "graded issue")} (${pct(avg)}). Score ${pct(value)}.`;
  }
  return { impact: letterFor(value), value, formula, areas, basis: { kind: "fixed", peers: 0, chamber } };
}

/** A chamber's numbers for ranking: per member, Politician Impact and each area's score
 *  (columns named by `keys`, "impact" first). Small enough to keep between launches. */
export type PeerTable = { members: number; keys: string[]; rows: (number | null)[][]; left_out?: string[] };

/** The ranking numbers of every politician in `audit` (a chamber-wide look), worked out the
 *  same way as the person's own cards. */
export function peerTable(audit: Audit, issues: string[]): PeerTable {
  const keys = ["impact", "attendance", ...issues];
  const rows = audit.politicians.map((q) => {
    const c = card(q, issues, q.politician.office_label);
    return [c.value, ...c.areas.map((a) => a.value)];
  });
  // Who has no Politician Impact (too few records), by name, for the drawer.
  const left_out = audit.politicians.filter((_, i) => rows[i][0] === null).map((q) => q.politician.name);
  return { members: rows.length, keys, rows, left_out };
}

/** Every politician's scorecard: attendance, each issue, and Politician Impact.
 *  `chambers` (office to a chamber-wide PeerTable): with RULES.peers.min or more members,
 *  letters go by rank among them; else the fixed cutoffs. A chamber not given ranks among the
 *  same office in `audit` itself, when there are enough. */
export function grade(audit: Audit, issues: string[], chambers: Record<string, PeerTable | undefined> = {}): Grades {
  const out: Grades = {};
  const tables = new Map<string, PeerTable>();
  for (const p of audit.politicians) {
    const office = p.politician.office;
    const chamber = p.politician.office_label;
    const g = card(p, issues, chamber);
    out[p.politician.id] = g;
    let table = chambers[office] ?? tables.get(office);
    if (!table) {
      table = peerTable({ ...audit, politicians: audit.politicians.filter((q) => q.politician.office === office) }, issues);
      tables.set(office, table);
    }
    g.basis.peers = table.members;
    if (table.members < RULES.peers.min) continue;
    const column = (key: string) => {
      const i = table!.keys.indexOf(key);
      return i < 0 ? [] : table!.rows.map((r) => r[i]).filter((v): v is number => v !== null);
    };
    g.basis = { kind: "peers", peers: table.members, graded: column("impact").length, chamber, leftOut: table.left_out ?? [] };
    g.impact = peerLetter(g.value, column("impact"));
    for (const a of g.areas) a.letter = peerLetter(a.value, column(a.key));
  }
  return out;
}

/** Who the letters rank against: "all 59 State Senate members", or, when some have too few
 *  records for a Politician Impact, "the 75 of 118 State House members with enough records". */
export function rankedAmong(b: Grades[string]["basis"]): string {
  if (b.kind !== "peers" || b.graded >= b.peers) return `all ${b.peers} ${b.chamber} members`;
  return `the ${b.graded} of ${b.peers} ${b.chamber} members with enough records`;
}

/** The drawer's line on how the letters were given. */
export function basisLine(g: Grades[string]): string {
  const b = g.basis;
  return b.kind === "peers"
    ? `${RANK_LINE.replace("all members", rankedAmong(b))} Each number is ranked against theirs, worked out the same way.`
    : `${CUTOFFS_LINE} Fixed cutoffs, because ${b.peers <= 1 ? "no other" : `only ${b.peers}`} ${b.chamber} ${b.peers <= 1 ? "member is" : "members are"} here to rank against (ranking needs ${RULES.peers.min}).`;
}

/** The drawer's account of who the letters rank against (after Politician Impact). */
function rankedSection(g: Grades[string]): SourceSection[] {
  const b = g.basis;
  if (b.kind !== "peers") return [];
  return [
    {
      heading: "Ranked against",
      value: `${b.graded} of ${b.peers}`,
      formula: `Every ${b.chamber} member's numbers, from govbot audit --chamber on the data on this computer, worked out the same way as this card. Members without a Politician Impact (too few roll calls or graded issues) are left out.`,
      evidence: b.leftOut.map((name) => ({ text: `Left out, too few records: ${name}` })),
      notes: b.leftOut.length ? [`${b.leftOut.length} of ${b.peers} left out.`] : [],
    },
  ];
}

/** The drawer's sections for one politician: Politician Impact first, then each area. */
export function sections(g: Grades[string]): SourceSection[] {
  return [
    { heading: "Politician Impact", letter: g.impact ?? "Not enough data", value: g.value === null ? null : pct(g.value), formula: g.formula, evidence: [], notes: [basisLine(g)] },
    ...rankedSection(g),
    ...g.areas.map((a) => ({
      heading: a.label,
      letter: a.letter ?? "Not enough data",
      value: a.value === null ? null : pct(a.value),
      formula: a.formula,
      evidence: a.evidence,
      notes: a.notes,
      empty: a.empty,
    })),
  ];
}

export const CUTOFFS_LINE = `Letters by fixed cutoffs: ${RULES.cutoffs.map(([l, m]) => `${l} from ${pct(m)}`).join(", ")}, F below.`;
export const RANK_LINE = "Letters by rank among all members: A when they match or beat 90% of the others, B 70%, C 40%, D 15%, F below.";
export const MIN_LINE = `No letter under ${RULES.min} votes or bills.`;
