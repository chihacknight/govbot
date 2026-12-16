// Settings, "Your issues": what each issue the person signed up for means, in words. Kept free of
// Svelte so `npm test` can run it. The definition comes from the workspace (`govbot issues --show`,
// which says whether it was changed on this computer), else the built-in one, else the person's words.
import { chipText, readMine } from "../politicians/mine.ts";
import type { Preset } from "../home/improveTagging.ts";

/** What `govbot issues --show <slug>` prints, as far as this screen reads it. */
export type Shown = { definition?: Record<string, unknown>; tuned?: boolean } | null;

export type IssueView = {
  slug: string;
  label: string;
  /** Where the definition came from: govbot's own, or the person's own words. */
  kind: "builtin" | "own" | "unknown";
  description: string;
  include: string[];
  exclude: string[];
  threshold: number | null;
  /** The person's own words, for an issue they defined. */
  own: string;
  /** Changed on this computer (by the improve loop), so it differs from the built-in one. */
  tuned: boolean;
};

const strings = (v: unknown): string[] => (Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : []);

/** One issue's configuration for display. `shown` (the saved definition) wins over `preset`. */
export function issueView(slug: string, preset: Preset | undefined, own: string | undefined, shown: Shown): IssueView {
  const d = shown?.definition;
  const kind: IssueView["kind"] = preset ? "builtin" : own ? "own" : "unknown";
  const num = (v: unknown) => (typeof v === "number" ? v : null);
  return {
    slug,
    label: chipText(slug),
    kind,
    description: (typeof d?.description === "string" ? d.description : preset?.description) ?? "",
    include: d ? strings(d.include_keywords) : (preset?.include_keywords ?? []),
    exclude: d ? strings(d.exclude_keywords) : (preset?.exclude_keywords ?? []),
    threshold: d ? (num(d.threshold) ?? preset?.threshold ?? null) : (preset?.threshold ?? null),
    own: own ?? "",
    tuned: shown?.tuned === true,
  };
}

/** Keywords to show at once, and the rest to fold away. */
export const KEYWORDS_SHOWN = 25;

export function splitKeywords(list: string[], shown = KEYWORDS_SHOWN): { head: string[]; rest: string[] } {
  return list.length > shown + 5 ? { head: list.slice(0, shown), rest: list.slice(shown) } : { head: list, rest: [] };
}

/** The saved setup's issues, state and the person's words; null when nothing is saved. */
export function savedIssues(text: string | null): { issues: string[]; state: string; own: Record<string, string> } | null {
  const m = readMine(text);
  return m ? { issues: m.issues, state: m.state, own: m.own ?? {} } : null;
}

/** The line at the top of the section. */
export const TAGGING_EXPLAINED =
  "Tagging is how Govbot sorts bills into your issues, mostly by keywords. To improve it, Claude samples bills tagged for an issue, judges which ones are mistagged, measures a new definition on bills it hasn't seen, and saves it only when you say yes.";

export const NO_ISSUES = "You haven't picked any issues yet. Pick them on For You, under where you live, and they will show up here.";
