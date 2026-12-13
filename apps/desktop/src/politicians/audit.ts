// `govbot audit`'s answer (schemas/govbot.audit.schema.json) and the few things the dashboard
// works out from it. Pure, so `npm test` covers it against the IL fixture.

import type { BillRef } from "../explorer/explorer.ts";

export type BillRefOut = {
  jurisdiction: string;
  session: string;
  identifier: string;
  title: string;
  deep_link: string;
  tags?: { tag: string; score: number }[];
  latest_action?: string | null;
  latest_action_date?: string | null;
};
export type Citation = { repo: string; commit?: string; path: string; source_url?: string };
export type Match = { confidence: "exact" | "high" | "medium"; method: string; as_written?: string };
export type Politician = {
  id: string;
  name: string;
  party: string;
  office: "state_house" | "state_senate" | "us_house" | "us_senate" | string;
  office_label: string;
  chamber: string;
  district: string | null;
  state: string;
  bioguide?: string | null;
  photo_url?: string | null;
};
export type Sponsorship = { bill: BillRefOut; role: "primary" | "cosponsor"; date?: string | null; match: Match; citation: Citation };
export type VoteValue = "yes" | "no" | "not_voting" | "other";
export type Vote = {
  bill: BillRefOut;
  vote: VoteValue;
  label: string;
  date: string;
  motion: string;
  chamber: string;
  outcome: string;
  counts?: { yes: number; no: number; not_voting: number; other: number };
  match: Match;
  citation: Citation;
};
export type Audited = {
  politician: Politician;
  sponsored: Sponsorship[];
  votes: Vote[];
  missed: { roll_calls: number; not_voting: number; share: number | null };
  /** Every roll call in the sessions read, whatever the issues (newer govbot): attendance. */
  attendance?: {
    roll_calls: number;
    not_voting: number;
    share: number | null;
    sessions?: string[];
    missed_votes?: { bill: BillRefOut; date: string; motion: string; citation: Citation }[];
    /** Why there are no roll calls (null when there are some). */
    reason?: { code: "speaker_not_listed" | "joined_after_latest_votes" | "none_found" | string; started?: string; latest_roll_call?: string } | null;
  };
  by_tag: Record<string, { sponsored: number; cosponsored: number; yes: number; no: number; not_voting: number }>;
  unmatched?: { as_written: string; reason: string }[];
  notes: string[];
};
export type FeedItem = {
  date: string;
  kind: "introduced" | "sponsored" | "voted" | "passed" | "signed";
  politician_id: string;
  text: string;
  bill: BillRefOut;
  vote?: VoteValue;
  citation: Citation;
  /** How the person was matched to the record (#421 puts it on every item). */
  match?: Match;
};
export type Audit = {
  schema: 1;
  generated_at: string;
  state: string;
  tags: string[];
  since: string | null;
  politicians: Audited[];
  feed: FeedItem[];
  coverage: {
    sessions: string[];
    bills_scanned: number;
    bills_tagged: number;
    tagged_fraction: number | null;
    notes: string[];
    unscored?: { tag: string; session: string }[];
    /** Each tag file the counts came from (newer govbot), for the coverage line's (sources). */
    read?: { session: string; tag: string; file: string; scored: number; bills: number; on_issue: number }[];
  };
};

/** The answer, checked enough that the screen can trust its shape. */
export function readAudit(text: string): Audit {
  const v = JSON.parse(text);
  if (v?.schema !== 1 || !Array.isArray(v.politicians) || !Array.isArray(v.feed) || !v.coverage) {
    throw new Error("govbot audit gave an answer this version of Govbot can't read");
  }
  // An entry repeated word for word would show twice and, worse, break the page's keyed
  // lists, so exact repeats are dropped (seen from `govbot audit` on Congress roll calls).
  const once = <T>(xs: T[]): T[] => {
    const seen = new Set<string>();
    return xs.filter((x) => {
      const k = JSON.stringify(x);
      return seen.has(k) ? false : (seen.add(k), true);
    });
  };
  for (const p of v.politicians) {
    if (Array.isArray(p?.votes)) p.votes = once(p.votes);
    if (Array.isArray(p?.sponsored)) p.sponsored = once(p.sponsored);
  }
  v.feed = once(v.feed);
  return v as Audit;
}

