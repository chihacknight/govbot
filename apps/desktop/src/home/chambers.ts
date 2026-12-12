// Pure helpers for the chamber-wide ranking (chambers.svelte.ts runs it).

import type { Audit, Audited } from "../politicians/audit.ts";

/** office -> the chamber flag of `govbot audit --chamber`. */
export const CHAMBER_OF: Record<string, string> = { state_house: "lower", state_senate: "upper", us_house: "us_house", us_senate: "us_senate" };

/** What a ranking cache entry is for: this data and these issues. */
export function stampOf(audit: Audit, office: string, issues: string[]): string {
  const c = audit.coverage;
  return JSON.stringify([audit.state, office, [...issues].sort(), c.sessions, c.bills_scanned, c.bills_tagged]);
}

/** Only what ranking reads: each vote's answer and issues, each bill's role and issues, and
 *  the attendance counts. A chamber's full look can be tens of megabytes. */
export function slim(a: Audit): Audit {
  const tagsOnly = <T extends { bill: { tags?: { tag: string; score: number }[] } }>(x: T) => ({ ...x, bill: { ...x.bill, title: "", tags: x.bill.tags } });
  return {
    ...a,
    feed: [],
    politicians: a.politicians.map(
      (p): Audited => ({
        ...p,
        votes: p.votes.map((v) => ({ ...tagsOnly(v), motion: "", counts: undefined })),
        sponsored: p.sponsored.map(tagsOnly),
        attendance: p.attendance && { ...p.attendance, missed_votes: [] },
        unmatched: [],
        notes: [],
      }),
    ),
  };
}

