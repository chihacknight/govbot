/**
 * "Improve tagging quality": the tools Claude uses to tune one topic's definition.
 *
 * - sample_topic_bills: what the topic catches now, from bills on the `train` side.
 * - measure_topic_definition: a proposed definition against the current one, on `heldout` bills
 *   Claude did not see while writing it. The first call lists bills to judge; the second, with
 *   Claude's judgements, gives precision and recall for both. The numbers come from here, not
 *   from the model.
 * - save_topic_definition: write it (only after the person says yes), undo, or go back to the
 *   built-in definition. The CLI keeps a changelog in govbot_data/issues/changelog.jsonl.
 *
 * Scoring runs `govbot query catalog | govbot issues --score`, on this computer, over every bill of
 * the state (titles: what `govbot tag` matches keywords against). The two read
 * tools write nothing in the workspace: a proposed definition goes to a temporary file.
 */

import { createHash } from "node:crypto";
import { existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { z } from "zod";
import * as govbot from "./govbot.js";
import type { ToolOutput } from "./tools.js";
import { resolveLocales } from "./tools.js";
import * as workspace from "./workspace.js";

/** One topic verdict for one bill, as `govbot issues --score` prints it. */
export interface Verdict {
  score: number;
  match: boolean;
  keywords: string[];
  excluded_by: string[];
}
export interface ScoredBill {
  id: string;
  title: string;
  identifier?: string | null;
  state?: string | null;
  session?: string | null;
  url?: string | null;
  split: "train" | "heldout";
  current: Verdict;
  proposed?: Verdict;
}
export interface Label {
  id: string;
  about_topic: boolean;
  reason?: string;
}

const definitionSchema = z.object({
  description: z.string().describe("One or two sentences on what the topic covers (subject matter, never a stance)."),
  include_keywords: z.array(z.string()).min(1).describe("Words or phrases that put a bill on the topic. A phrase with a space matches as written; a single word also matches its plural; `stem*` matches any word starting with stem."),
  exclude_keywords: z.array(z.string()).optional().describe("Words or phrases that, in a bill's title, take it off the topic."),
  threshold: z.number().min(0.5).max(0.95).optional().describe("Score a bill must reach. Keep 0.72 unless the evidence says otherwise."),
  examples: z.array(z.string()).optional(),
  negative_examples: z.array(z.string()).optional(),
});
export type Definition = z.infer<typeof definitionSchema>;

const topicArg = z.string().describe("The saved topic's name, as in govbot.yml (like housing or renter-protections).");
const jurisdictionArg = z.string().describe("The state (or usa) whose cloned bills to use, like il or mn.");

/** A stable order that isn't alphabetical or by score, so a sample isn't all one kind. */
const mix = (id: string) => createHash("sha256").update(id).digest("hex");
const byMix = (a: ScoredBill, b: ScoredBill) => mix(a.id).localeCompare(mix(b.id));

function row(b: ScoredBill, verdicts: boolean) {
  const base = { id: b.id, identifier: b.identifier ?? undefined, title: b.title, url: b.url ?? undefined };
  if (!verdicts) return base;
  return { ...base, score: b.current.score, keywords: b.current.keywords, excluded_by: b.current.excluded_by.length ? b.current.excluded_by : undefined };
}

/** What the current definition catches on the train side: its strongest and weakest matches,
 *  the closest misses, and bills an exclude word took off. Each bill appears once. */
export function pickSample(rows: ScoredBill[], perGroup: number) {
  const train = rows.filter((r) => r.split === "train");
  const used = new Set<string>();
  const take = (list: ScoredBill[]) => list.filter((r) => !used.has(r.id)).slice(0, perGroup).map((r) => (used.add(r.id), r));
  const matched = train.filter((r) => r.current.match);
  const strongest = take([...matched].sort((a, b) => b.current.score - a.current.score || byMix(a, b)));
  const weakest = take([...matched].sort((a, b) => a.current.score - b.current.score || byMix(a, b)));
  const nearMisses = take(train.filter((r) => !r.current.match && !r.current.excluded_by.length).sort((a, b) => b.current.score - a.current.score || byMix(a, b)));
  const excluded = take(train.filter((r) => r.current.excluded_by.length).sort(byMix));
  return {
    counts: { bills: rows.length, train: train.length, matched_train: matched.length, matched_all: rows.filter((r) => r.current.match).length },
    strongest: strongest.map((r) => row(r, true)),
    weakest: weakest.map((r) => row(r, true)),
    near_misses: nearMisses.map((r) => row(r, true)),
    excluded: excluded.map((r) => row(r, true)),
  };
}

/** Held-out bills to judge: those either definition matches (sampled evenly from "both",
 *  "only now" and "only proposed") plus the closest misses of both. Shown without scores or
 *  verdicts, in a mixed order, so judging can't lean on which definition caught them. */
export function toJudge(rows: ScoredBill[], perGroup: number): ScoredBill[] {
  const held = rows.filter((r) => r.split === "heldout" && r.proposed).sort(byMix);
  const p = (r: ScoredBill) => r.proposed as Verdict;
  const both = held.filter((r) => r.current.match && p(r).match);
  const onlyNow = held.filter((r) => r.current.match && !p(r).match);
  const onlyNew = held.filter((r) => !r.current.match && p(r).match);
  const misses = held
    .filter((r) => !r.current.match && !p(r).match)
    .sort((a, b) => Math.max(b.current.score, p(b).score) - Math.max(a.current.score, p(a).score) || byMix(a, b));
  return [...both.slice(0, perGroup), ...onlyNow.slice(0, perGroup), ...onlyNew.slice(0, perGroup), ...misses.slice(0, perGroup)].sort(byMix);
}

const ratio = (n: number, d: number) => (d ? Math.round((n / d) * 1000) / 1000 : null);

/** Precision and recall of both definitions on the judged bills, and the bills that change. */
export function measure(judged: ScoredBill[], labels: Label[]) {
  const label = new Map(labels.map((l) => [l.id, l]));
  const counted = judged.filter((r) => label.has(r.id));
  const score = (pick: (r: ScoredBill) => boolean) => {
    let tp = 0, fp = 0, fn = 0;
    for (const r of counted) {
      const yes = label.get(r.id)!.about_topic;
      if (pick(r) && yes) tp++;
      else if (pick(r)) fp++;
      else if (yes) fn++;
    }
    return { precision: ratio(tp, tp + fp), recall: ratio(tp, tp + fn), true_positives: tp, false_positives: fp, false_negatives: fn };
  };
  const changes = counted
    .filter((r) => r.current.match !== r.proposed?.match)
    .map((r) => ({ ...row(r, false), now: r.current.match, proposed: !!r.proposed?.match, about_topic: label.get(r.id)!.about_topic, reason: label.get(r.id)!.reason }));
  return {
    judged: counted.length,
    not_judged: judged.filter((r) => !label.has(r.id)).map((r) => r.id),
    current: score((r) => r.current.match),
    proposed: score((r) => !!r.proposed?.match),
    changes,
    fixed: changes.filter((c) => c.proposed === c.about_topic).length,
    broken: changes.filter((c) => c.now === c.about_topic).length,
  };
}

/** How many bills of the whole state each definition matches (not only the judged ones), so the
 *  person sees what a change does to their counts. */
export function wholeState(rows: ScoredBill[]) {
  return { bills: rows.length, matched_now: rows.filter((r) => r.current.match).length, matched_proposed: rows.filter((r) => r.proposed?.match).length };
}

/** "Whole state: 412 bills match now; 288 would match with this definition (of 9120)." */
const wholeLine = (w: ReturnType<typeof wholeState>) => `Whole state: ${w.matched_now} bills match now; ${w.matched_proposed} would match with this definition (of ${w.bills}).`;

export function parseScores(jsonl: string): ScoredBill[] {
  return jsonl
    .split("\n")
    .filter((l) => l.trim())
    .map((l) => JSON.parse(l) as ScoredBill);
}

async function oneJurisdiction(j: string): Promise<string | { problem: string }> {
  const r = resolveLocales([j]);
  if ("problem" in r) return { problem: r.problem };
  const [code] = r.codes;
  if (r.codes.length !== 1 || !code) return { problem: `Give one jurisdiction, not ${r.codes.length}.` };
  return code;
}

/** Scores are kept this long outside the workspace, so the two calls of measure_topic_definition
 *  (list bills, then labels) score once. A whole state takes minutes. */
const CACHE_MS = 60 * 60 * 1000;

function cacheFile(topic: string, code: string, proposal?: Definition): string | null {
  let config = "";
  try {
    config = readFileSync(workspace.configPath(), "utf8");
  } catch {
    // no govbot.yml: the CLI will say so
  }
  const key = createHash("sha256").update(JSON.stringify([topic, code, proposal ?? null, config])).digest("hex").slice(0, 24);
  const dir = cacheDir();
  return dir ? join(dir, `${key}.jsonl`) : null;
}

/** This user's score cache folder, or null when it can't be trusted. On Linux the temp folder
 *  is shared, so the folder name carries the user id and a folder someone else made (or one
 *  others can write to) is not used. macOS and Windows already give each user their own. */
export function cacheDir(): string | null {
  const uid = process.getuid?.();
  const dir = join(tmpdir(), uid === undefined ? "govbot-tune" : `govbot-tune-${uid}`);
  try {
    mkdirSync(dir, { recursive: true, mode: 0o700 });
    const st = lstatSync(dir);
    if (!st.isDirectory()) return null;
    if (uid !== undefined && (st.uid !== uid || (st.mode & 0o077) !== 0)) return null;
    return dir;
  } catch {
    return null;
  }
}

/** Score every bill of the jurisdiction (from `govbot query catalog`, which is cached) for the
 *  topic, and for `proposal` too if given. */
async function score(topic: string, code: string, proposal?: Definition): Promise<ScoredBill[] | { problem: string }> {
  const cached = cacheFile(topic, code, proposal);
  if (cached && existsSync(cached) && Date.now() - statSync(cached).mtimeMs < CACHE_MS) {
    return parseScores(readFileSync(cached, "utf8"));
  }
  const cwd = workspace.workspacePath();
  let bills: unknown[];
  try {
    const catalog = await govbot.runJson<{ bills?: unknown[] }>(["query", "catalog", "--jurisdiction", code, "--govbot-dir", workspace.dataPath()], { cwd, timeoutMs: 300_000 });
    bills = catalog.bills ?? [];
  } catch (error) {
    if (error instanceof govbot.GovbotError) return { problem: `Reading ${code} failed.\n\n${error.detail ?? error.message}` };
    throw error;
  }
  if (!bills.length) return { problem: `No ${code} bills on this computer. Clone it first with clone_government_data.` };
  let dir: string | undefined;
  const args = ["issues", "--score", topic, "--govbot-dir", workspace.dataPath()];
  try {
    if (proposal) {
      dir = mkdtempSync(join(tmpdir(), "govbot-proposal-"));
      writeFileSync(join(dir, "proposal.json"), JSON.stringify(proposal));
      args.push("--with", join(dir, "proposal.json"));
    }
    const stdin = bills.map((b) => JSON.stringify(b)).join("\n");
    const scored = await govbot.run(args, { cwd, stdin, timeoutMs: 1_800_000 });
    if (scored.code !== 0) return { problem: scored.stderr.trim() || "Scoring failed." };
    const rows = parseScores(scored.stdout);
    if (cached) {
      try {
        writeFileSync(`${cached}.${process.pid}.tmp`, scored.stdout, { mode: 0o600 });
        renameSync(`${cached}.${process.pid}.tmp`, cached);
      } catch {
        // A cache that can't be written only costs time.
      }
    }
    return rows;
  } finally {
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
}

const SEEN =
  "If you change the definition after seeing these held-out bills, the new numbers are " +
  "optimistic (you tuned on the test): tell the person so.";

const RULES =
  "Judge only whether each bill is about the topic, never whether it is good or bad for it: a bill " +
  "that cuts housing funds is as much about housing as one that adds them.";

// ---------------------------------------------------------------------------

export const sampleSchema = {
  topic: topicArg,
  jurisdiction: jurisdictionArg,
  per_group: z.number().int().min(5).max(40).optional().describe("Bills per group (default 15)."),
};

export async function sampleTopicBills(args: { topic: string; jurisdiction: string; per_group?: number }): Promise<ToolOutput> {
  if (!workspace.exists()) return { isError: true, text: "No workspace yet. Run setup_workspace first." };
  const code = await oneJurisdiction(args.jurisdiction);
  if (typeof code !== "string") return { isError: true, text: code.problem };
  let shown: unknown;
  try {
    shown = await govbot.runJson(["issues", "--show", args.topic], { cwd: workspace.workspacePath(), timeoutMs: 30_000 });
  } catch (error) {
    if (error instanceof govbot.GovbotError) return { isError: true, text: [error.message, error.detail ?? ""].filter(Boolean).join("\n\n") };
    throw error;
  }
  const rows = await score(args.topic, code, undefined);
  if (!Array.isArray(rows)) return { isError: true, text: rows.problem };
  const sample = pickSample(rows, args.per_group ?? 15);
  return {
    text: [
      `${args.topic} in ${code}: ${sample.counts.matched_all} of ${sample.counts.bills} bills match now. Below are train-side bills only; the held-out half is kept for measure_topic_definition.`,
      "",
      "Judge each one: is it about the topic? Name the false positives and the bills it misses, with a one-line reason each, then propose a new definition and call measure_topic_definition.",
      RULES,
      "",
      JSON.stringify({ topic: shown, sample }, null, 1),
    ].join("\n"),
    data: { topic: shown, sample },
  };
}

export const measureSchema = {
  topic: topicArg,
  jurisdiction: jurisdictionArg,
  definition: definitionSchema.describe("The proposed definition, in full."),
  labels: z
    .array(z.object({ id: z.string(), about_topic: z.boolean(), reason: z.string().optional() }))
    .optional()
    .describe("Your judgement of each bill the first call listed. Leave out on the first call."),
  per_group: z.number().int().min(5).max(40).optional().describe("Bills per group (default 15). Use the same value on both calls."),
};

export async function measureTopicDefinition(args: { topic: string; jurisdiction: string; definition: Definition; labels?: Label[]; per_group?: number }): Promise<ToolOutput> {
  if (!workspace.exists()) return { isError: true, text: "No workspace yet. Run setup_workspace first." };
  const code = await oneJurisdiction(args.jurisdiction);
  if (typeof code !== "string") return { isError: true, text: code.problem };
  const rows = await score(args.topic, code, args.definition);
  if (!Array.isArray(rows)) return { isError: true, text: rows.problem };
  const judged = toJudge(rows, args.per_group ?? 15);
  const whole = wholeState(rows);
  if (!args.labels) {
    const bills = judged.map((r) => row(r, false));
    return {
      text: [
        `Judge these ${bills.length} held-out ${code} bills for ${args.topic}: about_topic true or false, and a short reason. Then call measure_topic_definition again with the same definition and your labels.`,
        wholeLine(whole),
        RULES,
        SEEN,
        "",
        JSON.stringify(bills, null, 1),
      ].join("\n"),
      data: { to_judge: bills },
    };
  }
  const result = { ...measure(judged, args.labels), whole_state: whole };
  const pct = (v: number | null) => (v === null ? "n/a" : `${Math.round(v * 100)}%`);
  return {
    text: [
      `On ${result.judged} held-out ${code} bills (judged by Claude, sampled near both definitions' edges, so these are not whole-state rates):`,
      `  now:      precision ${pct(result.current.precision)}, recall ${pct(result.current.recall)}`,
      `  proposed: precision ${pct(result.proposed.precision)}, recall ${pct(result.proposed.recall)}`,
      `  ${result.changes.length} bills change: ${result.fixed} fixed, ${result.broken} made wrong.`,
      `  ${wholeLine(whole)}`,
      result.not_judged.length ? `  Not judged: ${result.not_judged.length} bills.` : "",
      "",
      "Show the person this table and every changed bill with its link and reason. Save only if they say yes, with save_topic_definition, passing this result as evidence.",
      SEEN,
      "",
      JSON.stringify(result, null, 1),
    ].filter((l) => l !== "").join("\n"),
    data: result,
  };
}

export const saveSchema = {
  topic: topicArg,
  action: z.enum(["replace", "undo", "reset"]).describe("replace: write `definition`. undo: put back the definition from before the last change. reset: go back to the built-in definition."),
  definition: definitionSchema.optional().describe("For replace: the definition the person agreed to."),
  evidence: z.unknown().optional().describe("For replace: measure_topic_definition's result, kept in the changelog."),
};

export async function saveTopicDefinition(args: { topic: string; action: "replace" | "undo" | "reset"; definition?: Definition; evidence?: unknown }): Promise<ToolOutput> {
  if (!workspace.exists()) return { isError: true, text: "No workspace yet. Run setup_workspace first." };
  if (args.action === "replace" && !args.definition) return { isError: true, text: "Nothing changed: replace needs the definition." };
  const cwd = workspace.workspacePath();
  let dir: string | undefined;
  try {
    let cli: string[];
    if (args.action === "undo") cli = ["issues", "--undo", args.topic];
    else if (args.action === "reset") cli = ["issues", "--replace", args.topic, "--with", "builtin"];
    else {
      dir = mkdtempSync(join(tmpdir(), "govbot-proposal-"));
      writeFileSync(join(dir, "definition.json"), JSON.stringify(args.definition));
      cli = ["issues", "--replace", args.topic, "--with", join(dir, "definition.json")];
      if (args.evidence !== undefined) {
        writeFileSync(join(dir, "evidence.json"), JSON.stringify(args.evidence));
        cli.push("--evidence", join(dir, "evidence.json"));
      }
    }
    const out = await govbot.runJson<{ changed: boolean; new_fingerprint: string }>(cli, { cwd, timeoutMs: 30_000 });
    return {
      text: out.changed
        ? `Saved ${args.topic} (${args.action}). The change is in ${join(workspace.dataPath(), "issues", "changelog.jsonl")} and can be undone. Run tag_with_local_ai to score bills with it.`
        : `${args.topic} already had that definition; nothing changed.`,
      data: out,
    };
  } catch (error) {
    if (error instanceof govbot.GovbotError) return { isError: true, text: `Nothing changed.\n\n${[error.message, error.detail ?? ""].filter(Boolean).join("\n\n")}` };
    throw error;
  } finally {
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
}
