// Settings > You and the first-run wizard: the decisions, kept free of Svelte so `npm test` can
// run them (tests/youflow.test.mjs).
import { ownOf, scoredKey, type Mine } from "../politicians/mine.ts";

/** Congress's job finished for the saved setup and the cards haven't been read again for it:
 *  run the audit again. Keyed on the job, not on `m.congress`, so it holds whoever saved that. */
export function congressReaudit(m: Mine | null, job: { phase: string; key: string }, auditedFor: string): boolean {
  return !!m && job.phase === "done" && job.key === scoredKey(m) && auditedFor !== job.key;
}

/** Whether Settings still shows the wizard. It is for a first visit to Settings only: leaving
 *  Settings any way but Finish (the header's tabs, the gear's neighbours), or Settings opened at a
 *  section (Explore's Download goes to Data, Connect to Claude), ends it, so the normal page is
 *  never out of reach. For You's "Choose where you live" starts it again while nothing is saved. */
export function wizardStays(a: { wizard: boolean; screen: string; target?: string | null }): boolean {
  return a.wizard && a.screen === "settings" && (!a.target || a.target === "top");
}

/** What a save in Settings > You starts from: the setup For You is still getting the data for
 *  (an earlier save, minutes from done), else the saved one, so two saves in a row add up. */
export function setupBase(working: Mine | null, saved: Mine | null): Mine | null {
  return working ?? saved;
}

/** The setup with other issues (the person's words kept for the ones still chosen). */
export function withIssues(base: Mine, issues: string[], own: Record<string, string> | undefined): Mine {
  const next: Mine = { ...base, issues: [...issues] };
  delete next.own;
  const words = ownOf({ issues, own: { ...base.own, ...own } });
  if (Object.keys(words).length) next.own = words;
  return next;
}

/** The setup in another place (state, districts, Chicago ward), the issues as they are. */
export function withPlace(base: Mine, place: Pick<Mine, "state" | "lower" | "upper" | "cd" | "ward">): Mine {
  const next: Mine = { ...base, state: place.state, lower: place.lower, upper: place.upper, cd: place.cd };
  if (place.ward) next.ward = place.ward;
  else delete next.ward;
  return next;
}
