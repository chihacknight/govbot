// The scorecard on Home: how involved each politician was, worked out from `govbot audit`'s
// answer on this computer. Involvement only, never merit or a stance: a "yes" and a "no" count
// the same. On screen a letter is a level (LEVELS, below), never a grade. Every count is a
// count of cited items (votes, bills), so the (sources) drawer can list exactly what was counted.
//
// The rules are scorecard.v1 (below). Pass 2 moves them into `govbot scorecard`, with grades
// against chamber peers; until then the letters use the fixed cutoffs here.

import { chipText } from "../politicians/mine.ts";
import type { Audit, Audited, Sponsorship, Vote } from "../politicians/audit.ts";
import type { Evidence, SourceSection } from "./sources.ts";

export type { Evidence } from "./sources.ts";
export type Letter = "A" | "B" | "C" | "D" | "F";
export type Area = { key: "attendance" | string; label: string; letter: Letter | null; value: number | null; formula: string; evidence: Evidence[]; notes?: string[]; empty?: string; why?: string; billsOnly?: boolean;
  /** What the row says in place of a number, when it isn't "Too little to rate". */
  instead?: string;
  /** The row's counts in words, shown on the card in place of the blended percent:
   *  "7 votes, 2 bills", "Voted on 97% of roll calls". */
  counts?: string;
  /** The share of the issue's bills they voted on, always with both numbers:
   *  "Voted on 71% (5 of 7 bills)". Not set when the total isn't known. */
  share?: string;
  /** Exact counts behind `counts`: the bills they were part of, of the bills found on the issue. */
  /** What the drawer says about the row: the counts it shows (the old blended-score `formula` stays for the tests and the ranking). */
  explain?: string;
  tally?: { involved: number; votedBills: number; total: number | null };
  /** Money linked to this issue by name, once donor data feeds the row: "$12k linked". Sits
   *  beside the counts and never changes the level (see rowText). Not set yet. */
  money?: string;
  /** Its place in the chamber, when letters go by rank: "280th of 330". */
  rank?: { pos: number; of: number; billsOnly?: boolean; list?: { name: string; value: number; self: boolean }[] } };
