// The Chicago City Council rows of Home's first-run progress list: its data download (one release
// file, chi_data.rs, a job keyed "download:chi:current") and finding its matters on the person's
// issues. Two rows, so the download shows by name like Illinois's and Congress's do, whether it
// runs now, runs later than the others, or is already on this computer.

import type { StepDef } from "../home/journey.ts";

export const CHICAGO_DATA = "Chicago City Council data";

/** `have`: the council's data is already here (no download will run). `journey`: this setup's
 *  jobs; `pending`: the ward isn't found yet (the data is still to come); `sorting`: what the sorting step says while it runs ("Finding Chicago council matters on Housing");
 *  `checking`: whether the data is here isn't known yet (a moment), so the download row waits rather than showing as next. */
export function chicagoSteps(o: { have: boolean; journey: string; sorting: string; pending?: boolean; checking?: boolean }): StepDef[] {
  return [
    {
      id: "chicago-get",
      label: `Downloading ${CHICAGO_DATA}`,
      doneLabel: `Downloaded ${CHICAGO_DATA}`,
      match: (k) => k === "download:chi:current",
      // Only done once it really is: while the ward is still to be found, nothing is assumed done.
      already: o.have && !o.pending ? "already downloaded" : undefined,
      skip: o.checking && !o.pending ? "checking whether it is here" : undefined,
    },
    {
      id: "chicago",
      label: "Finding Chicago council matters on your issues",
      doneLabel: "Found Chicago council matters on your issues",
      match: (k) => k.startsWith("tag:chi|"),
      journey: o.journey,
      doing: o.sorting,
      already: o.pending ? undefined : "read with your politicians",
    },
  ];
}
