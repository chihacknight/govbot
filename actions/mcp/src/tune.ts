/**
 * "Improve tagging quality": the tools Claude uses to tune one topic's definition.
 *
 * - sample_topic_bills: what the topic catches now, from bills on the `train` side, with how many
 *   bills each keyword and exclude word catches.
 * - preview_topic_definition: a proposed definition against the current one on the same `train`
 *   bills: how many each matches, the bills it would add and drop, and each keyword's count. So
 *   Claude can check a keyword before measuring, with no script of its own (a person's computer
 *   may have no Python; Claude Code reached for it to count matches).
 * - measure_topic_definition: a proposed definition against the current one, on `heldout` bills
 *   Claude did not see while writing it. The first call lists bills to judge; the second, with
 *   Claude's judgements, gives precision and recall for both. The numbers come from here, not
 *   from the model.
 * - save_topic_definition: write it (only after the person says yes), undo, or go back to the
 *   built-in definition. The CLI keeps a changelog in govbot_data/issues/changelog.jsonl.
 *
 * Scoring runs `govbot query catalog | govbot issues --score`, on this computer, over every bill of
 * the state (titles: what `govbot tag` matches keywords against). The read tools write nothing
 * in the workspace: a proposed definition goes to a temporary file.
 *
 * A whole state takes minutes, longer than some clients let a tool call run (a timed-out call
 * left Claude to count the bills itself, with Python). So a call waits at most `waitMs()`, then
 * says "still scoring, call again"; the run goes on and the next call picks it up.
 */