/** What the bill panel needs to open a bill from the audit. */
export function billRef(b: BillRefOut): BillRef {
  return {
    state: b.jurisdiction,
    session: b.session,
    bill: b.identifier,
    id: b.identifier,
    latest_action: b.latest_action_date ?? undefined,
    latest_action_desc: b.latest_action ?? undefined,
  };
}

/** Card order: state house, state senate, U.S. House, then the senators. */
const OFFICE_ORDER = ["state_house", "state_senate", "us_house", "us_senate"];
export function byOffice(a: Audited, b: Audited): number {
  const i = (x: Audited) => {
    const k = OFFICE_ORDER.indexOf(x.politician.office);
    return k === -1 ? OFFICE_ORDER.length : k;
  };
  return i(a) - i(b) || a.politician.name.localeCompare(b.politician.name);
}

/** "Didn't vote in 1 of 2 recorded votes (50%)", or what to say when there were none. */
export function missedLine(m: Audited["missed"]): string {
  if (!m.roll_calls) return "No recorded votes on your issues yet";
  const calls = `${m.roll_calls} recorded ${m.roll_calls === 1 ? "vote" : "votes"}`;
  if (!m.not_voting) return m.roll_calls === 1 ? "Voted in the one recorded vote on your issues" : `Voted in all ${calls} on your issues`;
  const pct = Math.round((m.not_voting / m.roll_calls) * 100);
  return `Didn't vote in ${m.not_voting} of ${calls} (${pct}%)`;
}

/** Where a feed item comes from, in words ("Illinois vote record"); the file is in the bill panel. */
export function sourceLine(f: Pick<FeedItem, "citation" | "bill">, placeName: string): string {
  return `Source: ${placeName} ${/vote_event/.test(f.citation.path) ? "vote record" : "bill record"}`;
}

/** The plain words for a match that isn't certain; "" when it is. */
export function matchNote(m: Match, name = ""): string {
  if (m.confidence === "exact") return "";
  // Written exactly as the person's own name: nothing to flag.
  if (m.confidence === "high" && m.as_written && m.as_written.trim().toLowerCase() === name.trim().toLowerCase()) return "";
  const how = m.as_written ? ` (written "${m.as_written}")` : "";
  return m.confidence === "high" ? `Name matched${how}` : `Likely match${how}, check the record`;
}

/** Initials for the card's badge: "Margaret Croke" -> "MC". */
export function initials(name: string): string {
  const w = name.split(/\s+/).filter((x) => /\p{L}/u.test(x[0] ?? ""));
  return ((w[0]?.[0] ?? "") + (w.length > 1 ? w[w.length - 1][0] : "")).toUpperCase();
}

/** The feed's verb for each kind, as a short label. */
export const FEED_LABEL: Record<FeedItem["kind"], string> = {
  introduced: "Introduced",
  sponsored: "Sponsored",
  voted: "Voted",
  passed: "Passed",
  signed: "Signed",
};

/** The coverage line: how much of the downloaded data the issues could be checked against. */
/** A share as people say it: "under 1%", "62%". */
function coverageShare(f: number): string {
  const pct = f * 100;
  return pct > 0 && pct < 1 ? "under 1%" : `${Math.round(pct)}%`;
}
export function coverageLine(c: Audit["coverage"]): string {
  const frac = c.tagged_fraction === null ? "" : `, ${coverageShare(c.tagged_fraction)} of them scored for your issues so far`;
  return `${c.bills_tagged.toLocaleString("en-US")} bills on your issues, out of ${c.bills_scanned.toLocaleString("en-US")} checked${frac}.`;
}

