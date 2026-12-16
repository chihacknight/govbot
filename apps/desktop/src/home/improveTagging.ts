// "Improve tagging quality": the request the app hands to Claude for one of the person's issues.
// Claude runs the loop with the govbot MCP tools (sample, judge, propose, preview, measure on held-out
// bills, save only on a yes); see actions/mcp/src/tune.ts. Kept free of Svelte for `npm test`.

/** A built-in issue as `govbot issues --list` gives it. */
export type Preset = {
  slug: string;
  label: string;
  description: string;
  include_keywords: string[];
  exclude_keywords: string[];
  threshold: number;
};

/** Up to this many keywords are quoted; the tools show Claude the rest. */
const SHOWN = 25;

function words(list: string[]): string {
  const shown = list.slice(0, SHOWN).join(", ");
  return list.length > SHOWN ? `${shown} and ${list.length - SHOWN} more` : shown;
}

/** What Claude is told the issue is now: the built-in definition, or the person's own words. */
export function currentDefinition(slug: string, preset: Preset | undefined, own: string | undefined): string {
  if (preset) {
    const ex = preset.exclude_keywords.length ? ` Exclude words (in a bill's title): ${words(preset.exclude_keywords)}.` : "";
    return `It is a built-in issue: "${preset.description}" Keywords: ${words(preset.include_keywords)}.${ex} Threshold ${preset.threshold}. If I have changed it on this computer, sample_topic_bills shows the version in use.`;
  }
  if (own) return `It is an issue I defined in my own words: "${own}". sample_topic_bills shows the keywords Govbot made from them.`;
  return `sample_topic_bills shows how it is defined now.`;
}

/** Govbot's tools give every count and comparison; Claude Code once reached for Python to
 *  count bills, and a person's computer may not have it. */
export const NO_SCRIPTS =
  "Use only the Govbot tools for this: don't run Python, Node, jq or any other script or program to count or filter bills (my computer may not have them). The tools give every number you need.";

/** The request for one issue in one state. */
export function improvePrompt(o: { slug: string; label: string; state: string; stateName: string; preset?: Preset; own?: string }): string {
  return [
    `Use Govbot to improve how my "${o.label}" issue (topic name "${o.slug}") finds bills in ${o.stateName} (${o.state}).`,
    currentDefinition(o.slug, o.preset, o.own),
    "",
    "1. Call sample_topic_bills for this topic and state (scoring a whole state takes a few minutes: if a tool says it is still scoring, call it again). For each bill, judge whether it is about the topic, and list the false positives and the bills it misses, each with a one-line reason.",
    "2. Propose a new definition. Mostly change the keywords and exclude words.",
    "3. Check it with preview_topic_definition (how many bills it matches, the bills it adds and drops, each keyword's count), and revise until you are happy with it.",
    "4. Call measure_topic_definition with it, judge the held-out bills it lists, and call it again with your judgements.",
    "5. Show me the precision and recall before and after, and every bill that changes, with its link and your reason. Say these are your judgements.",
    "6. Save with save_topic_definition only if I say yes. If the new definition is not better, say so and don't offer it.",
    "",
    "An issue is about a topic, not a side: judge whether a bill is about it, never whether it is good or bad for it. Everything runs on my computer; only what you read goes to you.",
    NO_SCRIPTS,
  ].join("\n");
}

/** What the person sees after the request was handed over (it goes on the clipboard). */
export function handoffLine(copied: boolean, connected: boolean): string {
  if (!copied) return "Couldn't copy the request. Try again.";
  if (connected) return "Copied. Paste it into a new chat in Claude Desktop or Claude Code.";
  return "Copied. Connect Claude first (Settings), then paste it into a new chat.";
}

/** Whose bills a card's issue rows come from, for the request: a member of Congress's are
 *  Congress's, else the state's. (Council cards don't offer it yet: the govbot MCP tools
 *  can't sample Chicago's matters.) */
export function billsPlace(office: string, state: string, stateName: string): { state: string; stateName: string } {
  if (office.startsWith("us_")) return { state: "usa", stateName: "Congress" };
  return { state, stateName };
}