import { createHash } from "node:crypto";
import { existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { z } from "zod";
import * as govbot from "./govbot.js";
import { formatElapsed, trackScore, type SendProgress } from "./progress.js";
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

/** Keywords as the CLI compares them: trimmed, any case. */
const same = (a: string, b: string) => a.trim().toLowerCase() === b.trim().toLowerCase();

/** Train-side titles, a few, in the mixed order. */
const titles = (list: ScoredBill[], n: number) => [...list].sort(byMix).slice(0, n).map((r) => r.title);

/** For one definition on train bills: how many bills each include keyword matches (and how many
 *  it alone brings in, so dropping it loses them), and how many each exclude word takes off, with
 *  a few titles each. A keyword that matches nothing says so. */
export function keywordTable(rows: ScoredBill[], verdict: (r: ScoredBill) => Verdict | undefined, def: { include_keywords: string[]; exclude_keywords?: string[] }, examples = 3) {
  const train = rows.filter((r) => r.split === "train");
  const has = (list: string[] | undefined, k: string) => !!list?.some((x) => same(x, k));
  const include = def.include_keywords.map((k) => {
    const hit = train.filter((r) => has(verdict(r)?.keywords, k));
    const alone = hit.filter((r) => verdict(r)!.keywords.length === 1);
    return { keyword: k, bills: hit.length, only_this_keyword: alone.length, titles: titles(hit, examples) };
  });
  const exclude = (def.exclude_keywords ?? []).map((k) => {
    const hit = train.filter((r) => has(verdict(r)?.excluded_by, k));
    return { keyword: k, takes_off: hit.length, titles: titles(hit, examples) };
  });
  return { include, exclude };
}

/** A proposed definition against the current one, on train bills only (the held-out half stays
 *  unseen for measure_topic_definition): match counts, the bills it adds and drops, and its
 *  keyword table. */
export function preview(rows: ScoredBill[], def: { include_keywords: string[]; exclude_keywords?: string[] }, perGroup: number) {
  const train = rows.filter((r) => r.split === "train" && r.proposed);
  const p = (r: ScoredBill) => r.proposed as Verdict;
  const added = train.filter((r) => !r.current.match && p(r).match);
  const dropped = train.filter((r) => r.current.match && !p(r).match);
  const pick = (list: ScoredBill[], v: (r: ScoredBill) => Verdict) =>
    [...list].sort(byMix).slice(0, perGroup).map((r) => ({ ...row(r, false), keywords: v(r).keywords.length ? v(r).keywords : undefined, excluded_by: v(r).excluded_by.length ? v(r).excluded_by : undefined }));
  return {
    counts: {
      train: train.length,
      matched_now: train.filter((r) => r.current.match).length,
      matched_proposed: train.filter((r) => p(r).match).length,
      added: added.length,
      dropped: dropped.length,
      matched_now_all_bills: rows.filter((r) => r.current.match).length,
      matched_proposed_all_bills: rows.filter((r) => r.proposed?.match).length,
    },
    added: pick(added, p),
    dropped: pick(dropped, p),
    keywords: keywordTable(rows, (r) => r.proposed, def),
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

/** The scores' identity: topic, jurisdiction, proposal and the whole govbot.yml. */
function cacheKey(topic: string, code: string, proposal?: Definition): string {
  let config = "";
  try {
    config = readFileSync(workspace.configPath(), "utf8");
  } catch {
    // no govbot.yml: the CLI will say so
  }
  return createHash("sha256").update(JSON.stringify([topic, code, proposal ?? null, config])).digest("hex").slice(0, 24);
}

function cacheFile(topic: string, code: string, proposal?: Definition): string | null {
  const dir = cacheDir();
  return dir ? join(dir, `${cacheKey(topic, code, proposal)}.jsonl`) : null;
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

/** Scoring still running when a call's wait ran out: the call says so and is made again. */
export interface Pending {
  pending: { elapsedMs: number; bills: number | null };
}
type Scores = ScoredBill[] | { problem: string } | Pending;

/** One scoring run, kept by its cache key so a call made again while it runs waits for the same
 *  run instead of starting another (each would take minutes of CPU). */
interface Job {
  /** Aborting it kills the CLI. */
  abort: AbortController;
  started: number;
  bills: number | null;
  result?: ScoredBill[] | { problem: string };
  promise: Promise<ScoredBill[] | { problem: string }>;
}
const jobs = new Map<string, Job>();

/** The run in progress for a topic and state (each takes minutes of CPU, so a laptop gets one):
 *  a proposal that differs from it ends it. Its key into `jobs`. */
const running = new Map<string, string>();

/** Stop the run in progress for a group, if any, and forget it. It answers any call still
 *  waiting on it with `SUPERSEDED`. */
function cancelRun(group: string): void {
  const key = running.get(group);
  running.delete(group);
  const job = key === undefined ? undefined : jobs.get(key);
  if (key === undefined || !job || job.result) return;
  jobs.delete(key);
  job.abort.abort();
}

const SUPERSEDED = "A newer proposal for this topic and state replaced this one while it was scoring. Use the newer proposal's result.";

/** How long one call waits for scoring before answering "still scoring". Under the 60 s that
 *  some clients give a tool call however much progress it sends (Claude Code with
 *  MCP_TOOL_TIMEOUT=60000 does): a whole state takes minutes, and a call that timed out left
 *  Claude to count the bills some other way. */
export function waitMs(): number {
  const v = Number(process.env.GOVBOT_TUNE_WAIT_MS);
  return process.env.GOVBOT_TUNE_WAIT_MS && Number.isFinite(v) && v >= 0 ? v : 40_000;
}

/** Score every bill of the jurisdiction (from `govbot query catalog`, which is cached) for the
 *  topic, and for `proposal` too if given. If the call's wait runs out, the run goes on in this
 *  server and the next call with the same arguments picks it up. */
async function score(topic: string, code: string, proposal?: Definition, send?: SendProgress): Promise<Scores> {
  const cached = cacheFile(topic, code, proposal);
  if (cached && existsSync(cached) && Date.now() - statSync(cached).mtimeMs < CACHE_MS) {
    return parseScores(readFileSync(cached, "utf8"));
  }
  const key = cacheKey(topic, code, proposal);
  const group = JSON.stringify([workspace.workspacePath(), topic, code]);
  let job = jobs.get(key);
  if (!job) {
    // One run per topic and state: this proposal replaces whatever else is scoring them.
    cancelRun(group);
    const fresh: Job = { abort: new AbortController(), started: Date.now(), bills: null, promise: Promise.resolve({ problem: "" }) };
    fresh.promise = runScore(topic, code, proposal, cached, (n) => (fresh.bills = n), fresh.abort.signal)
      .catch((error: unknown) => ({ problem: error instanceof Error ? error.message : String(error) }))
      .then((scored) => {
        // A run that was replaced says so, whatever the killed CLI left to report.
        const result = fresh.abort.signal.aborted ? { problem: SUPERSEDED } : scored;
        fresh.result = result;
        if (fresh.abort.signal.aborted) return result;
        if (running.get(group) === key) running.delete(group);
        // Scores in the cache file are read from there; without one they are kept here as long
        // as the file would be. A failure is kept until a call has reported it.
        if (!("problem" in result) && cached && existsSync(cached)) jobs.delete(key);
        else setTimeout(() => jobs.get(key) === fresh && jobs.delete(key), CACHE_MS).unref();
        return result;
      });
    jobs.set(key, fresh);
    running.set(group, key);
    job = fresh;
  }
  const current = job;
  /** A failure is said once; the call after that tries afresh. */
  const reported = (result: ScoredBill[] | { problem: string }) => {
    if ("problem" in result && jobs.get(key) === current) jobs.delete(key);
    return result;
  };
  if (current.result) return reported(current.result);
  const progress = send ? trackScore(`Scoring ${code} bills for ${topic}${proposal ? " (now and proposed)" : ""}`, send) : undefined;
  let timer: NodeJS.Timeout | undefined;
  const waited = new Promise<null>((resolve) => (timer = setTimeout(() => resolve(null), waitMs())));
  try {
    const result = await Promise.race([current.promise, waited]);
    return result ? reported(result) : { pending: { elapsedMs: Date.now() - current.started, bills: current.bills } };
  } finally {
    clearTimeout(timer);
    progress?.stop();
  }
}

/** What a call says while scoring still runs: call again, and nothing else. */
export function stillScoring(tool: string, topic: string, code: string, p: Pending["pending"]): ToolOutput {
  const what = p.bills === null ? `${code} bills` : `${p.bills} ${code} bills`;
  return {
    text: [
      `Still scoring ${what} for ${topic} (${formatElapsed(p.elapsedMs)} so far). A whole state can take several minutes on this computer; the scoring keeps going between calls.`,
      `Tell the person it is still scoring, then call ${tool} again with the same arguments for the result. Don't count, score or filter the bills any other way (no Python or other script).`,
    ].join("\n"),
    data: { still_scoring: true, elapsed_ms: p.elapsedMs, bills: p.bills },
  };
}

/** The run itself: read the catalog, score it, keep the scores in the cache file. */
async function runScore(topic: string, code: string, proposal: Definition | undefined, cached: string | null, counted: (n: number) => void, signal: AbortSignal): Promise<ScoredBill[] | { problem: string }> {
  const cwd = workspace.workspacePath();
  let bills: unknown[];
  try {
    const catalog = await govbot.runJson<{ bills?: unknown[] }>(["query", "catalog", "--jurisdiction", code, "--govbot-dir", workspace.dataPath()], { cwd, timeoutMs: 300_000, signal });
    bills = catalog.bills ?? [];
  } catch (error) {
    if (error instanceof govbot.GovbotError) return { problem: `Reading ${code} failed.\n\n${error.detail ?? error.message}` };
    throw error;
  }
  if (!bills.length) return { problem: `No ${code} bills on this computer. Clone it first with clone_government_data.` };
  counted(bills.length);
  let dir: string | undefined;
  const args = ["issues", "--score", topic, "--govbot-dir", workspace.dataPath()];
  try {
    if (proposal) {
      dir = mkdtempSync(join(tmpdir(), "govbot-proposal-"));
      writeFileSync(join(dir, "proposal.json"), JSON.stringify(proposal));
      args.push("--with", join(dir, "proposal.json"));
    }
    const stdin = bills.map((b) => JSON.stringify(b)).join("\n");
    const scored = await govbot.run(args, { cwd, stdin, timeoutMs: 1_800_000, signal });
    if (scored.code !== 0) return { problem: scored.stderr.trim() || "Scoring failed." };
    const rows = parseScores(scored.stdout);
    // A run that was replaced while it ended writes nothing: only a finished run is kept.
    if (cached && !signal.aborted) {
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

/** Claude Code has a shell, and reached for Python to count and filter bills; a person's
 *  computer may have none. Every count it needs is in these tools' output. */
export const NO_SCRIPTS =
  "Everything you need to count or compare is in this output: don't run Python, Node, jq or any " +
  "other script or interpreter to count or filter bills (the person's computer may not have them). " +
  "For other counts, call preview_topic_definition.";

/** `govbot issues --show`, as much of it as the sample needs. */
interface Shown {
  slug: string;
  definition: Definition;
  tuned?: boolean;
  builtin?: { definition: Definition } | null;
  history?: { n?: number; at?: string; action?: string }[];
}

/** The topic for the sample: its definition and whether it was changed here, with the history
 *  cut to when and what (a changelog entry carries its evidence, which can be large). */
export function brief(shown: Shown) {
  const history = shown.history ?? [];
  return {
    slug: shown.slug,
    definition: shown.definition,
    builtin: !!shown.builtin,
    tuned: !!shown.tuned,
    changes: history.length,
    recent_changes: history.slice(-5).map((e) => ({ n: e.n, at: e.at, action: e.action })),
  };
}

const RULES =
  "Judge only whether each bill is about the topic, never whether it is good or bad for it: a bill " +
  "that cuts housing funds is as much about housing as one that adds them.";

// ---------------------------------------------------------------------------

export const sampleSchema = {
  topic: topicArg,
  jurisdiction: jurisdictionArg,
  per_group: z.number().int().min(5).max(40).optional().describe("Bills per group (default 15)."),
};

export async function sampleTopicBills(args: { topic: string; jurisdiction: string; per_group?: number }, send?: SendProgress): Promise<ToolOutput> {
  if (!workspace.exists()) return { isError: true, text: "No workspace yet. Run setup_workspace first." };
  const code = await oneJurisdiction(args.jurisdiction);
  if (typeof code !== "string") return { isError: true, text: code.problem };
  let shown: Shown;
  try {
    shown = await govbot.runJson<Shown>(["issues", "--show", args.topic], { cwd: workspace.workspacePath(), timeoutMs: 30_000 });
  } catch (error) {
    if (error instanceof govbot.GovbotError) return { isError: true, text: [error.message, error.detail ?? ""].filter(Boolean).join("\n\n") };
    throw error;
  }
  const rows = await score(args.topic, code, undefined, send);
  if ("pending" in rows) return stillScoring("sample_topic_bills", args.topic, code, rows.pending);
  if (!Array.isArray(rows)) return { isError: true, text: rows.problem };
  const sample = pickSample(rows, args.per_group ?? 15);
  const topic = brief(shown);
  const keywords = keywordTable(rows, (r) => r.current, topic.definition);
  return {
    text: [
      `${args.topic} in ${code}: ${sample.counts.matched_all} of ${sample.counts.bills} bills match now. Below are train-side bills only; the held-out half is kept for measure_topic_definition.`,
      "",
      "Judge each one: is it about the topic? Name the false positives and the bills it misses, with a one-line reason each, then propose a new definition. Check it with preview_topic_definition, then call measure_topic_definition.",
      "`keywords` gives, for train bills, how many each keyword matches (and how many only it matches) and how many each exclude word takes off.",
      RULES,
      NO_SCRIPTS,
      "",
      JSON.stringify({ topic, sample, keywords }, null, 1),
    ].join("\n"),
    data: { topic, sample, keywords },
  };
}

export const previewSchema = {
  topic: topicArg,
  jurisdiction: jurisdictionArg,
  definition: definitionSchema.describe("The proposed definition, in full."),
  per_group: z.number().int().min(5).max(40).optional().describe("Bills to list as added and as dropped (default 15)."),
};

export async function previewTopicDefinition(args: { topic: string; jurisdiction: string; definition: Definition; per_group?: number }, send?: SendProgress): Promise<ToolOutput> {
  if (!workspace.exists()) return { isError: true, text: "No workspace yet. Run setup_workspace first." };
  const code = await oneJurisdiction(args.jurisdiction);
  if (typeof code !== "string") return { isError: true, text: code.problem };
  // Same scores as measure_topic_definition with this definition (and the same cache), so
  // measuring it next costs nothing more.
  const rows = await score(args.topic, code, args.definition, send);
  if ("pending" in rows) return stillScoring("preview_topic_definition", args.topic, code, rows.pending);
  if (!Array.isArray(rows)) return { isError: true, text: rows.problem };
  const p = preview(rows, args.definition, args.per_group ?? 15);
  const silent = p.keywords.include.filter((k) => k.bills === 0).map((k) => k.keyword);
  return {
    text: [
      `${args.topic} in ${code}, on ${p.counts.train} train-side bills: ${p.counts.matched_now} match now, ${p.counts.matched_proposed} with the proposal (+${p.counts.added} added, -${p.counts.dropped} dropped). Whole state: ${p.counts.matched_now_all_bills} now, ${p.counts.matched_proposed_all_bills} proposed.`,
      ...(silent.length ? [`These keywords match no train-side bill: ${silent.join(", ")}.`] : []),
      "",
      "Judge the added and dropped bills. Change the definition and preview again as often as you need (these are train bills, so that is fair), then call measure_topic_definition with the one you settle on.",
      RULES,
      NO_SCRIPTS,
      "",
      JSON.stringify(p, null, 1),
    ].join("\n"),
    data: p,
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

export async function measureTopicDefinition(args: { topic: string; jurisdiction: string; definition: Definition; labels?: Label[]; per_group?: number }, send?: SendProgress): Promise<ToolOutput> {
  if (!workspace.exists()) return { isError: true, text: "No workspace yet. Run setup_workspace first." };
  const code = await oneJurisdiction(args.jurisdiction);
  if (typeof code !== "string") return { isError: true, text: code.problem };
  const rows = await score(args.topic, code, args.definition, send);
  if ("pending" in rows) return stillScoring("measure_topic_definition", args.topic, code, rows.pending);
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
