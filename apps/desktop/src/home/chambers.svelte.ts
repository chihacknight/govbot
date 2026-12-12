// The chamber-wide rankings the scorecard uses: one `govbot audit --chamber` per chamber of
// the person's politicians, run one after another in the background (each reads every
// downloaded bill; Congress reads every roll call), so Home shows the cards first and the
// letters fill in. Only each member's numbers are kept (PeerTable), saved between launches
// per data stamp (the state, chamber, issues and what the person's own look scanned).

import { invoke } from "@tauri-apps/api/core";
import { readAudit, type Audit } from "../politicians/audit.ts";
import { CHAMBER_OF, RANKS_KEY, readRanks, stampOf, withRank } from "./chambers.ts";
import { peerTable, type PeerTable } from "./scorecard.ts";

export const ranking = $state({ chambers: {} as Record<string, PeerTable | undefined>, pending: [] as string[], failed: {} as Record<string, string> });

const done = new Map<string, PeerTable>(readRanks(localStorage.getItem(RANKS_KEY)));
let queue: { key: string; office: string; state: string; chamber: string; tags: string[] }[] = [];
let running = false;

/** Rank the person's politicians against their whole chambers: starts what isn't known yet
 *  for this data, and shows what is. */
export function rankAgainstChambers(audit: Audit, issues: string[]) {
  const offices = [...new Set(audit.politicians.map((p) => p.politician.office))].filter((o) => CHAMBER_OF[o]);
  const shown: Record<string, PeerTable | undefined> = {};
  for (const office of offices) {
    const key = stampOf(audit, office, issues);
    const have = done.get(key);
    if (have) shown[office] = have;
    else if (!queue.some((q) => q.key === key)) queue.push({ key, office, state: audit.state, chamber: CHAMBER_OF[office], tags: [...issues] });
  }
  ranking.chambers = shown;
  ranking.pending = queue.map((q) => q.office);
  void run();
}

async function run() {
  if (running) return;
  running = true;
  try {
    while (queue.length) {
      const job = queue[0];
      try {
        const t = peerTable(readAudit(await invoke<string>("my_chamber_audit", { state: job.state, chamber: job.chamber, tags: job.tags })), job.tags);
        done.set(job.key, t);
        localStorage.setItem(RANKS_KEY, JSON.stringify(withRank(readRanks(localStorage.getItem(RANKS_KEY)), job.key, t)));
        ranking.chambers = { ...ranking.chambers, [job.office]: t };
      } catch (e) {
        ranking.failed = { ...ranking.failed, [job.office]: String(e) };
      }
      queue.shift();
      ranking.pending = queue.map((q) => q.office);
    }
  } finally {
    running = false;
  }
}
