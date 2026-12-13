// The "Improve tagging quality" hand-off, shared by Home's "How your issues are found" list and
// each issue row's (sources): build the request for Claude, put it on the clipboard, and say
// what to do next (improveTagging.ts has the words).
import { invoke } from "@tauri-apps/api/core";
import { chipText, MINE_KEY, readMine } from "../politicians/mine.ts";
import { handoffLine, improvePrompt, type Preset } from "./improveTagging.ts";

let presets: Preset[] | null = null;

/** Hands one issue over to Claude for one place's bills; returns the line to show. */
export async function improveIssue(o: { slug: string; state: string; stateName: string; claude: boolean }): Promise<string> {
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
