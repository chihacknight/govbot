// "Create your own" in the + panel: the person says what they want to see, and Claude builds it
// as a dashboard folder (apps/desktop/DASHBOARDS.md). Two ways: Build with Claude Code (the app
// makes the folder and opens claude in a terminal there, dashboards.rs) and Copy prompt for
// Claude Desktop (Claude uses the govbot MCP dashboard tools, actions/mcp/src/dashboards.ts).
// Kept free of Svelte for `npm test`.

import { NAME_FOLD } from "./nameFold.ts";

/** The longest tab name, and the names of the built-in tabs: what the host, `govbot dash check` and
 *  the registry builder refuse, so a name that passes here is not refused later. */
export const MAX_NAME = 40;

/** Control and format characters the app's `dash_frame::clean_text` removes before its name rule
 *  (`dash_frame::name_problem`, which Build with Claude Code applies again). */
const INVISIBLE = /[\p{Cc}\u00AD\u0600-\u0605\u061C\u06DD\u070F\u180E\u200B-\u200F\u202A-\u202E\u2060-\u206F\uFEFF\uFFF9-\uFFFB\u{110BD}\u{1D173}-\u{1D17A}\u{E0001}\u{E0020}-\u{E007F}]/gu;

/** The one fold table (dashboards/name-fold.json, from scripts/gen_name_fold.py; the host, the other
 *  panel and the registry builder read the same table): look-alike letters, an ASCII capital lower-cased,
 *  then the ignored ranges (spaces, punctuation, marks, invisible characters) dropped. Only the table
 *  decides, never this language's idea of a letter, so every reader agrees. */
const TWINS = new Map<string, string>(NAME_FOLD.twins.split(" ").map((p) => { const a = [...p]; return [a[0], a.slice(1).join("")] as [string, string]; }));
export function nameKey(name: string): string {
  let out = "";
  for (const c of name) {
    const t = TWINS.get(c);
    if (t !== undefined) { out += t; continue; }
    const l = c >= "A" && c <= "Z" ? c.toLowerCase() : c;
    const cp = l.codePointAt(0)!;
    if (!NAME_FOLD.ignore.some(([lo, hi]) => cp >= lo && cp <= hi)) out += l;
  }
  return out;
}
const BUILT_IN_NAMES = ["For You", "Explore", "Settings", "Add"];
/** True when the name looks like a built-in tab's (a name made only of "+" is the Add tab's). */
export function isBuiltInName(name: string): boolean {
  const k = nameKey(name);
  return BUILT_IN_NAMES.some((b) => nameKey(b) === k) || /^\++$/.test(k);
}

/** Why this can't be a dashboard's name, in plain words, or "" when it can. */
export function nameProblem(name: string): string {
  const n = name.replace(INVISIBLE, "").trim();
  if (!n) return "";
  if ([...n].length > MAX_NAME) return `Use ${MAX_NAME} characters or fewer.`;
  if (isBuiltInName(n)) return `"${n}" is the name of one of the tabs already. Pick another name.`;
  return "";
}

/** The built-in tabs, which a dashboard can't be called. */
const RESERVED = new Set(["for-you", "explore"]);

/**
 * A dashboard id from its name: lowercase letters, digits and dashes, at most 63 characters
 * (`^[a-z0-9][a-z0-9-]{0,62}$`). Accents are dropped (José -> jose); a name with nothing usable
 * gives "my-dashboard". `taken` ids get -2, -3, ...
 */
export function idFor(name: string, taken: Iterable<string> = []): string {
  const base =
    name
      .normalize("NFKD")
      .replace(/[̀-ͯ]/g, "")
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-+|-+$/g, "")
      .slice(0, 55)
      .replace(/-+$/, "") || "my-dashboard";
  const used = new Set([...RESERVED, ...taken]);
  if (!used.has(base)) return base;
  for (let n = 2; ; n++) {
    if (!used.has(`${base}-${n}`)) return `${base}-${n}`;
  }
}

/** What goes on the clipboard for Claude Desktop: the request, and the tools to use in order. */
export function claudeDesktopPrompt(o: { name: string; request: string }): string {
  return [
    `Build me a Govbot dashboard called "${o.name.trim()}".`,
    "",
    "What I want to see:",
    o.request.trim(),
    "",
    "Use the govbot dashboard tools: call dashboard_guide first and follow it, then list_catalogs,",
    "create_dashboard, write_dashboard_file for each file, and check_dashboard until it passes.",
    "Use only data from the catalogs; if something I asked for isn't in one, tell me instead of fetching it.",
  ].join("\n");
}

/** The status line after Copy prompt. */
export function copiedLine(copied: boolean): string {
  return copied
    ? "Copied. Paste it into a new chat in Claude Desktop (with govbot connected in Settings). The new tab appears here as a Draft."
    : "Couldn't use the clipboard. Select the text below and copy it.";
}

/** The status line after Build with Claude Code. */
export function builtLine(folder: string): string {
  return `Made ${folder} and opened Claude Code there in a terminal. The new tab appears here as a Draft and updates as Claude works.`;
}

/**
 * Why a dashboard is still a Draft, or "" when it isn't: the check ran and found no errors.
 * Warnings don't keep it a Draft (DASHBOARDS.md, "The Draft label").
 */
export function draftReason(check: { ran: boolean; ok: boolean; errors: number; message: string }): string {
  if (check.ran && check.ok) return "";
  if (!check.ran) return `The dashboard check didn't run: ${check.message}`;
  const n = check.errors;
  return `The dashboard check found ${n} error${n === 1 ? "" : "s"}. Ask Claude to run the check and fix them.`;
}
