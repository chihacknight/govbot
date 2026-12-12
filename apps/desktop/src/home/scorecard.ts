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
    basis: { kind: "peers"; peers: number; chamber: string } | { kind: "fixed"; peers: number; chamber: string };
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
  /** Politician Impact: attendance, and the average of the issue scores. */
  impact: { attendance: 0.4, issues: 0.6 },
  /** With at least this many in the same chamber (the politician included), letters go by
   *  rank among them instead of the fixed cutoffs: A the top 10%, B the next 20%, C the
   *  middle 30%, D the next 25%, F the bottom 15%. */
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

/** Where `value` ranks among `values` (its own included): the share it beats, ties counting
 *  half, so the best of five is at 0.9 and the worst at 0.1. */
export function percentile(value: number, values: number[]): number {
  let below = 0;
  let same = 0;
  for (const v of values) {
    if (Math.abs(v - value) < 1e-9) same++;
    else if (v < value) below++;
  }
  return (below + same / 2) / values.length;
}

/** A letter by rank among chamber peers (RULES.peers). */
export function peerLetter(value: number | null, values: number[]): Letter | null {
  if (value === null) return null;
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

/** Attendance: the share of roll calls they voted on (any answer counts as voting). */
export function attendance(p: Audited): Area {
  const total = p.votes.length;
  const missed = p.votes.filter((v) => v.vote === "not_voting");
  if (total === 0) {
    return { key: "attendance", label: "Attendance", letter: null, value: null, formula: "No recorded votes for them in the downloaded data, so no attendance grade.", evidence: [] };
  }
  const value = (total - missed.length) / total;
  return {
    key: "attendance",
    label: "Attendance",
    letter: letterFor(value),
    value,
    formula: `Voted on ${(total - missed.length).toLocaleString("en-US")} of ${plural(total, "recorded vote")} (${pct(value)}). Listed below: the ${plural(missed.length, "vote")} they missed.`,
    evidence: missed.map((v) => voteEvidence(v, true)),
    empty: "They missed none.",
  };
}

/** One issue: 60% voting on its roll calls, 40% writing its bills (sponsored 3 points,
 *  co-sponsored 2, full marks at 6). No roll calls on it: not enough data for a letter. */
export function issueArea(p: Audited, issue: string): Area {
  const r = RULES.issue;
  const votes = p.votes.filter((v) => onIssue(v.bill.tags, issue));
  const missed = votes.filter((v) => v.vote === "not_voting").length;
  const voted = votes.length - missed;
  const bills = p.sponsored.filter((s) => onIssue(s.bill.tags, issue));
  const led = bills.filter((s) => s.role === "primary").length;
  const joined = bills.length - led;
  const points = led * r.sponsored + joined * r.cosponsored;
  const authoring = Math.min(1, points / r.fullMarks);
  const evidence = [...bills.map(sponsorEvidence), ...votes.map((v) => voteEvidence(v, v.vote === "not_voting"))];
  const wrote = `${plural(led, "bill")} sponsored and ${co(joined)} on ${issue.replace(/-/g, " ")}: ${points} of ${r.fullMarks} points`;
  if (votes.length === 0) {
    return {
      key: issue,
      label: issueLabel(issue),
      letter: null,
      value: null,
      formula: `Not enough data: no recorded votes on ${issue.replace(/-/g, " ")} in the downloaded data. For the record, ${wrote}.`,
      evidence,
    };
  }
  const voting = voted / votes.length;
  const value = r.voting * voting + r.authoring * authoring;
  return {
    key: issue,
    label: issueLabel(issue),
    letter: letterFor(value),
    value,
    formula: `Voted on ${voted} of ${plural(votes.length, "recorded vote")} on ${issue.replace(/-/g, " ")} (${pct(voting)}, 60% of the grade); ${wrote} (${pct(authoring)}, 40%). Score ${pct(value)}.`,
    evidence,
  };
}

/** Every politician's scorecard: attendance, each issue, and Politician Impact. */
export function grade(audit: Audit, issues: string[]): Grades {
  const out: Grades = {};
  for (const p of audit.politicians) {
    const att = attendance(p);
    const areas = [att, ...issues.map((i) => issueArea(p, i))];
    const scored = areas.slice(1).filter((a) => a.value !== null) as (Area & { value: number })[];
    const avg = scored.length ? scored.reduce((s, a) => s + a.value, 0) / scored.length : null;
    let value: number | null = null;
    let formula: string;
    const w = RULES.impact;
    if (att.value !== null && avg !== null) {
      value = w.attendance * att.value + w.issues * avg;
      formula = `40% attendance (${pct(att.value)}) and 60% the average of ${plural(scored.length, "issue grade")} (${pct(avg)}). Score ${pct(value)}.`;
    } else if (att.value !== null) {
      value = att.value;
      formula = `Attendance only (${pct(att.value)}): none of your issues had recorded votes to grade.`;
    } else if (avg !== null) {
      value = avg;
      formula = `The average of ${plural(scored.length, "issue grade")} (${pct(avg)}): no attendance data.`;
    } else {
      formula = "Not enough data for a grade: no recorded votes for them in the downloaded data.";
    }
    out[p.politician.id] = { impact: letterFor(value), value, formula, areas, basis: { kind: "fixed", peers: 1, chamber: p.politician.office_label } };
  }
  // Enough of the same chamber in this audit: grade each number by rank among them.
  const byOffice = new Map<string, string[]>();
  for (const p of audit.politicians) byOffice.set(p.politician.office, [...(byOffice.get(p.politician.office) ?? []), p.politician.id]);
  for (const [, ids] of byOffice) {
    for (const id of ids) out[id].basis.peers = ids.length;
    if (ids.length < RULES.peers.min) continue;
    const cards = ids.map((id) => out[id]);
    const values = (pick: (g: Grades[string]) => number | null) => cards.map(pick).filter((v): v is number => v !== null);
    const impacts = values((g) => g.value);
    for (const g of cards) {
      g.basis = { kind: "peers", peers: ids.length, chamber: g.basis.chamber };
      g.impact = peerLetter(g.value, impacts);
      g.areas.forEach((a, i) => {
        a.letter = peerLetter(a.value, values((h) => h.areas[i].value));
      });
    }
  }
  return out;
}

/** The drawer's line on how the letters were given. */
export function basisLine(g: Grades[string]): string {
  const b = g.basis;
  return b.kind === "peers"
    ? `Letters by rank among the ${b.peers} ${b.chamber} members in this look: A the top 10%, B the next 20%, C the middle 30%, D the next 25%, F the bottom 15%.`
    : `Letters by fixed cutoffs (${CUTOFFS_LINE.replace(/^Letters: /, "").replace(/\.$/, "")}): this look has ${b.peers === 1 ? "no other" : `only ${b.peers}`} ${b.chamber} ${b.peers === 1 ? "member" : "members"} to rank against, fewer than ${RULES.peers.min}.`;
}

/** The drawer's sections for one politician: Politician Impact first, then each area. */
export function sections(g: Grades[string]): SourceSection[] {
  return [
    { heading: "Politician Impact", letter: g.impact ?? "Not enough data", value: g.value === null ? null : pct(g.value), formula: g.formula, evidence: [], notes: [basisLine(g)] },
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

export const CUTOFFS_LINE = `Letters: ${RULES.cutoffs.map(([l, m]) => `${l} from ${pct(m)}`).join(", ")}, F below.`;
