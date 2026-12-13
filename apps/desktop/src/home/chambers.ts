// Pure helpers for the chamber-wide ranking (chambers.svelte.ts runs it).

import type { Audit } from "../politicians/audit.ts";
import type { PeerTable } from "./scorecard.ts";

/** office -> the chamber flag of `govbot audit --chamber` (the U.S. ones are the whole
 *  national chamber). */
export const CHAMBER_OF: Record<string, string> = { state_house: "lower", state_senate: "upper", us_house: "us_house", us_senate: "us_senate" };

/** What a ranking is for: this data and these issues, as defined now (`presets`: the definitions'
 *  fingerprint, so re-scoring after a definition change never reuses an older ranking). */
export function stampOf(audit: Audit, office: string, issues: string[], presets = ""): string {
  const c = audit.coverage;
  // New roll calls don't change the bill counts, but they do change the roll calls the
  // person's own politicians in this chamber sat (and their votes): so those are in it too.
  const own = audit.politicians
    .filter((p) => p.politician.office === office)
    .map((p) => [p.politician.id, p.attendance?.roll_calls ?? null, p.votes.length, p.sponsored.length]);
  return JSON.stringify([audit.state, office, [...issues].sort(), presets, c.sessions, c.bills_scanned, c.bills_tagged, own]);
}

export const RANKS_KEY = "govbot-chamber-ranks";
const KEEP = 12;

/** The saved rankings (stamp to table), newest last; anything unreadable counts as none. */
export function readRanks(text: string | null): [string, PeerTable][] {
  try {
    const v = JSON.parse(text ?? "[]");
    return Array.isArray(v) ? v.filter((e) => Array.isArray(e) && typeof e[0] === "string" && Array.isArray(e[1]?.rows)) : [];
  } catch {
    return [];
  }
}

/** The saved rankings with one more, the oldest dropped past KEEP. */
export function withRank(saved: [string, PeerTable][], stamp: string, table: PeerTable): [string, PeerTable][] {
  return [...saved.filter(([s]) => s !== stamp), [stamp, table] as [string, PeerTable]].slice(-KEEP);
}

/** The place whose scored bills a chamber ranking reads: Congress for the U.S. chambers, else the state. */
export const taggedPlace = (chamber: string, state: string): string => (chamber.startsWith("us_") ? "usa" : state);

/** Was that place's bills being scored at any moment since `since` (ms)? A chamber ranking that
 *  read the tag files meanwhile saw some issues re-scored and others not: its numbers are half
 *  old, half new, and must not be kept. `jobs`: `{ key, state, ended }` as the job list gives. */
export function scoringSince(jobs: { key: string; state: string; ended: number | null }[], place: string, since: number): boolean {
  return jobs.some((j) => j.key.startsWith(`tag:${place}|`) && (j.state === "running" || (j.ended ?? Infinity) >= since));
}
