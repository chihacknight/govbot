// The chamber-wide rankings the scorecard uses: one `govbot audit --chamber` per chamber of
// the person's politicians, run one after another in the background (each reads every
// downloaded bill; Congress reads every roll call), so Home shows the cards first and the
// letters fill in. Only each member's numbers are kept (PeerTable), saved between launches
// per data stamp (stampOf: the state, chamber, issues, what the person's own look scanned and
// the roll calls their politicians sat). Only the current stamp's results are ever shown.
// The app keeps each ranking too, per stamp of everything it read (audit_cache.rs), shared by the
// window and the web view: a ranking this browser hasn't seen is asked for there first
// (`keptOnly`), and only one the app doesn't have for the data as it is now is counted.

import { invoke } from "../transport.ts";
import { readAudit, type Audit } from "../politicians/audit.ts";
import { MINE_KEY, readMine } from "../politicians/mine.ts";
import { CHAMBER_OF, RANKS_KEY, readRanks, scoringSince, stampOf, taggedPlace, withRank } from "./chambers.ts";
import { peerTable, type PeerTable } from "./scorecard.ts";
import { allJobs, currentJourney, onRetry } from "../jobs.svelte.ts";

// Retry from the journey panel or the header list: rank again for the look on screen.
let last: { audit: Audit; issues: string[] } | null = null;
onRetry("chamber:", () => {
  if (last) {
    ranking.failed = {};
    rankAgainstChambers(last.audit, last.issues);
  }
});

/** office -> the current ranking, whether it's still running, and why it failed. `checking`: the
 *  kept rankings are being looked up (the progress list waits for that); `look`: the
 *  `generated_at` of the look last asked to be ranked. */
export const ranking = $state({ chambers: {} as Record<string, PeerTable | undefined>, pending: [] as string[], failed: {} as Record<string, string>, offices: [] as string[], checking: false, look: "" });

const done = new Map<string, PeerTable>(readRanks(localStorage.getItem(RANKS_KEY)));
type Job = { key: string; office: string; state: string; chamber: string; tags: string[] };
let queue: Job[] = [];
let runningJob: Job | null = null;
/** office -> the stamp now on screen; a result for any other stamp is dropped. */
let current: Record<string, string> = {};

function showPending() {
  ranking.pending = [...(runningJob && current[runningJob.office] === runningJob.key ? [runningJob.office] : []), ...queue.map((q) => q.office)];
}

/** Rank the person's politicians against their whole chambers: starts what isn't known yet
 *  for this data, shows what is, and stops work for an older setup or older data. */
export async function rankAgainstChambers(audit: Audit, issues: string[]) {
  last = { audit, issues };
  const mine = ++asked;
  ranking.look = audit.generated_at;
  ranking.checking = true;
  // The definitions as they are in govbot.yml now (a topic Claude tuned changes its fingerprint,
  // which the built-in presets' one can't see); the ranking is kept per these.
  let prints = "";
  try {
    prints = await invoke<string>("my_definitions", { tags: issues });
  } catch {
    // Without them the key still has the presets' fingerprint and the bill counts.
  }
  if (mine !== asked) return; // a newer look asked while this waited
  const presets = `${readMine(localStorage.getItem(MINE_KEY))?.presets ?? ""}|${prints}`;
  const offices = [...new Set(audit.politicians.map((p) => p.politician.office))].filter((o) => CHAMBER_OF[o]);
  // What the app kept for the chambers this browser has no ranking of (another browser, or the
  // window, may have counted them): at once, and nothing runs.
  await Promise.all(
    offices
      .filter((o) => !done.has(stampOf(audit, o, issues, presets)))
      .map(async (o) => {
        try {
          const text = await invoke<string>("my_chamber_audit", { state: audit.state, chamber: CHAMBER_OF[o], tags: [...issues], journeyId: null, keptOnly: true });
          if (text && mine === asked) remember(stampOf(audit, o, issues, presets), peerTable(readAudit(text), issues));
        } catch {
          // Not kept, or not readable: it is counted.
        }
      }),
  );
  if (mine !== asked) return;
  ranking.checking = false;
  startRanking(audit, issues, presets);
}
let asked = 0;

function remember(stamp: string, t: PeerTable) {
  done.set(stamp, t);
  try {
    localStorage.setItem(RANKS_KEY, JSON.stringify(withRank(readRanks(localStorage.getItem(RANKS_KEY)), stamp, t)));
  } catch {
    // Too big to keep in this browser: the app still has it.
  }
}

function startRanking(audit: Audit, issues: string[], presets: string) {
  const offices = [...new Set(audit.politicians.map((p) => p.politician.office))].filter((o) => CHAMBER_OF[o]);
  ranking.offices = offices;
  current = Object.fromEntries(offices.map((o) => [o, stampOf(audit, o, issues, presets)]));
  const keys = new Set(Object.values(current));
  queue = queue.filter((q) => keys.has(q.key));
  if (runningJob && !keys.has(runningJob.key)) void invoke("my_chamber_cancel").catch(() => {});
  const shown: Record<string, PeerTable | undefined> = {};
  for (const office of offices) {
    const key = current[office];
    const have = done.get(key);
    if (have) shown[office] = have;
    else if (runningJob?.key !== key && !queue.some((q) => q.key === key)) queue.push({ key, office, state: audit.state, chamber: CHAMBER_OF[office], tags: [...issues] });
  }
  ranking.chambers = shown;
  ranking.failed = {};
  showPending();
  void run();
}

/** Forget me: stop ranking and drop every saved ranking. */
export function forgetRanks() {
  asked++;
  queue = [];
  current = {};
  done.clear();
  localStorage.removeItem(RANKS_KEY);
  if (runningJob) void invoke("my_chamber_cancel").catch(() => {});
  last = null;
  ranking.chambers = {};
  ranking.failed = {};
  ranking.pending = [];
  ranking.offices = [];
  ranking.checking = false;
  ranking.look = "";
}

async function run() {
  if (runningJob) return;
  while (queue.length) {
    const job = (runningJob = queue.shift()!);
    showPending();
    const place = taggedPlace(job.chamber, job.state);
    // Not while that place's bills are being scored: the tag files are half old, half new.
    // Scoring takes minutes and the ranking itself takes longer, so looking every 2 s costs
    // nothing and loses nothing.
    while (scoringSince(allJobs(), place, Date.now()) && current[job.office] === job.key) await new Promise((r) => setTimeout(r, 2000));
    if (current[job.office] !== job.key) {
      // The look changed while it waited: this ranking is for data no one is looking at.
      runningJob = null;
      showPending();
      continue;
    }
    const began = Date.now();
    try {
      const t = peerTable(readAudit(await invoke<string>("my_chamber_audit", { state: job.state, chamber: job.chamber, tags: job.tags, journeyId: currentJourney() || null })), job.tags);
      if (scoringSince(allJobs(), place, began)) {
        // Scoring ran while it read: throw this away and rank again on the finished files.
        if (current[job.office] === job.key) queue.push(job);
        runningJob = null;
        continue;
      }
      remember(job.key, t);
      if (current[job.office] === job.key) ranking.chambers = { ...ranking.chambers, [job.office]: t };
    } catch (e) {
      const why = e instanceof Error ? e.message : String(e);
      if (why !== "stopped" && why !== "cancelled" && current[job.office] === job.key) ranking.failed = { ...ranking.failed, [job.office]: why };
    }
    runningJob = null;
    showPending();
  }
}