export type Grades = {
  [politicianId: string]: {
    impact: Letter | null;
    value: number | null;
    formula: string;
    areas: Area[];
    /** Why there's no record to grade them on (no roll calls at all), in plain words. */
    why?: string;
    /** Their chamber has no roll calls in the data at all: said once on Home (this sentence),
     *  no attendance grade, and issues graded on sponsorship only. */
    billsOnly?: string;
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
  /** Overall involvement: attendance, and the average of the issue scores. */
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

// ---------------------------------------------------------------------------------------------
// How a letter shows on screen. Every level word and label is here, so a different display
// (owner queue Q52) is a change to this block only. The letters and the math stay as they are.

/** What the card's counts are, for the drawer and the card's one-line footer. */
export const COUNT_RULE = "Each number is a count of bills and votes in the data on this computer. An issue's total is the bills Govbot found on that issue in the sessions it read, in both chambers, so it includes bills that never got a vote in their chamber. They were \"involved\" in a bill when they cast a vote on it or sponsored or co-sponsored it; a missed vote doesn't count as involved.";
export const COUNT_NOTE = "A yes and a no count the same. These counts say nothing about whether they voted well or got results.";
export function countsLine(): string {
  return "Counts of the bills Govbot found on each issue in the downloaded sessions. A yes and a no count the same.";
}

/** A letter as a level of involvement: dots out of 5 and a word. */
export const LEVELS: Record<Letter, { dots: number; word: string }> = {
  A: { dots: 5, word: "Very involved" },
  B: { dots: 4, word: "More involved" },
  C: { dots: 3, word: "Typical" },
  D: { dots: 2, word: "Less involved" },
  F: { dots: 1, word: "Least involved" },
};
export const DOTS = 5;
/** The overall number's name (it was "Politician Impact": nothing here measures impact). */
export const OVERALL = "Overall involvement";
/** No level: too few votes or bills. */
export const NO_LEVEL = "Too little to rate";
/** No level: no roll calls at all (the card says why). */
export const NO_RATING = "No rating";
/** Attendance display rule: a member who voted on at least `at` of the roll calls shows at
 *  least `floor`, since a lower level next to 97% reads as "bad" when it only means most of the
 *  chamber voted on even more. Display only: the letter and the ranking don't change. */
export const ATTENDANCE_RULE = { at: 0.95, floor: "C" as Letter, note: "most members voted on even more" };

/** The level shown for an area or the overall number; null for none. */
export function levelFor(letter: Letter | null, area?: Pick<Area, "key" | "value">): { dots: number; word: string; note?: string } | null {
  if (!letter) return null;
  const l = LEVELS[letter];
  const floor = LEVELS[ATTENDANCE_RULE.floor];
  if (area?.key === "attendance" && area.value !== null && area.value >= ATTENDANCE_RULE.at - 1e-9 && l.dots < floor.dots) {
    return { ...floor, note: `Shown as ${floor.word}: they voted on ${pct(area.value)} of roll calls, and ${ATTENDANCE_RULE.note}.` };
  }
  return l;
}

/** A row's text on the card: its counts, and the money linked to the issue beside them
 *  ("18 votes, 0 bills · $12k linked"). Without a number: why not. */
export function rowText(a: Pick<Area, "value" | "instead" | "counts" | "money">): string {
  // Exact counts show whether or not there is enough to rate: zero is an answer too.
  if (a.instead) return a.instead;
  if (a.value === null && !a.counts) return NO_LEVEL;
  return [a.counts, a.money].filter(Boolean).join(" · ");
}

/** The one line under a card: what involvement is and isn't. */
export function legendLine(chamber: string): string {
  return `Involvement compares how much they voted on and sponsored with other ${chamber} members. It says nothing about whether they voted well or got results.`;
}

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
/** An issue's name on a card: the preset's label ("LGBTQ", "Technology & AI"), else the
 *  words as a sentence start ("Renter protections"); the same as the issue chips. */
export function issueLabel(tag: string): string {
  return chipText(tag);
}

/** "1st", "2nd", "23rd", "280th" */
export function ordinal(n: number): string {
  const t = n % 100;
  const suffix = t >= 11 && t <= 13 ? "th" : ({ 1: "st", 2: "nd", 3: "rd" } as Record<number, string>)[n % 10] ?? "th";
  return `${n.toLocaleString("en-US")}${suffix}`;
}

/** Where a value places among a chamber's (ties share the better place): 1 is the top. */
export function place(value: number, values: number[]): { pos: number; of: number } {
  return { pos: 1 + values.filter((v) => v > value + 1e-9).length, of: values.length };
}

/** Bills found on each issue in the sessions read (govbot audit's coverage.read), summed over
 *  sessions. null for an issue when this govbot didn't say. */
export function issueTotals(audit: Pick<Audit, "coverage">, issues: string[]): Record<string, number | null> {
  const read = audit.coverage?.read;
  return Object.fromEntries(issues.map((i) => [i, read ? read.filter((r) => r.tag === i).reduce((n, r) => n + (r.on_issue ?? 0), 0) : null]));
}

/** An issue row's exact counts: "Involved in 5 of 7 bills: 5 votes, 2 sponsored", "None of 7
 *  bills", and the voting share over the roll calls they could vote on (their own vote records:
 *  cast / cast + missed), beside both numbers. `total`: bills found on the issue. */
export function involvement(c: { votes: number; missed: number; votedBills: number; led: number; joined: number; involved: number }, total: number | null): { counts: string; share?: string; total: number | null } {
  // More involved bills than the issue has: the total is wrong or partial, so don't print it.
  const t = total !== null && total >= c.involved ? total : null;
  const parts = [
    c.votes ? `${plural(c.votes, "vote")}${c.votedBills !== c.votes ? ` on ${plural(c.votedBills, "bill")}` : ""}` : "",
    c.led ? `${c.led} sponsored` : "",
    c.joined ? `${c.joined} co-sponsored` : "",
  ].filter(Boolean);
  const missed = c.missed ? `${plural(c.missed, "vote")} missed` : "";
  const detail = [...parts, missed].filter(Boolean).join(", ");
  if (t === 0) return { counts: "No bills found on this issue", total: t };
  const head = t === null ? (c.involved ? `Involved in ${plural(c.involved, "bill")}` : "None found") : c.involved ? `Involved in ${c.involved} of ${plural(t, "bill")} (both chambers)` : `None of ${plural(t, "bill")} (both chambers)`;
  const counts = c.involved ? `${head}: ${detail}` : `${head}${missed ? ` (${missed})` : ""}`;
  return { counts: t === null ? `${counts} (total on this issue not available)` : counts, share: c.votes + c.missed ? `Voted on ${pct(c.votes / (c.votes + c.missed))} of roll calls on this issue (${c.votes} of ${c.votes + c.missed})` : undefined, total: t };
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
/** A date as people say it: "Jun 25, 2026". */
export function longDate(d: string): string {
  const t = new Date(`${d.slice(0, 10)}T12:00:00Z`);
  return Number.isNaN(t.getTime()) ? d : t.toLocaleDateString("en-US", { month: "short", day: "numeric", year: "numeric", timeZone: "UTC" });
}

/** Why someone has no roll calls at all (govbot audit's attendance.reason), in plain words;
 *  "" when they have some. `place`: whose record ("Illinois", "Congress"). */
/** Their chamber has no roll calls in the data at all (govbot found none, and no latest one):
 *  a bills-only record, said once for the chamber rather than per member. */
export function billsOnly(p: Audited): boolean {
  const r = p.attendance?.reason;
  return !!r && (p.attendance?.roll_calls ?? 0) === 0 && r.code === "none_found" && !r.latest_roll_call;
}

/** The chamber-level sentence for a bills-only record. */
export function billsOnlyLine(place: string): string {
  return `${place}'s records in govbot have no roll-call votes yet, so there's no attendance rating. Issues are rated on the bills they sponsored only.`;
}

export function noRollCalls(p: Audited, place: string): string {
  const r = p.attendance?.reason;
  if (!r || (p.attendance?.roll_calls ?? 0) > 0 || billsOnly(p)) return "";
  const latest = r.latest_roll_call ? longDate(r.latest_roll_call) : "";
  // Inferred by govbot (the floor list is one name short, and this is the only member with no
  // rows), not read from a Speaker field: so it says what was seen, not that they're the Speaker.
  if (r.code === "speaker_not_listed") return `${place}'s floor votes list every member but one, and it's this seat; the Speaker's votes usually aren't listed.`;
  if (r.code === "joined_after_latest_votes" && r.started)
    return `Joined ${longDate(r.started)}, after the latest votes in the data${latest ? ` (${latest})` : ""}.`;
  return `No roll calls for them in the data on this computer${latest ? ` (the latest is from ${latest})` : ""}.`;
}

/** The U.S. House's non-voting members: the delegates (DC, American Samoa, Guam, the
 *  Northern Mariana Islands, the Virgin Islands) and Puerto Rico's Resident Commissioner. */
const DELEGATE_SEATS = new Set(["dc", "as", "gu", "mp", "vi", "pr"]);
export function isDelegate(p: Audited): boolean {
  return p.politician.office === "us_house" && DELEGATE_SEATS.has(p.politician.state);
}

export function attendance(p: Audited, place = ""): Area {
  if (isDelegate(p)) {
    const who = p.politician.state === "pr" ? "Puerto Rico's Resident Commissioner" : "Delegates";
    return {
      key: "attendance",
      label: "Attendance",
      letter: null,
      value: null,
      instead: "Can't vote on the floor",
      formula: `No attendance rating: ${who} can't vote on the House floor, so there are no floor roll calls to count. They can sponsor bills and vote in committee.`,
      evidence: [],
    };
  }
  if (billsOnly(p)) {
    return {
      key: "attendance",
      label: "Attendance",
      letter: null,
      value: null,
      billsOnly: true,
      formula: `No attendance rating: ${place}'s records in govbot have no roll-call votes yet.`,
      evidence: [],
    };
  }
  const why = noRollCalls(p, place);
  if (why) {
    return {
      key: "attendance",
      label: "Attendance",
      letter: null,
      value: null,
      why,
      formula: `${NO_RATING}: ${why} With no roll calls to count, there's nothing to rate them on, so ${OVERALL} and every issue are left unrated too.`,
      evidence: [],
      notes: [`From govbot audit on the roll calls in the data on this computer${p.attendance?.reason?.latest_roll_call ? `, the latest from ${longDate(p.attendance.reason.latest_roll_call)}` : ""}.`],
    };
  }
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
    return { ...base, letter: null, value: null, counts: `Voted on ${total - missedN} of ${plural(total, "roll call")}`, formula: `Not enough data: ${plural(total, "recorded vote")} ${scope}, fewer than ${RULES.min}.` };
  }
  const value = (total - missedN) / total;
  return {
    ...base,
    letter: letterFor(value),
    value,
    counts: `Voted on ${pct(value)} (${(total - missedN).toLocaleString("en-US")} of ${total.toLocaleString("en-US")} roll calls)`,
    formula: `Voted on ${(total - missedN).toLocaleString("en-US")} of ${plural(total, "roll call")} ${scope} (${pct(value)}). Listed below: the ${plural(missedN, "vote")} they missed.`,
  };
}

/** One issue: 60% voting on its roll calls, 40% writing its bills (sponsored 3 points,
 *  co-sponsored 2, counted up to 6). No roll calls on it, or fewer than RULES.min votes and
 *  bills together: not enough data for a letter. */
export function issueArea(p: Audited, issue: string, sponsorshipOnly = false, total: number | null = null): Area {
  const a = issueAreaScored(p, issue, sponsorshipOnly, total);
  // The drawer explains what the card shows: the counts, not the blended score behind the letter.
  const words = issue.replace(/-/g, " ");
  const votes = p.votes.filter((v) => onIssue(v.bill.tags, issue));
  const missed = votes.filter((v) => v.vote === "not_voting").length;
  const bills = p.sponsored.filter((s) => onIssue(s.bill.tags, issue));
  const led = bills.filter((s) => s.role === "primary").length;
  const of = a.tally?.total != null ? ` of ${a.tally.total.toLocaleString("en-US")} bills found on ${words} in the sessions read (both chambers, so the total includes bills that never got a vote in their chamber)` : " (the total of bills on this issue isn't available from this version of govbot)";
  const formula = `Roll calls on ${words}: ${plural(votes.length - missed, "vote")} cast, ${missed} missed. Bills: ${led} sponsored, ${bills.length - led} co-sponsored. Involved in ${a.tally?.involved ?? 0} bills${of}. Involved means they cast a vote on the bill or sponsored or co-sponsored it; a missed vote doesn't count. Listed below: each vote and bill counted.`;
  return { ...a, explain: formula };
}

function issueAreaScored(p: Audited, issue: string, sponsorshipOnly: boolean, total: number | null): Area {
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
  const wrote = `${plural(led, "bill")} sponsored and ${co(joined)} on ${words}: ${points > r.fullMarks ? `${points} points (counted up to ${r.fullMarks})` : `${points} of ${r.fullMarks} points`}`;
  const key = (b: { jurisdiction: string; session: string; identifier: string }) => `${b.jurisdiction}/${b.session}/${b.identifier}`;
  const castBills = new Set(votes.filter((v) => v.vote !== "not_voting").map((v) => key(v.bill)));
  const involvedBills = new Set([...castBills, ...bills.map((s) => key(s.bill))]);
  const tally = { votes: voted, missed, votedBills: castBills.size, led, joined, involved: involvedBills.size };
  const inv = involvement(tally, total);
  const base = { key: issue, label: issueLabel(issue), evidence, counts: inv.counts, share: inv.share, tally: { involved: tally.involved, votedBills: tally.votedBills, total: inv.total } };
  if (sponsorshipOnly) {
    // No roll calls in the chamber's data: the bills they wrote are all there is to go on.
    if (bills.length < RULES.min) {
      return { ...base, billsOnly: true, letter: null, value: null, formula: `Not enough data: sponsorship only (no roll-call votes in the data), and ${wrote}, from fewer than ${RULES.min} bills.` };
    }
    return { ...base, billsOnly: true, letter: letterFor(authoring), value: authoring, formula: `Sponsorship only (no roll-call votes in the data): ${wrote} (${pct(authoring)}).` };
  }
  if (votes.length === 0 && bills.length >= RULES.min) {
    // No votes to rate, but plenty of bills written: rated on the bills alone, and
    // marked so ("bills only"), as for a chamber with no roll calls.
    return {
      ...base,
      billsOnly: true,
      letter: letterFor(authoring),
      value: authoring,
      formula: `Bills only: no recorded votes on ${words} in the downloaded data, so it's rated on the ${plural(bills.length, "bill")} they sponsored or co-sponsored: ${wrote} (${pct(authoring)}).`,
    };
  }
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
    formula: `Voted on ${voted} of ${plural(votes.length, "recorded vote")} on ${words} (${pct(voting)}, counted for 60% of the issue's level); ${wrote} (${pct(authoring)}, 40%). Together ${pct(value)}.`,
  };
}

type Card = Grades[string];

/** One politician's numbers with the fixed-cutoff letters. Overall involvement needs rated
 *  attendance and at least one rated issue. */
function card(p: Audited, issues: string[], chamber: string, place = "", totals: Record<string, number | null> = {}): Card {
  const att = attendance(p, place);
  const areas = [att, ...issues.map((i) => issueArea(p, i, !!att.billsOnly, totals[i] ?? null))];
  // Issues rated on bills alone stay out of Overall involvement: it ranks against members
  // whose issues come from votes and bills, and a bills-only number isn't comparable.
  const graded = areas.slice(1).filter((a) => a.value !== null) as (Area & { value: number })[];
  const scored = graded.filter((a) => !a.billsOnly);
  const billsOnly = graded.length - scored.length;
  const leftOut = billsOnly ? ` ${billsOnly === 1 ? "One issue rated on bills alone is" : `${billsOnly} issues rated on bills alone are`} left out of it, since a bills-only number isn't comparable with one from votes and bills.` : "";
  const w = RULES.impact;
  let value: number | null = null;
  let formula: string;
  if (att.billsOnly) {
    formula = `Not enough data: ${OVERALL} needs an attendance rating, and their chamber has no roll-call votes in the data yet. Each issue is rated on sponsorship alone.`;
  } else if (att.why) {
    formula = `${NO_RATING}: ${att.why}`;
  } else if (att.value === null) {
    formula = `Not enough data: ${OVERALL} needs an attendance rating, and there isn't one.`;
  } else if (!scored.length) {
    formula = billsOnly
      ? `Not enough data: ${OVERALL} needs at least one of your issues rated on votes, and none is.${leftOut}`
      : `Not enough data: ${OVERALL} needs at least one of your issues rated, and none has enough votes and bills.`;
  } else {
    const avg = scored.reduce((s, a) => s + a.value, 0) / scored.length;
    value = w.attendance * att.value + w.issues * avg;
    formula = `40% attendance (${pct(att.value)}) and 60% the average of ${plural(scored.length, "rated issue")} (${pct(avg)}). Together ${pct(value)}.${leftOut}`;
  }
  if (att.why) {
    // No roll calls at all: nothing on the card gets a number or a letter.
    for (const a of areas) Object.assign(a, { letter: null, value: null });
    return { impact: null, value: null, formula, areas, why: att.why, basis: { kind: "fixed", peers: 0, chamber } };
  }
  return { impact: letterFor(value), value, formula, areas, ...(att.billsOnly ? { billsOnly: billsOnlyLine(place) } : {}), basis: { kind: "fixed", peers: 0, chamber } };
}

/** A chamber's numbers for ranking: per member, Overall involvement and each area's score
 *  (columns named by `keys`, "impact" first). Small enough to keep between launches. */
export type PeerTable = { members: number; keys: string[]; rows: (number | null)[][]; left_out?: string[]; names?: string[]; ids?: string[];
  /** Per member, per key: graded on bills alone (no votes on it). Such rows rank only among
   *  each other. Missing in tables kept from before. */
  bills?: boolean[][] };

/** The ranking numbers of every politician in `audit` (a chamber-wide look), worked out the
 *  same way as the person's own cards. */
export function peerTable(audit: Audit, issues: string[]): PeerTable {
  const keys = ["impact", "attendance", ...issues];
  const totals = issueTotals(audit, issues);
  const cards = audit.politicians.map((q) => card(q, issues, q.politician.office_label, "", totals));
  const rows = cards.map((c) => [c.value, ...c.areas.map((a) => a.value)]);
  const bills = cards.map((c) => [false, ...c.areas.map((a) => !!a.billsOnly)]);
  // Who has no Overall involvement (too few records), by name, for the drawer.
  const left_out = audit.politicians
    .filter((_, i) => rows[i].every((v) => v === null))
    .map((q) => {
      const r = (q.attendance?.roll_calls ?? 0) === 0 ? q.attendance?.reason : null;
      const why = isDelegate(q)
        ? "a delegate, who can't vote on the House floor"
        : !r
        ? "too few records"
        : r.code === "speaker_not_listed"
          ? "the one seat the floor votes don't list (usually the Speaker's)"
          : r.code === "joined_after_latest_votes" && r.started
            ? `joined ${longDate(r.started)}, after the latest votes`
            : "no roll calls found in the data";
      return `${q.politician.name}: ${why}`;
    });
  return { members: rows.length, keys, rows, bills, left_out, names: audit.politicians.map((q) => q.politician.name), ids: audit.politicians.map((q) => q.politician.id) };
}

/** Every politician's scorecard: attendance, each issue, and Overall involvement.
 *  `chambers` (office to a chamber-wide PeerTable): with RULES.peers.min or more members,
 *  letters go by rank among them; else the fixed cutoffs. A chamber not given ranks among the
 *  same office in `audit` itself, when there are enough. */
export function grade(audit: Audit, issues: string[], chambers: Record<string, PeerTable | undefined> = {}, stateName = audit.state.toUpperCase()): Grades {
  const out: Grades = {};
  const tables = new Map<string, PeerTable>();
  const totals = issueTotals(audit, issues);
  for (const p of audit.politicians) {
    const office = p.politician.office;
    const chamber = p.politician.office_label;
    const g = card(p, issues, chamber, placeOf(office, stateName), totals);
    out[p.politician.id] = g;
    let table = chambers[office] ?? tables.get(office);
    if (!table) {
      table = peerTable({ ...audit, politicians: audit.politicians.filter((q) => q.politician.office === office) }, issues);
      tables.set(office, table);
    }
    g.basis.peers = table.members;
    if (table.members < RULES.peers.min) continue;
    // A key's numbers: bills-only rows rank only among each other, the rest among the rest.
    const inGroup = (i: number, k: number, billsOnly: boolean) => !table!.bills || table!.bills[i]?.[k] === billsOnly;
    const column = (key: string, billsOnly = false) => {
      const k = table!.keys.indexOf(key);
      return k < 0 ? [] : table!.rows.flatMap((r, i) => (r[k] !== null && inGroup(i, k, billsOnly) ? [r[k]] : []));
    };
    g.basis = { kind: "peers", peers: table.members, graded: table.rows.filter((r) => r.some((v) => v !== null)).length, chamber, leftOut: table.left_out ?? [] };
    g.impact = peerLetter(g.value, column("impact"));
    for (const a of g.areas) {
      const only = !!a.billsOnly && a.value !== null && a.key !== "attendance";
      const col = column(a.key, only);
      if (only && (!table.bills || col.length < RULES.peers.min)) continue;
      a.letter = peerLetter(a.value, col);
      if (a.value !== null && col.length) {
        a.rank = place(a.value, col);
        if (only) a.rank.billsOnly = true;
        // Everyone ranked on this number, best first, for the drawer (tables kept from before
        // names were kept have none: the list appears after the next ranking).
        const k = table.keys.indexOf(a.key);
        if (table.names && k >= 0) {
          a.rank.list = table.rows
            .map((r, i) => ({ name: table!.names![i], value: inGroup(i, k, only) ? r[k] : null, self: table!.ids?.[i] === p.politician.id }))
            .filter((m): m is { name: string; value: number; self: boolean } => m.value !== null)
            .sort((x, y) => y.value - x.value || x.name.localeCompare(y.name));
        }
      }
    }
  }
  return out;
}

/** Who the letters rank against: "all 59 State Senate members", or, when some have too few
 *  records for an Overall involvement, "the 75 of 118 State House members with enough records". */
export function rankedAmong(b: Grades[string]["basis"]): string {
  if (b.kind !== "peers" || b.graded >= b.peers) return `all ${b.peers} ${b.chamber} members`;
  return `the ${b.graded} of ${b.peers} ${b.chamber} members with enough records`;
}

/** The drawer's line on how the levels were given. */
export function basisLine(g: Grades[string]): string {
  const b = g.basis;
  return b.kind === "peers"
    ? `${RANK_LINE.replace("all members", rankedAmong(b))} Each number is ranked against theirs, worked out the same way.`
    : `${CUTOFFS_LINE} Fixed cutoffs, because ${b.peers <= 1 ? "no other" : `only ${b.peers}`} ${b.chamber} ${b.peers <= 1 ? "member is" : "members are"} here to rank against (ranking needs ${RULES.peers.min}).`;
}

/** The drawer's account of who the levels compare against (after Overall involvement). */
function rankedSection(g: Grades[string]): SourceSection[] {
  const b = g.basis;
  if (b.kind !== "peers") return [];
  return [
    {
      id: "ranked",
      heading: "Compared with",
      value: `${b.graded} of ${b.peers}`,
      formula: `Every ${b.chamber} member's numbers, from govbot audit --chamber on the data on this computer, worked out the same way as this card. Members with nothing rated (too few roll calls, votes or bills) are left out.`,
      evidence: b.leftOut.map((who) => ({ text: `Left out: ${who}` })),
      notes: b.leftOut.length ? [`${b.leftOut.length} of ${b.peers} left out.`] : [],
    },
  ];
}

/** Whose record an office's votes are in, in words: an alderperson's is the Chicago City
 *  Council's (never the state's), Congress for U.S. seats, else the state. */
export function placeOf(office: string, stateName: string): string {
  return office === "alderperson" ? "Chicago City Council" : office.startsWith("us_") ? "Congress" : stateName;
}

/** The drawer's sections for one politician: Overall involvement first, then each area. */

/** One ranked row's place: what's ranked, among whom, and everyone's number. */
function placeSection(g: Grades[string], a: Area): SourceSection {
  const r = a.rank!;
  const what = a.key === "attendance" ? "attendance (share of roll calls voted on)" : `${a.label} score`;
  const n = (v: number) => (a.key === "attendance" ? pct(v) : pct(v));
  let pos = 0;
  let prev: number | null = null;
  const evidence = (r.list ?? []).map((m, i) => {
    if (prev === null || m.value < prev - 1e-9) pos = i + 1;
    prev = m.value;
    return { text: `${ordinal(pos)}. ${m.name}: ${n(m.value)}${m.self ? " (this card)" : ""}` };
  });
  const among = r.billsOnly
    ? `among the ${r.of} ${g.basis.chamber} members also rated on ${a.label} by bills alone (no recorded votes on it), since a bills-only number isn't comparable with one from votes and bills`
    : `among the ${r.of} ${g.basis.chamber} members with this number${a.key === "attendance" ? "" : " from votes and bills (members rated on bills alone rank separately)"}`;
  return {
    id: `place:${a.key}`,
    heading: r.billsOnly ? `${a.label}: place among bills-only members` : `${a.label}: place in the ${g.basis.chamber}`,
    value: `${ordinal(r.pos)} of ${r.of}${r.billsOnly ? " on bills only" : ""}`,
    formula: `Ranked by ${what}, highest first, ${among} (ties share the better place). The same chamber ranking the level uses: govbot audit --chamber on the data on this computer, each member's number worked out the same way as this card.`,
    evidence,
    notes: [
      ...(a.value !== null ? [`This card: ${pct(a.value)}, ${ordinal(r.pos)} of ${r.of}${r.billsOnly ? " on bills only" : ""}.`] : []),
      r.list ? "Members without this number are left out; see Compared with." : "The list of members appears after the next ranking (this ranking was kept from before Govbot kept their names).",
    ],
  };
}

/** `act`: what an area's section offers to do about it (issue rows: improve their tagging). */
export function sections(g: Grades[string], act?: (a: Area) => SourceSection["action"]): SourceSection[] {
  return [
    { id: "impact", heading: "How these counts work", value: null, formula: COUNT_RULE, evidence: [], notes: [COUNT_NOTE] },
    ...g.areas.map((a) => {
      return {
        id: `area:${a.key}`,
        heading: a.label,
        value: a.tally ? (a.tally.total === null ? `${a.tally.involved}` : `${a.tally.involved} of ${a.tally.total}`) : a.value === null ? null : pct(a.value),
        formula: a.explain ?? a.formula,
        evidence: a.evidence,
        notes: a.notes,
        empty: a.empty,
        action: act?.(a),
      };
    }),
  ];
}

/** "Very involved <first>, More involved 70%, ..., Least involved below." */
const bands = (cutoffs: readonly (readonly [Letter, number])[], first: (m: number) => string) =>
  `${cutoffs.map(([l, m], i) => `${LEVELS[l].word} ${i ? pct(m) : first(m)}`).join(", ")}, ${LEVELS.F.word} below.`;
export const CUTOFFS_LINE = `Levels by fixed cutoffs: ${bands(RULES.cutoffs, (m) => `from ${pct(m)}`)}`;
export const RANK_LINE = `Levels by rank among all members: ${bands(RULES.peers.cutoffs, (m) => `when at or above ${pct(m)} of the others`)}`;
export const MIN_LINE = `No level under ${RULES.min} votes or bills.`;
