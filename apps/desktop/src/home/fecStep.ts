// The election donor data row of Home's first-run progress list: the FEC fetch of the person's
// members of Congress (an `fec` job, fec.svelte.ts, donors.rs). Says plainly when it is waiting
// on the FEC's hourly limit, uses the shared demo key, or isn't needed. The key itself is never shown.

import type { StepDef } from "./journey.ts";

export const FEC_DATA = "election donor data (FEC)";

export type FecState = {
  /** Does the person have any member of Congress (the only seats the FEC fetch covers)? null: not known yet. */
  congress: boolean | null;
  /** Their own FEC key is saved (null: not read yet). */
  keySaved: boolean | null;
  /** Unix seconds the FEC's hourly limit lifts, when it stopped the fetch. */
  limitedUntil: number | null;
  /** A fetch has finished at least once this window (fecRun.gen > 0) and none runs now. */
  settled: boolean;
  /** The first fetch of this window is reading the saved copies and no FEC job runs (a moment,
   *  when everything was saved lately): the row waits rather than flashing up as next. */
  checking?: boolean;
};

/** null: no row (we don't know the person's politicians yet). `at`: a time in words for a Unix time. */
export function fecStep(s: FecState, at: (secs: number) => string): StepDef | null {
  if (s.congress === null) return null;
  const base = { id: "money", label: `Downloading ${FEC_DATA}`, doneLabel: `Downloaded ${FEC_DATA}`, match: (k: string) => k.startsWith("fec:") } as const;
  if (!s.congress) return { ...base, skip: "not needed: none of your politicians are in Congress" };
  if (s.limitedUntil) return { ...base, skip: `paused: the FEC's hourly limit was reached; trying again at ${at(s.limitedUntil)}` };
  if (s.checking) return { ...base, skip: "checking the saved donor data" };
  return {
    ...base,
    // Without their own key the shared demo key is used: slow, and the FEC may stop it for the hour.
    doing: s.keySaved === false ? "Reading FEC filings with the shared demo key (slow; add your own key in Settings)" : undefined,
    already: s.settled ? "already on this computer" : undefined,
  };
}