/** A question for Claude about one politician on the person's issues. */
export function askClaude(p: Politician, tags: string[]): string {
  const issues = tags.map((t) => t.replace(/-/g, " ")).join(", ");
  return `Use Govbot: audit ${p.name} (${p.office_label}${p.district ? `, district ${p.district}` : ""}, ${p.state.toUpperCase()}) on ${issues}. Cite every bill and roll call.`;
}

/** The seats a person should see: state house, state senate, U.S. House, two senators. */
const SEATS: { office: string; label: string; count: number }[] = [
  { office: "state_house", label: "State House", count: 1 },
  { office: "state_senate", label: "State Senate", count: 1 },
  { office: "us_house", label: "U.S. House", count: 1 },
  { office: "us_senate", label: "U.S. Senate", count: 2 },
];

/** Which of the person's seats were given at setup (a state with one chamber, or none, leaves
 *  some out). Left out means "given". */
export type Given = { state_house?: boolean; state_senate?: boolean; us_house?: boolean };
/** Places in Congress's list with no U.S. Senators. */
const NO_SENATORS = new Set(["dc", "pr", "gu", "vi", "as", "mp"]);

/** What the dashboard can't show, each in one plain sentence: seats nobody was found for,
 *  no roll calls at all, and no bills on the person's issues (never scored, or none matched).
 *  Empty when nothing is missing. */
export function gaps(a: Audit, stateName: string, given: Given = {}): string[] {
  const out: string[] = [];
  const none: Record<string, string> = {
    state_house: `${stateName} has no State House, so there's no State House card.`,
    state_senate: `${stateName} has no State Senate, so there's no State Senate card.`,
    us_house: `No U.S. House district was given for ${stateName}, so there's no U.S. House card.`,
    us_senate: `${stateName} has no U.S. Senators, so there are no U.S. Senate cards.`,
  };
  for (const s of SEATS) {
    const n = a.politicians.filter((p) => p.politician.office === s.office).length;
    if (given[s.office as keyof Given] === false || (s.office === "us_senate" && NO_SENATORS.has(a.state))) {
      // A seat the place doesn't have: said plainly, once, unless someone holds it anyway.
      if (n === 0) out.push(none[s.office]);
    } else if (n < s.count) {
      out.push(
        s.office.startsWith("us_")
          ? `No one was found for your ${s.label} seat in Congress's list of members, so that card is missing.`
          : `No one was found for your ${s.label} seat in ${stateName}'s list of legislators, so that card is missing.`,
      );
    }
  }
  if (a.coverage.bills_tagged === 0) {
    out.push(
      a.coverage.tagged_fraction === null || a.coverage.tagged_fraction === 0
        ? "None of the downloaded bills has been checked against your issues yet, so there's nothing to show on them."
        : a.coverage.tagged_fraction < 1
          ? `None of the bills checked so far matched your issues (${coverageShare(a.coverage.tagged_fraction)} of the downloaded bills have been checked).`
          : `None of the ${a.coverage.bills_scanned.toLocaleString("en-US")} downloaded bills matched your issues.`,
    );
  } else if (a.politicians.length && a.politicians.every((p) => p.missed.roll_calls === 0 && p.votes.length === 0)) {
    out.push(`The downloaded data has no recorded votes on your issues, so the cards show only what was sponsored.`);
  }
  return out;
}

/** A card's sponsored bills: the ones they led first, then the newest. */
export function sponsoredFirst(list: Sponsorship[]): Sponsorship[] {
  return [...list].sort((a, b) => Number(b.role === "primary") - Number(a.role === "primary") || (b.date ?? "").localeCompare(a.date ?? ""));
}

/** A date the audit gives (a day, or a full timestamp for Congress roll calls) as the day only. */
export function day(when: string | null | undefined): string {
  return /^\d{4}-\d{2}-\d{2}/.exec(when ?? "")?.[0] ?? (when ?? "");
}
