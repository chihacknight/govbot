// The chamber-wide looks the scorecard ranks against: one `govbot audit --chamber` per chamber
// of the person's politicians, run one after another in the background (each reads every
// downloaded bill, about a minute on Illinois), so Home shows the cards first and the letters
// fill in. Kept in memory per data stamp (the state, chamber, issues and what the person's
// own look scanned), trimmed to what ranking needs.

import { invoke } from "@tauri-apps/api/core";
import { readAudit, type Audit } from "../politicians/audit.ts";
import { CHAMBER_OF, slim, stampOf } from "./chambers.ts";

export const ranking = $state({ chambers: {} as Record<string, Audit | undefined>, pending: [] as string[], failed: {} as Record<string, string> });

const done = new Map<string, Audit>();
let queue: { key: string; office: string; state: string; chamber: string; tags: string[] }[] = [];
let running = false;

/** Rank the person's politicians against their whole chambers: starts what isn't known yet
 *  for this data, and shows what is. */
export function rankAgainstChambers(audit: Audit, issues: string[]) {
  const offices = [...new Set(audit.politicians.map((p) => p.politician.office))].filter((o) => CHAMBER_OF[o]);
  const shown: Record<string, Audit | undefined> = {};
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
        const a = slim(readAudit(await invoke<string>("my_chamber_audit", { state: job.state, chamber: job.chamber, tags: job.tags })));
        done.set(job.key, a);
        ranking.chambers = { ...ranking.chambers, [job.office]: a };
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
