// The "Improve tagging quality" hand-off, shared by Home's "How your issues are found" list, each
// issue row's (sources) and Settings' Your issues. With Claude Code connected it runs Claude Code
// in the background and the panel (ImproveRun.svelte) follows it; otherwise (or if that can't
// start) it builds the request for Claude, puts it on the clipboard, and says what to do next
// (improveTagging.ts has the words).
import { invoke } from "../transport.ts";
import { chipText, MINE_KEY, readMine } from "../politicians/mine.ts";
import { handoffLine, improvePrompt, type Preset } from "./improveTagging.ts";
import { STARTED_ELSEWHERE } from "./improveRun.ts";
import { canRunHere, startRun } from "./improveRuns.svelte.ts";

let presets: Preset[] | null = null;

type Where = { slug: string; state: string; stateName: string; claude: boolean };

/** Puts the request for one issue in one place on the clipboard; returns the line to show. */
export async function copyRequest(o: Where): Promise<string> {
  if (presets === null) {
    try {
      presets = await invoke<Preset[]>("issue_presets");
    } catch {
      presets = []; // the request still works without the keywords: the tools show them
    }
  }
  const own = readMine(localStorage.getItem(MINE_KEY))?.own?.[o.slug];
  const text = improvePrompt({ slug: o.slug, label: chipText(o.slug), state: o.state, stateName: o.stateName, preset: presets.find((p) => p.slug === o.slug), own });
  let copied = true;
  try {
    await navigator.clipboard.writeText(text);
  } catch {
    copied = false;
  }
  return handoffLine(copied, o.claude);
}

/** Improve one issue for one place's bills; returns the line to show. `here`: the caller shows
 *  the run's panel itself (so no line); else the line points to where it is. */
export async function improveIssue(o: Where & { here?: boolean }): Promise<string> {
  if (await canRunHere()) {
    try {
      await startRun(o.slug, o.state, chipText(o.slug));
      return o.here ? "" : STARTED_ELSEWHERE;
    } catch (e) {
      const line = await copyRequest(o);
      return `Claude Code couldn't start (${String(e)}). ${line}`;
    }
  }
  return copyRequest(o);
}
