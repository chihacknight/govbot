// Settings > You: where the person lives (districts, never an address) and the issues they care
// about. The two core settings every screen listens to: For You's scorecards, the Explorer's
// first place, and the sandboxed dashboards' `govbot.settings()` (and its `settings` event, sent
// when either changes). This module is the one copy in memory; localStorage `govbot-my-politicians`
// keeps it between visits (the key For You has always used, so an existing setup carries over).
//
// Settings edits a draft and hands it to `applySetup`; For You's setup (MyPoliticians.svelte,
// always mounted) registers the handler that gets the data and scores the bills for it, and
// publishes its progress here so the first-run wizard can show the same steps.
import { MINE_KEY, readMine, type Mine } from "../politicians/mine.ts";
import type { StepDef } from "../home/journey.ts";

/** A Chicago address typed before the ward map was here: its point, in memory only, so the ward
 *  can be found once the Chicago data is downloaded (never saved). */
export type PendingWard = { lower: string; upper: string; cd: string; lat: number; lon: number };

function stored(): Mine | null {
  try {
    return readMine(localStorage.getItem(MINE_KEY));
  } catch {
    return null;
  }
}

export const you = $state<{
  /** The saved setup, or null before the person has chosen where they live. */
  mine: Mine | null;
  /** The Chicago ward line under the place: what the ward map said, or why there is no ward. */
  wardNote: string;
  wardNearLine: boolean;
  /** For You's setup work for the newest setup: its steps, and whether it is still getting the data. */
  defs: StepDef[];
  /** The setup For You is getting the data for, not saved until it's done; null otherwise. */
  working: Mine | null;
  getting: boolean;
  error: string;
  /** The Forget me step couldn't take the issues out of govbot.yml. */
  forgetError: string;
}>({ mine: stored(), wardNote: "", wardNearLine: false, defs: [], working: null, getting: false, error: "", forgetError: "" });

/** Keep a setup (or forget it): in memory for every screen and on this computer. */
export function saveMine(m: Mine | null) {
  try {
    if (m) localStorage.setItem(MINE_KEY, JSON.stringify(m));
    else localStorage.removeItem(MINE_KEY);
  } catch {
    // Storage full or blocked: this visit still has it.
  }
  you.mine = m;
}

type Handlers = { apply: (setup: Mine, pending: PendingWard | null) => void; forget: () => void; retry: () => void };
let handlers: Handlers | null = null;
/** For You's setup takes the work: getting the data, scoring, Forget me. */
export function handleSetup(h: Handlers) {
  handlers = h;
}

/** Settings saved a place or issues: For You gets what it needs and shows the new look. */
export function applySetup(setup: Mine, pending: PendingWard | null = null) {
  handlers?.apply(setup, pending);
}
export function forgetMe() {
  handlers?.forget();
}
/** "Try again" after the data didn't finish. */
export function retrySetup() {
  handlers?.retry();
}

/** The first-run wizard was put off ("Set up later"): Settings is the normal page until a place is saved. */
export const LATER_KEY = "govbot-setup-later";
export function setupLater(): boolean {
  try {
    return !!localStorage.getItem(LATER_KEY);
  } catch {
    return false;
  }
}
export function putOffSetup(on: boolean) {
  try {
    if (on) localStorage.setItem(LATER_KEY, "1");
    else localStorage.removeItem(LATER_KEY);
  } catch {
    // nothing to remember
  }
}
