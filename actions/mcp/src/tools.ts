/**
 * The tool surface.
 *
 * Five tools. The names and descriptions here are shown to the person in Claude
 * Desktop when it asks permission to run something, so they are written to be
 * read by someone who has never heard of govbot — and every claim they make is
 * literally true of what the tool does.
 */

import { existsSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";
import { z } from "zod";
import * as govbot from "./govbot.js";
import * as updates from "./updates.js";
import { SERVER_VERSION } from "./version.js";
import * as workspace from "./workspace.js";
import { formatElapsed, trackClone, trackTag, type SendProgress } from "./progress.js";

/** What a tool hands back: text for the model, plus the structured payload. */
export interface ToolOutput {
  text: string;
  data?: unknown;
  isError?: boolean;
}

const LOOKUP_LINKS = [
  "State legislators and districts: https://openstates.org/find_your_legislator/",
  "Members of Congress: https://www.congress.gov/members/find-your-member",
].join("\n");

/**
 * Update notices for the installed versions, from whatever the background
 * check already knows. Never waits on the network.
 */
function currentNotices(cli: string | null): string[] {
  return updates.updateNotices(noticeInput(cli));
}

/** The installed-versions and update-status block both status tools end with. */
function currentVersionStatus(cli: string | null): string {
  return updates.versionStatus(noticeInput(cli));
}

function noticeInput(cli: string | null): updates.NoticeInput {
  return {
    bundle: SERVER_VERSION,
    cli,
    cliBundled: govbot.usingBundledBinary(),
    state: updates.currentUpdateState(),
  };
}

// ---------------------------------------------------------------------------
// setup_workspace
// ---------------------------------------------------------------------------

export const setupWorkspaceSchema = {};

export async function setupWorkspace(): Promise<ToolOutput> {
  const result = await workspace.ensure();
  const config = await workspace.readConfig();
  const cli = await govbot.version();

  const lines = [
    result.created
      ? `Created a workspace at ${result.path}`
      : `Workspace is at ${result.path}`,
    "",
    "This folder belongs to the person using it. It holds their govbot.yml, the",
    "legislation cloned so far, and the topic scores. Nothing in it is sent anywhere.",
  ];
  if (result.isGitRepo) {
    lines.push("It is a git repository, so it can be published to GitHub as-is.");
  }
  lines.push(
    "",
    `Jurisdictions tracked: ${config.repos.length ? config.repos.join(", ") : "none yet"}`,
    `Topics defined: ${Object.keys(config.tags).length ? Object.keys(config.tags).join(", ") : "none yet"}`,
    `govbot CLI: ${cli ?? "NOT FOUND — the other tools will not work until it is installed"}`,
  );

  // Same block as check_local_data, so "is govbot up to date?" gets the same
  // answer whichever of the two Claude calls.
  const notices = currentNotices(cli);
  lines.push("", currentVersionStatus(cli));

  return {
    text: lines.join("\n"),
    data: {
      ...result,
      repos: config.repos,
      tags: Object.keys(config.tags),
      cli,
      server: SERVER_VERSION,
      updates: notices,
    },
  };
}

// ---------------------------------------------------------------------------
// check_local_data
// ---------------------------------------------------------------------------

export const checkLocalDataSchema = {
  jurisdictions: z
    .array(z.string())
    .optional()
    .describe(
      "Jurisdictions to report on, as locale codes (`il`, `usa`) or Open Civic Data ids. Omit for everything already cloned.",
    ),
};

export async function checkLocalData(args: {
  jurisdictions?: string[];
}): Promise<ToolOutput> {
  // Read-only: no workspace.ensure(). A missing workspace is the first-run case below.
  const config = await workspace.readConfig();

  const cli = await govbot.version();
  if (!cli) {
    return {
      isError: true,
      text:
        (govbot.usingBundledBinary()
          ? "The govbot command-line tool built into this extension did not start, so there is no local data to read.\n\n"
          : "The govbot command-line tool is not installed, so there is no local data to read.\n\n") +
        `${repairAdvice("Install it with")}\n\n${currentVersionStatus(null)}`,
    };
  }

  const args_ = ["query", "coverage", "--govbot-dir", workspace.dataPath()];
  for (const jurisdiction of args.jurisdictions ?? []) {
    args_.push("--jurisdiction", jurisdiction);
  }

  // Always appended, not only when there is an update: people ask "is my
  // govbot up to date?" and Claude may answer from this tool alone. Computed
  // before the query: a CLI too old to know `query coverage` lands in the
  // "outdated" failure branch below, and that is exactly when the person needs
  // to be told the CLI is out of date.
  const versionText = `\n\n${currentVersionStatus(cli)}`;

  let response: QueryResponse;
  try {
    response = await govbot.runJson<QueryResponse>(args_, {
      cwd: workspace.readCwd(),
    });
  } catch (error) {
    const detail =
      error instanceof govbot.GovbotError
        ? [error.message, error.detail ?? ""].filter(Boolean).join("\n")
        : String(error);
    const cloned = clonedLocales();
    const kind = classifyCoverageFailure(detail);

    // Nothing cloned yet is the normal first-run state, not a failure.
    if (kind === "first-run") {
      return {
        text:
          "No government data has been cloned to this computer yet.\n\n" +
          "Ask which state the person lives in, then use clone_government_data. " +
          "For Congress, clone `usa` as well.\n\n" +
          `Workspace: ${workspace.workspacePath()}\n` +
          (error instanceof govbot.GovbotError && error.detail ? `\n${error.detail}` : "") +
          versionText,
        data: { cloned: [], workspace: workspace.workspacePath() },
      };
    }

    // Anything else is a problem with the request or the tool, not missing data.
    // Saying "nothing is cloned" here sends Claude off to re-clone gigabytes that
    // are already on disk and that would not fix the problem anyway.
    const clonedLine = `Cloned here: ${cloned.length ? cloned.join(", ") : "nothing yet"}.`;
    if (kind === "bad-jurisdiction") {
      return {
        isError: true,
        text:
          `${detail}\n\n` +
          "That jurisdiction name was not recognised; use a locale code instead.\n" +
          clonedLine +
          versionText,
        data: { cloned, workspace: workspace.workspacePath() },
      };
    }
    return {
      isError: true,
      text: describeToolFailure(kind, detail, cloned, cli) + versionText,
      data: { cloned, workspace: workspace.workspacePath() },
    };
  }

  return {
    text:
      describeCoverage(response, config, {
        requested: args.jurisdictions ?? [],
        cloned: clonedLocales(),
        reposDir: join(workspace.dataPath(), "repos"),
      }) + versionText,
    data: response,
  };
}

/**
 * How to get a working CLI. The installer can't replace the copy inside the
 * extension (it is found first), so a bundled CLI is fixed by reinstalling the
 * extension.
 */
function repairAdvice(lead: string): string {
  return govbot.usingBundledBinary()
    ? `Reinstall the extension: remove it in Claude Desktop → Settings → Desktop app → Extensions, then download ${updates.BUNDLE_URL} and double-click it.`
    : `${lead}:\n  ${updates.CLI_INSTALL_COMMAND}`;
}

type FailureKind = "first-run" | "bad-jurisdiction" | "outdated" | "timeout" | "tool-problem";

/**
 * Why a `govbot query` call failed, judged from the CLI's own message.
 *
 * Only the CLI's "nothing cloned" messages mean first run (`No cloned data at …`
 * when the repos folder is missing, `Nothing cloned at …` when it is empty). The
 * rest are not missing data, even if the repos folder happens to be empty too:
 * cloning would not make them go away.
 *
 * - `outdated`: clap rejected the subcommand, a flag or a value, so the CLI is older than
 *   this server. Only this one gets "update the tool" as the advice.
 * - `timeout`: our own kill after the deadline (see govbot.run). Reinstalling
 *   would not help; the data is fine and the call can be retried or narrowed.
 * - `tool-problem`: anything else (a crash, unreadable JSON). We show the CLI's
 *   message and offer reinstalling only as a fallback.
 */
export function classifyCoverageFailure(detail: string): FailureKind {
  if (/No cloned data at|Nothing cloned at/.test(detail)) return "first-run";
  if (/Could not read .* as a jurisdiction/.test(detail)) return "bad-jurisdiction";
  // `invalid value`: the server only sends values it knows, so an older CLI is rejecting
  // a newer one (`query passages`).
  if (/unrecognized subcommand|unexpected argument|invalid value '/.test(detail)) return "outdated";
  if (/did not finish within/.test(detail)) return "timeout";
  return "tool-problem";
}

/**
 * The message for a failure that is not about missing data. Shared by
 * check_local_data and query so an old or stuck CLI reads the same in both.
 */
function describeToolFailure(
  kind: "outdated" | "timeout" | "tool-problem",
  detail: string,
  cloned: string[],
  cli?: string,
): string {
  const tool = cli ? `The govbot command-line tool (${cli})` : "The govbot command-line tool";
  const stillThere = cloned.length
    ? "The data on this computer is still there. Don't re-clone; that would not fix this.\n"
    : "";
  const clonedLine = `Cloned here: ${cloned.length ? cloned.join(", ") : "nothing yet"}.`;

  if (kind === "timeout") {
    return (
      `${tool} took too long and was stopped:\n${detail}\n\n` +
      stillThere +
      clonedLine +
      "\n\nTry again, or narrow the request (fewer jurisdictions, a session, a lower limit)."
    );
  }
  if (kind === "outdated") {
    return (
      `${tool} is older than this connector and does not understand the request:\n${detail}\n\n` +
      stillThere +
      clonedLine +
      `\n\n${repairAdvice("Update it by reinstalling")}`
    );
  }
  return (
    `${tool} failed:\n${detail}\n\n` +
    stillThere +
    clonedLine +
    `\n\n${repairAdvice("If this keeps happening, reinstalling the tool may help")}`
  );
}

/**
 * Locales cloned into this workspace, read straight from disk so it is right
 * even when the CLI is not. Mirrors `get_available_locales` in
 * actions/govbot/src/git.rs; keep the two in step:
 *
 * - Only git repositories count. An interrupted clone leaves a plain folder
 *   behind, and the CLI ignores it, so we do too. The CLI opens each folder
 *   with git2's `Repository::open` (no upward search); we approximate that as
 *   "has a `.git` entry" (folder, or file for worktrees/submodules) or "looks
 *   like a bare repo" (`HEAD` + `objects` + `refs`).
 * - Symlinks are followed (Rust's `path.is_dir()` does; `Dirent.isDirectory()`
 *   does not, hence `statSync`).
 * - A folder's locale is `folderLocale`: the old one repo per place, or a session's
 *   own repo (`usa-119`).
 *
 * Empty when the folder does not exist.
 */
export function clonedLocales(reposDir = join(workspace.dataPath(), "repos")): string[] {
  const suffix = repoSuffix(process.env.GOVBOT_REPO_URL_TEMPLATE);
  let names: string[];
  try {
    names = readdirSync(reposDir);
  } catch {
    return [];
  }
  const locales = new Set<string>();
  for (const name of names) {
    const path = join(reposDir, name);
    if (!isDirectory(path) || !isGitRepo(path)) continue;
    const locale = folderLocale(name, suffix);
    if (locale) locales.add(locale);
  }
  return [...locales].sort();
}

/**
 * Which place a folder under `repos/` holds, or null. The CLI's order: the template's
 * suffix, then a repo it lists for a known place (`il-legislation`, `il-104th`,
 * `usa-119`), then the legacy `-data-pipeline`. The CLI reads its own list
 * (`locale_for_folder`); here it is the pattern every entry follows, a known place and
 * `legislation` or a session starting with a digit, so this server needs no copy of the
 * list. The CLI it runs still has to know a session to read it (`describeCoverage`).
 */
export function folderLocale(name: string, suffix: string): string | null {
  if (suffix && name.endsWith(suffix)) return name.slice(0, -suffix.length);
  const listed = /^([a-z]+)-(?:[0-9]|legislation$)/.exec(name);
  if (listed && VALID_LOCALES.has(listed[1]!)) return listed[1]!;
  if (name.endsWith("-data-pipeline")) return name.slice(0, -"-data-pipeline".length);
  return null;
}

/** `extract_repo_suffix` in git.rs: what follows `{locale}` in the repo name. */
function repoSuffix(template: string | undefined): string {
  if (!template) return "-legislation";
  let name = template.slice(template.lastIndexOf("/") + 1);
  const git = name.lastIndexOf(".git");
  if (git !== -1) name = name.slice(0, git);
  const at = name.indexOf("{locale}");
  return at === -1 ? "-legislation" : name.slice(at + "{locale}".length);
}

function isDirectory(path: string): boolean {
  try {
    return statSync(path).isDirectory(); // follows symlinks; a dangling one throws
  } catch {
    return false;
  }
}

function isGitRepo(path: string): boolean {
  if (existsSync(join(path, ".git"))) return true;
  return ["HEAD", "objects", "refs"].every((entry) => existsSync(join(path, entry)));
}

// ---------------------------------------------------------------------------
// clone_government_data
// ---------------------------------------------------------------------------

export const cloneSchema = {
  jurisdictions: z
    .array(z.string())
    .min(1)
    .describe(
      "Jurisdictions to clone, as locale codes: two-letter state codes (`il`, `wy`), `usa` for Congress, or `dc`, `pr`, `gu`, `vi`, `mp`.",
    ),
};

export async function clone(
  args: { jurisdictions: string[] },
  sendProgress?: SendProgress,
): Promise<ToolOutput> {
  await workspace.ensure();

  const resolved = resolveLocales(args.jurisdictions);
  if ("problem" in resolved) return { isError: true, text: resolved.problem };
  const locales = resolved.codes;
  const started = Date.now();
  const progress = sendProgress ? trackClone(locales, sendProgress) : undefined;
  const result = await govbot
    .run(["clone", ...locales, "--govbot-dir", workspace.dataPath()], {
      cwd: workspace.workspacePath(),
      onProgress: progress?.stderr,
    })
    .finally(() => progress?.stop());
  const took = formatElapsed(Date.now() - started);

  if (result.code !== 0) {
    return {
      isError: true,
      text:
        `Cloning failed for: ${locales.join(", ")} (after ${took})\n\n` +
        (result.stderr.trim() || `Exit code ${result.code}`),
    };
  }

  try {
    await workspace.addRepos(locales);
  } catch (error) {
    // The data is on disk and usable either way; only the record in govbot.yml
    // is missing, and the person's file is left exactly as it was.
    if (!(error instanceof workspace.ConfigError)) throw error;
    return {
      isError: true,
      text:
        `Cloned ${locales.join(", ")} into ${workspace.dataPath()}, but did not add ` +
        `them to govbot.yml.\n\n${error.message}`,
    };
  }

  return {
    text:
      `Cloned ${locales.join(", ")} into ${workspace.dataPath()} in ${took}.\n\n` +
      "This is public data from git repositories — no account, no API key, and no\n" +
      "record of the request anywhere but this computer.\n\n" +
      result.stderr.trim(),
    data: { cloned: locales },
  };
}

// ---------------------------------------------------------------------------
// save_my_values
// ---------------------------------------------------------------------------

const tagSchema = z.object({
  name: z
    .string()
    .describe("A short name for the topic, e.g. 'renter protections'."),
  description: z
    .string()
    .describe("What this topic covers. Embedded and compared against every bill."),
  examples: z
    .array(z.string())
    .optional()
    .describe("Two or three sentences describing bills that should match."),
  negative_examples: z
    .array(z.string())
    .optional()
    .describe(
      "Bills on this subject but on the other side of it. This is what turns a subject into a position — include them whenever the person expressed a direction, not just an interest.",
    ),
  include_keywords: z
    .array(z.string())
    .optional()
    .describe(
      "Distinctive terms. Keep this tight: one keyword hit alone lifts a bill to the threshold, so a loose list turns semantic matching into keyword matching.",
    ),
  exclude_keywords: z
    .array(z.string())
    .optional()
    .describe("Terms that disqualify a bill from this topic."),
  threshold: z
    .number()
    .min(0)
    .max(1)
    .optional()
    .describe(
      "Score a bill must reach. Use 0.72 with no negative_examples, or 0.55 with them — negative examples lower every score by about 0.17, so 0.72 alongside them matches nothing.",
    ),
});

export const saveValuesSchema = {
  presets: z
    .array(z.string())
    .optional()
    .describe(
      "Built-in topics to save as they are, by name: housing, schools, policing, climate, taxes, health, transit, guns, abortion, immigration, labor, voting, lgbtq (LGBTQ rights), government (government operations: permits, licensing, public records, procurement, ethics), technology (technology and AI). They are the same definitions Govbot Desktop's issue chips use, with the keywords that make them find bills. Use these for those fifteen and `topics` for anything else.",
    ),
  topics: z.array(tagSchema).optional().describe("The topics to save."),
  remove: z
    .array(z.string())
    .optional()
    .describe(
      "Names of saved topics to delete, for when the person drops something they cared about. Matched ignoring case; names that are not saved are reported, not an error. Give `topics`, `remove`, or both.",
    ),
};

export async function saveValues(args: {
  presets?: string[];
  topics?: z.infer<typeof tagSchema>[];
  remove?: string[];
}): Promise<ToolOutput> {
  const topics = args.topics ?? [];
  const remove = args.remove ?? [];
  const presets = args.presets ?? [];
  if (!topics.length && !remove.length && !presets.length) {
    return {
      isError: true,
      text: "Nothing to do: give `presets` or `topics` to save, `remove` to delete saved topics, or any of them.",
    };
  }
  // A name in both lists is ambiguous (save it, or drop it?), so ask rather than guess.
  const clash = remove.filter((r) => topics.some((t) => t.name.toLowerCase() === r.trim().toLowerCase()));
  if (clash.length) {
    return {
      isError: true,
      text: `Nothing changed. ${clash.join(", ")} is in both \`topics\` and \`remove\`. Send it in only one.`,
    };
  }
  await workspace.ensure();

  const tags: Record<string, workspace.TagDefinition> = {};
  const warnings: string[] = [];

  // The fifteen built-in topics are written by the CLI, so Desktop and Claude save the same text.
  let presetResult: { added: string[]; existing: string[]; unknown: string[] } | undefined;
  if (presets.length) {
    try {
      presetResult = await govbot.runJson(["issues", "--add", presets.join(",")], { cwd: workspace.workspacePath(), timeoutMs: 30_000 });
    } catch (error) {
      if (error instanceof govbot.GovbotError) {
        return { isError: true, text: [error.message, error.detail ?? ""].filter(Boolean).join("\n\n") };
      }
      throw error;
    }
    if (presetResult?.unknown.length) {
      warnings.push(`Not built-in topics: ${presetResult.unknown.join(", ")}. Define them with \`topics\`.`);
    }
  }

  for (const topic of topics) {
    const { name, ...definition } = topic;
    // Thresholds are not interchangeable. Negative examples subtract roughly 0.17
    // from every score, measured against real bills, so 0.72 with them present is
    // unreachable and the topic silently matches nothing.
    const hasNegatives = Boolean(definition.negative_examples?.length);
    if (definition.threshold === undefined) {
      definition.threshold = hasNegatives ? 0.55 : 0.72;
    } else if (hasNegatives && definition.threshold > 0.6) {
      warnings.push(
        `"${name}" has negative_examples and a threshold of ${definition.threshold}. ` +
          "Negative examples lower every score by roughly 0.17, so this topic would " +
          "match nothing. Lowered it to 0.55.",
      );
      definition.threshold = 0.55;
    }
    if (!definition.include_keywords?.length) {
      warnings.push(
        `"${name}" has no include_keywords. Bill titles are terse enough that the ` +
          "embedding alone barely separates on-topic from off-topic, so this topic " +
          "will match unreliably. Add a few distinctive terms.",
      );
    }
    tags[name] = definition as workspace.TagDefinition;
  }

  let saved: string[];
  let removal: Awaited<ReturnType<typeof workspace.removeTags>> | undefined;
  try {
    // Remove first so a failure on a malformed file leaves nothing half-done.
    if (remove.length) removal = await workspace.removeTags(remove);
    saved = Object.keys(tags).length
      ? await workspace.saveTags(tags)
      : removal
        ? removal.remaining
        : Object.keys((await workspace.readConfig()).tags);
  } catch (error) {
    if (!(error instanceof workspace.ConfigError)) throw error;
    return {
      isError: true,
      text: `Did not ${remove.length ? "change" : "save"} ${[...Object.keys(tags), ...remove].join(", ")}.\n\n${error.message}`,
    };
  }

  const lines: string[] = [];
  if (presetResult?.added.length) {
    lines.push(`Saved built-in topic(s) ${presetResult.added.join(", ")} to ${workspace.configPath()}.`);
  }
  if (presetResult?.existing.length) {
    lines.push(`Already defined, left as written: ${presetResult.existing.join(", ")}.`);
  }
  if (Object.keys(tags).length) {
    lines.push(`Saved ${Object.keys(tags).length} topic(s) to ${workspace.configPath()}.`);
  }
  if (removal?.removed.length) {
    lines.push(
      `Removed ${removal.removed.join(", ")} from ${workspace.configPath()}. Bills already scored for ` +
        "it are no longer shown: query refuses a removed topic. The old score files stay on disk, unused.",
    );
  }
  if (removal?.notFound.length) {
    lines.push(`Not saved, so nothing to remove: ${removal.notFound.join(", ")}.`);
  }
  lines.push(`All topics now defined: ${saved.length ? saved.join(", ") : "none"}`);

  return {
    text: [
      ...lines,
      "",
      ...(warnings.length ? ["Worth flagging:", ...warnings.map((w) => `  - ${w}`), ""] : []),
      ...(Object.keys(tags).length || presetResult?.added.length ? ["Run tag_with_local_ai next to score bills against these.", ""] : []),
      "This file is plain YAML the person can open and edit. Show them what you changed.",
    ].join("\n"),
    data: {
      saved,
      removed: removal?.removed ?? [],
      not_found: removal?.notFound ?? [],
      warnings,
      path: workspace.configPath(),
    },
  };
}

// ---------------------------------------------------------------------------
// tag_with_local_ai
// ---------------------------------------------------------------------------

export const tagSchemaInput = {
  jurisdictions: z
    .array(z.string())
    .optional()
    .describe("Jurisdictions to score. Omit for everything cloned."),
  limit: z
    .number()
    .int()
    .positive()
    .optional()
    .describe(
      "Log entries to read per jurisdiction (default 400). Each bill has one or more, so this is an upper bound on the bills scored, and the default covers only part of a large state. Scoring runs at about 25 bills per second, so keep this in the hundreds for an interactive answer. To search every bill, use `query` with `text` instead.",
    ),
};

export async function tagWithLocalAi(
  args: { jurisdictions?: string[]; limit?: number },
  sendProgress?: SendProgress,
): Promise<ToolOutput> {
  await workspace.ensure();

  const config = await workspace.readConfig();
  if (!Object.keys(config.tags).length) {
    return {
      isError: true,
      text:
        "No topics are defined yet, so there is nothing to score against.\n" +
        "Use save_my_values first.",
    };
  }

  const logsArgs = [
    "logs",
    "--govbot-dir",
    workspace.dataPath(),
    "--join",
    "bill",
    "--filter",
    "none",
    "--limit",
    String(args.limit ?? 400),
  ];
  if (args.jurisdictions?.length) {
    const resolved = resolveLocales(args.jurisdictions);
    if ("problem" in resolved) return { isError: true, text: resolved.problem };
    logsArgs.push("--repos", resolved.codes.join(","));
  }

  const logs = await govbot.run(logsArgs, { cwd: workspace.workspacePath() });
  if (logs.code !== 0) {
    return {
      isError: true,
      text: `Reading legislation failed.\n\n${logs.stderr.trim()}`,
    };
  }
  if (!logs.stdout.trim()) {
    return {
      isError: true,
      text:
        "No legislation found to score. Clone a jurisdiction first with " +
        "clone_government_data.",
    };
  }

  // `govbot tag` reads govbot.yml from the working directory and writes tag files
  // beside it, which is exactly what the workspace is for. Progress covers only
  // this run, the slow part (scoring, and the first-run model download); the
  // `govbot logs` read above is not covered.
  const started = Date.now();
  const progress = sendProgress ? trackTag(args.limit ?? 400, sendProgress) : undefined;
  const tagged = await govbot
    .run(["tag", "--overwrite"], {
      cwd: workspace.workspacePath(),
      stdin: logs.stdout,
      onProgress: progress?.stderr,
    })
    .finally(() => progress?.stop());
  const took = formatElapsed(Date.now() - started);

  if (tagged.code !== 0) {
    return {
      isError: true,
      text: `Tagging failed after ${took}.\n\n${tagged.stderr.trim()}`,
    };
  }

  const mode = detectTaggingMode(tagged.stderr);
  const matched = tagged.stdout.trim() ? tagged.stdout.trim().split("\n").length : 0;

  // How much of each jurisdiction this run actually looked at. Without it, "0
  // matched" after scoring 3% of a state reads as "no such bills exist".
  const scored = countScoredBills(logs.stdout);
  const totals = await billTotals(args.jurisdictions);
  const tagCoverage = describeTagCoverage(scored, totals);

  const lines = [
    ...tagCoverage.lines,
    "",
    `Scored bills against: ${Object.keys(config.tags).join(", ")}`,
    `${matched} bill records matched at least one topic.`,
    "",
  ];
  if (mode === "keyword") {
    lines.push(
      "IMPORTANT: this ran in keyword-only mode — the local AI model could not be",
      "loaded or downloaded, so bills were matched on keywords alone rather than",
      "meaning. Results will be noticeably worse. Say so when reporting them.",
      "",
    );
  } else {
    lines.push(
      "Scored with a local embedding model running on this computer. No bill text and",
      "no topic definition was sent anywhere.",
      "",
    );
  }
  lines.push(`Scoring took ${took}.`, "");
  lines.push("Use `query` with a `tag` to pull the highest-scoring bills.");

  return {
    text: lines.join("\n"),
    data: {
      mode,
      matched,
      topics: Object.keys(config.tags),
      coverage: tagCoverage.jurisdictions,
      partial: tagCoverage.partial,
    },
  };
}

/** Scoring speed measured with the local embedding model; used for time estimates. */
const BILLS_PER_SECOND = 25;

/**
 * Distinct bills per jurisdiction locale in `govbot logs --join bill` output.
 *
 * `--limit` caps log entries, not bills, and a bill usually has several entries
 * (400 Illinois entries were 384 bills; 20 Wyoming mock entries are 10). A bill is
 * keyed by session as well as identifier because identifiers restart each session:
 * Wyoming has an HB0002 in both 2025 and 2026, and `govbot tag` writes them to
 * different tag files.
 *
 * The locale and session come from the `sources.log` path, the same place
 * `govbot tag` reads them from, so the count matches what was tagged. A line with
 * no recognisable path is skipped: `govbot tag` files it under "unknown", which
 * no jurisdiction's results will ever include.
 */
export function countScoredBills(logsJsonl: string): Map<string, number> {
  const bills = new Map<string, Set<string>>();
  for (const line of logsJsonl.split("\n")) {
    if (!line.trim()) continue;
    let entry: { id?: unknown; sources?: { log?: unknown; bill?: unknown } };
    try {
      entry = JSON.parse(line);
    } catch {
      continue;
    }
    const path = String(entry.sources?.log ?? entry.sources?.bill ?? "");
    const match = path.match(/state:([^/]+)\/sessions\/([^/]+)\/bills\/([^/]+)\//);
    if (!match) continue;
    const [, locale, session, billDir] = match as unknown as [string, string, string, string];
    const id = typeof entry.id === "string" && entry.id ? entry.id : billDir;
    if (!bills.has(locale)) bills.set(locale, new Set());
    bills.get(locale)!.add(`${session}/${id}`);
  }
  return new Map([...bills].map(([locale, set]) => [locale, set.size]));
}

/**
 * Every jurisdiction's bill count, from the same `query coverage` that
 * check_local_data uses. `null` if it could not be read; the caller then says
 * the totals are unknown rather than guessing.
 */
async function billTotals(jurisdictions?: string[]): Promise<CoverageEntry[] | null> {
  const args = ["query", "coverage", "--govbot-dir", workspace.dataPath()];
  for (const jurisdiction of jurisdictions ?? []) {
    args.push("--jurisdiction", normalizeLocale(jurisdiction));
  }
  try {
    const response = await govbot.runJson<QueryResponse>(args, {
      cwd: workspace.workspacePath(),
    });
    return response.coverage ?? [];
  } catch {
    return null;
  }
}

export interface TagCoverage {
  jurisdiction: string;
  name: string;
  scored: number;
  /** `null` when the jurisdiction's bill count could not be read. */
  total: number | null;
}

/**
 * The lines that lead the tag_with_local_ai result: how many of each
 * jurisdiction's bills were scored, and — when that is not all of them — that the
 * rest are missing from topic results rather than non-matching.
 *
 * A partial run is the normal case: the default limit reads a few hundred log
 * entries per jurisdiction, and Illinois alone has about 12,800 bills. Partial
 * runs with matches are just as incomplete as ones without, so the warning does
 * not depend on the match count.
 */
export function describeTagCoverage(
  scored: Map<string, number>,
  totals: CoverageEntry[] | null,
): { lines: string[]; jurisdictions: TagCoverage[]; partial: boolean } {
  const jurisdictions: TagCoverage[] = [];
  const seen = new Set<string>();
  for (const entry of totals ?? []) {
    const locale = entry.jurisdiction.locale;
    seen.add(locale);
    jurisdictions.push({
      jurisdiction: locale,
      name: entry.jurisdiction.name ?? locale.toUpperCase(),
      scored: scored.get(locale) ?? 0,
      total: entry.bills,
    });
  }
  // Scored but absent from coverage: only if coverage failed or disagrees with
  // `logs` about what is cloned. Report it with an unknown total.
  for (const [locale, count] of scored) {
    if (seen.has(locale)) continue;
    jurisdictions.push({ jurisdiction: locale, name: locale.toUpperCase(), scored: count, total: null });
  }

  const lines: string[] = [];
  let reachable = 0;
  let partial = false;
  for (const j of jurisdictions) {
    if (j.total === null) {
      partial = true;
      lines.push(
        `${j.name}: scored ${fmt(j.scored)} bills, out of an unknown total. Treat this ` +
          "run as partial.",
      );
    } else if (j.total === 0) {
      lines.push(`${j.name}: no bills in the cloned data.`);
    } else if (j.scored >= j.total) {
      // `>=`: logs can name a bill whose metadata coverage did not count.
      lines.push(`${j.name}: scored all ${fmt(j.total)} bills.`);
    } else {
      partial = true;
      const rest = j.total - j.scored;
      let line =
        `${j.name}: scored ${fmt(j.scored)} of ${fmt(j.total)} bills (${percent(j.scored, j.total)}). ` +
        `The other ${fmt(rest)} were not checked, so they are missing from topic ` +
        "results, not non-matching.";
      if (j.scored === 0) {
        // `--limit` is per jurisdiction, so zero entries means its bills have no
        // log entries at all (the Guam mock is like this). Tagging reads log
        // entries, so no limit reaches these bills; only a text query does.
        line += " Its bills have no log entries, so a higher limit will not reach them.";
      } else {
        reachable += rest;
      }
      lines.push(line);
    }
  }

  if (partial) {
    // A lower bound: tagging scores every log entry, and most bills have several.
    const minutes = Math.max(1, Math.ceil(reachable / BILLS_PER_SECOND / 60));
    lines.push(
      "",
      "Zero or few matches from a partial run is not evidence that no such bills " +
        "exist, and `query` with this tag only ever returns bills from the scored part. " +
        "Use `query` with `text`, which searches every bill" +
        (reachable > 0
          ? `, or rerun with a higher limit (the unscored bills would take at least ${minutes} minute${minutes === 1 ? "" : "s"}).`
          : "."),
    );
  }

  return { lines, jurisdictions, partial };
}

function fmt(n: number): string {
  return n.toLocaleString("en-US");
}

/** Whole percent, but never "0%" for some bills or "100%" for not all of them. */
function percent(part: number, whole: number): string {
  const value = Math.floor((part / whole) * 100);
  if (value === 0 && part > 0) return "under 1%";
  return `${Math.min(value, 99)}%`;
}

/**
 * Which matching mode `govbot tag` actually used.
 *
 * The CLI falls back to keyword matching when the embedding model is missing and
 * says so only on stderr. Passing keyword results off as AI tagging would be a
 * quiet accuracy regression the person cannot see, so it is detected and reported.
 */
export function detectTaggingMode(stderr: string): "embedding" | "keyword" {
  return /keyword-based matching|Embedding files not available/i.test(stderr)
    ? "keyword"
    : "embedding";
}

// ---------------------------------------------------------------------------
// query
// ---------------------------------------------------------------------------

export const querySchema = {
  type: z
    .enum(["bills", "votes", "people", "coverage"])
    .describe(
      "bills: legislation. votes: roll calls. people: the names present in the data. coverage: what the data can and cannot answer.",
    ),
  jurisdictions: z
    .array(z.string())
    .optional()
    .describe(
      "Locale codes (`il`, `usa`) or Open Civic Data ids such as `ocd-jurisdiction/country:us/state:il/government` or `ocd-division/country:us/state:il/sldl:4`. Omit for everything cloned.",
    ),
  person: z
    .string()
    .optional()
    .describe(
      "A legislator's name, matched against sponsors and voters. If it comes back ambiguous, ask which person is meant rather than choosing.",
    ),
  tag: z
    .string()
    .optional()
    .describe(
      "A topic from save_my_values, for `bills` and `votes` only: keeps bills scored on the topic (for votes, the roll calls on those bills), highest score first. Rejected for `people` and `coverage`.",
    ),
  text: z
    .string()
    .optional()
    .describe(
      "Words that must all appear in the bill, matched as whole words. Searches bills, not vote motions: use `motion` for those.",
    ),
  subject: z.string().optional().describe("A subject term the jurisdiction assigned."),
  identifier: z.string().optional().describe("A single bill, e.g. `HB1234`."),
  session: z.string().optional().describe("A single legislative session."),
  motion: z
    .string()
    .optional()
    .describe(
      "Votes only. Text the vote's motion must contain, case-insensitive. Floor votes are usually `third reading` (final passage) or `concurrence`; committee votes are named after the committee.",
    ),
  chamber: z
    .string()
    .optional()
    .describe("Votes only. `upper` (Senate) or `lower` (House)."),
  min_score: z
    .number()
    .optional()
    .describe("Lowest topic score to include. Defaults to the topic's threshold."),
  min_confidence: z
    .enum(["any", "medium", "high", "exact"])
    .optional()
    .describe(
      "How certain a name match must be before anything is attributed to that person. Defaults to medium.",
    ),
  limit: z.number().int().positive().max(100).optional().describe("Rows to return (default 20)."),
};

export interface QueryResponse {
  query: Record<string, unknown>;
  results: Record<string, unknown>[];
  truncation: { returned: number; total_matching: number; limit: number };
  coverage: CoverageEntry[];
  caveats?: string[];
  /** Votes only: totals over every match, not just the rows returned. */
  summary?: VoteSummary;
}

interface VoteSummary {
  by_motion: { motion_text: string; votes: number; person_votes?: Record<string, number> }[];
  motions_not_listed?: number;
  person_votes?: Record<string, number>;
  dates?: { earliest: string; latest: string };
}

export interface CoverageEntry {
  jurisdiction: { id: string; name: string | null; locale: string };
  bills: number;
  vote_events: number;
  member_vote_rows: number;
  roll_call_data: "none" | "counts_only" | "available";
  sessions: string[];
}

export async function query(args: Record<string, unknown>): Promise<ToolOutput> {
  // Read-only: no workspace.ensure(). With nothing cloned, the CLI's own error
  // ("run govbot clone first") is returned below.

  const cliArgs = ["query", String(args.type), "--govbot-dir", workspace.dataPath()];

  for (const jurisdiction of (args.jurisdictions as string[] | undefined) ?? []) {
    cliArgs.push("--jurisdiction", jurisdiction);
  }
  const passthrough: [string, string][] = [
    ["person", "--person"],
    ["tag", "--tag"],
    ["text", "--text"],
    ["subject", "--subject"],
    ["identifier", "--identifier"],
    ["session", "--session"],
    ["motion", "--motion"],
    ["chamber", "--chamber"],
    ["min_confidence", "--min-confidence"],
  ];
  for (const [key, flag] of passthrough) {
    const value = args[key];
    if (value !== undefined && value !== null && value !== "") {
      cliArgs.push(flag, String(value));
    }
  }
  if (typeof args.min_score === "number") cliArgs.push("--min-score", String(args.min_score));
  cliArgs.push("--limit", String(args.limit ?? 20));

  let response: QueryResponse;
  try {
    response = await govbot.runJson<QueryResponse>(cliArgs, {
      cwd: workspace.readCwd(),
    });
  } catch (error) {
    if (error instanceof govbot.GovbotError) {
      const detail = [error.message, error.detail ?? ""].filter(Boolean).join("\n\n");
      const kind = classifyCoverageFailure(detail);
      // The CLI's own messages for missing data or a bad jurisdiction already say
      // what to do; only tool failures need the shared wording.
      if (kind === "first-run" || kind === "bad-jurisdiction") {
        return { isError: true, text: detail };
      }
      return { isError: true, text: describeToolFailure(kind, detail, clonedLocales()) };
    }
    throw error;
  }

  // A coverage check on jurisdictions that aren't cloned comes back with no
  // entries, which on its own can't tell "ca isn't cloned" from "nothing is".
  // Ask once more without a filter so the answer can name what is cloned.
  let cloned: CoverageEntry[] | undefined;
  if (args.type === "coverage" && !response.coverage?.length && requestedJurisdictions(response).length) {
    try {
      const all = await govbot.runJson<QueryResponse>(
        ["query", "coverage", "--govbot-dir", workspace.dataPath()],
        { cwd: workspace.workspacePath() },
      );
      cloned = all.coverage ?? [];
    } catch {
      // The CLI exits non-zero when nothing at all is cloned.
      cloned = [];
    }
  }

  // The CLI was given `--govbot-dir` explicitly above, and that flag wins over
  // GOVBOT_DIR in the CLI (get_govbot_dir in actions/govbot/src/main.rs), so
  // `<dataPath>/repos` is the folder it read even when GOVBOT_DIR is set.
  return { text: summarize(response, join(workspace.dataPath(), "repos"), cloned), data: response };
}

function requestedJurisdictions(response: QueryResponse): unknown[] {
  const requested = response.query?.jurisdictions;
  return Array.isArray(requested) ? requested : [];
}

// ---------------------------------------------------------------------------
// search_bill_text
// ---------------------------------------------------------------------------

/** Passages per call when the model doesn't say; each is about 110 words. */
const PASSAGES_DEFAULT = 10;

export const searchBillTextSchema = {
  text: z
    .string()
    .min(1)
    .describe(
      "What to look for, in plain words (`can a landlord raise the rent during a lease`), or a bill number (`HB 304`), which returns that bill's text in order.",
    ),
  jurisdictions: z
    .array(z.string())
    .optional()
    .describe("Locale codes (`il`, `usa`) or Open Civic Data ids. Omit for everything cloned."),
  session: z.string().optional().describe("A single legislative session."),
  limit: z
    .number()
    .int()
    .positive()
    .max(50)
    .optional()
    .describe(
        `Passages to return (default ${PASSAGES_DEFAULT}): one per bill, best first; for a bill number, that bill's passages in order.`,
      ),
};

/** `govbot query passages` (schemas/govbot.query.passages.schema.json). */
export interface PassagesResponse {
  query: {
    text: string;
    jurisdictions: string[];
    session: string | null;
    mode: "identifier" | "hybrid" | "bm25";
  };
  results: Record<string, unknown>[];
  truncation: { returned: number; total_matching: number; limit: number };
  coverage: { jurisdiction: string; repos: PassageIndex[] }[];
  caveats: string[];
}

interface PassageIndex {
  repo: string;
  index: "ready" | "outdated" | "missing" | "unreadable";
  bills?: number;
  bills_without_text?: number;
  vectors?: { done: number; docs: number } | null;
}

export async function searchBillText(args: {
  text: string;
  jurisdictions?: string[];
  session?: string;
  limit?: number;
}): Promise<ToolOutput> {
  // Read-only, like query: no workspace.ensure().
  const cliArgs = ["query", "passages", "--govbot-dir", workspace.dataPath(), "--text", args.text];
  for (const jurisdiction of args.jurisdictions ?? []) cliArgs.push("--jurisdiction", jurisdiction);
  if (args.session) cliArgs.push("--session", args.session);
  cliArgs.push("--limit", String(args.limit ?? PASSAGES_DEFAULT));

  let response: PassagesResponse;
  try {
    response = await govbot.runJson<PassagesResponse>(cliArgs, { cwd: workspace.readCwd() });
  } catch (error) {
    if (error instanceof govbot.GovbotError) {
      const detail = [error.message, error.detail ?? ""].filter(Boolean).join("\n\n");
      if (/has a search index yet/.test(detail)) return { isError: true, text: notIndexedYet() };
      // "Nothing is downloaded for il yet. …": here the clone is a tool call, not a terminal command.
      if (/Nothing is downloaded for/.test(detail)) {
        return { isError: true, text: `${detail}\n\nOffer to download it with \`clone_government_data\`; its text can be searched once it is indexed.` };
      }
      const kind = classifyCoverageFailure(detail);
      if (kind === "first-run" || kind === "bad-jurisdiction") return { isError: true, text: detail };
      return { isError: true, text: describeToolFailure(kind, detail, clonedLocales()) };
    }
    throw error;
  }
  return { text: summarizePassages(response, join(workspace.dataPath(), "repos")), data: response };
}

/**
 * The answer when the bills are downloaded but their text isn't indexed. Indexing
 * is its own job (`govbot index bills`), never part of a download, and it takes a
 * while, so this tool doesn't start it: the person does, and `query` answers meanwhile.
 */
function notIndexedYet(): string {
  const bin = govbot.resolveBinary();
  const command = `"${bin}" index bills --govbot-dir "${workspace.dataPath()}"`;
  return [
    "The bills are downloaded, but their text has not been indexed for searching yet, so this tool can't search it.",
    "",
    "Indexing runs on this computer, apart from downloading. In a terminal:",
    `  ${command}`,
    "It builds a keyword index first (minutes), then the meaning index (about an hour for a large state); add `--stage bm25` for the keyword index alone. It can be stopped and run again to carry on.",
    "",
    "Until then, use `query` with `text`: it matches words in bill titles, abstracts and subjects, not the bills' full text. Say so when you answer from it.",
  ].join("\n");
}

/**
 * The search's answer for the model: what was searched and how well, the caveats,
 * then one passage per line. Scores are left out: the order is the ranking, and a
 * fused score means nothing to a reader.
 */
export function summarizePassages(response: PassagesResponse, reposDir?: string): string {
  const lines: string[] = [];
  const { mode } = response.query;
  const { returned, total_matching } = response.truncation;

  if (returned === 0) {
    lines.push("No passage of the indexed bill text matches.");
  } else if (mode === "identifier") {
    lines.push(
      `${returned} passage${returned === 1 ? "" : "s"} of the bill named in the question, in the bill's order` +
        (total_matching <= returned
          ? "."
          : returned < 50
            ? ` (it has ${total_matching}; ask again with a higher \`limit\`, up to 50, to read further).`
            : ` (it has ${total_matching}; only the first 50 can be read here, so for the rest point to the bill's official page).`),
    );
  } else {
    const how = mode === "hybrid" ? "by its words and by its meaning" : "by its words only";
    lines.push(
      `The ${returned} passage${returned === 1 ? "" : "s"} that best match the question, ranked ${how}; one per bill, best first` +
        (total_matching > returned ? ` (${total_matching} bills matched).` : "."),
    );
  }

  lines.push("Searched:");
  for (const entry of response.coverage) {
    for (const repo of entry.repos) lines.push(`  ${passageIndexLine(repo, mode)}`);
  }

  pushCaveats(lines, response.caveats);

  if (returned) {
    lines.push(
      "",
      "Each text is an excerpt (about 110 words) of the bill, not the whole bill: read it before relying on it, " +
        "and quote or cite it rather than summarising past what it says. " +
        "To read more of one bill, search its bill number with its jurisdiction and session: that returns its passages in order.",
    );
    if (reposDir) {
      lines.push(
        `Each citation.path is the text file under ${join(reposDir, "<citation.repo>")}` +
          (process.platform === "win32" ? " (on this computer each ':' in it is '_')" : "") +
          "; citation.source_url, where present, is the bill's official page to give the person.",
      );
    }
    const rows = response.results.map(({ scores: _scores, ...row }) => JSON.stringify(row));
    lines.push("", rows.join("\n"));
  }
  return lines.join("\n");
}

/** Meaning is used only once every searched repo's index is complete (the CLI's rule), so a
 * repo whose own index is complete can still have been searched by words alone. */
function passageIndexLine(repo: PassageIndex, mode: PassagesResponse["query"]["mode"]): string {
  if (repo.index === "missing") return `${repo.repo}: NOT searched, its text isn't indexed yet.`;
  if (repo.index === "unreadable") return `${repo.repo}: NOT searched, its index can't be read.`;
  const bills =
    repo.bills === undefined
      ? ""
      : ` ${fmt(repo.bills)} bills` + (repo.bills_without_text ? ` (${fmt(repo.bills_without_text)} with no text yet)` : "");
  const v = repo.vectors;
  const how = !v
    ? "by words only (no meaning index yet)"
    : v.done < v.docs
      ? `by words only (its meaning index is ${percent(v.done, v.docs)} built)`
      : mode === "bm25"
        ? "by words only"
        : "by words and meaning";
  const outdated = repo.index === "outdated" ? "; index older than the data" : "";
  return `${repo.repo}:${bills}, searched ${how}${outdated}.`;
}

// ---------------------------------------------------------------------------
// Shaping results for the model
// ---------------------------------------------------------------------------

/**
 * A short prose summary in front of the results, then one JSON object per line.
 *
 * The point is that the reasons an answer might be incomplete are stated up
 * front rather than buried in a field the model may not read.
 *
 * Rows are written one compact JSON object per line rather than pretty-printed:
 * indentation alone was about a third of a 20-row bill search (issue #234), and
 * one object per line is just as easy for the model to read.
 *
 * `reposDir` is where the cloned repositories live. It is stated once, rather
 * than as an absolute path on every row, so a citation can be turned into a file
 * the person can open without paying ~55 characters per row for it (issue #233).
 */
export function summarize(response: QueryResponse, reposDir?: string, cloned?: CoverageEntry[]): string {
  const lines: string[] = [];
  const type = response.query?.type;

  // `coverage` never returns rows; the coverage entries are the answer. Saying
  // "No matching records." there reads like a failure on a call that worked.
  //
  // An empty coverage list only means "nothing cloned" when no jurisdictions
  // were asked for. With `jurisdictions: ["ca"]` it means ca isn't cloned, and
  // `cloned` (from an unfiltered coverage call) says what is.
  if (type === "coverage") {
    if (!response.coverage?.length && requestedJurisdictions(response).length) {
      lines.push("The requested jurisdictions are not cloned to this computer.");
      if (cloned?.length) {
        lines.push("Cloned to this computer:");
        for (const entry of cloned) lines.push(coverageLine(entry, true));
      } else if (cloned) {
        lines.push("Nothing else is cloned either.");
      }
    } else if (!response.coverage?.length) {
      lines.push("No government data has been cloned to this computer yet.");
    } else {
      lines.push("Cloned to this computer:");
      for (const entry of response.coverage) lines.push(coverageLine(entry, true));
    }
    pushCaveats(lines, response.caveats);
    return lines.join("\n");
  }

  const { returned, total_matching, limit } = response.truncation;
  if (returned === 0) {
    lines.push("No matching records.");
  } else if (total_matching > returned) {
    lines.push(`Showing ${returned} of ${total_matching} matches (limit ${limit}).`);
  } else {
    lines.push(`${returned} match${returned === 1 ? "" : "es"}.`);
  }

  for (const entry of response.coverage ?? []) lines.push(coverageLine(entry, false));

  const rows = response.results.map((row) => shapeRow(row, response.query ?? {}));
  if (rows.some((row) => row.cosponsors_total !== undefined && row.cosponsors_total > COSPONSOR_NAMES)) {
    // Without this, a name missing from a trimmed list reads as "did not cosponsor".
    lines.push(
      "",
      `Cosponsor lists are trimmed to ${COSPONSOR_NAMES} names (cosponsors_total has the count). ` +
        "Query one bill by `identifier`, or a legislator by `person`, before saying whether someone cosponsored.",
    );
  }

  if (response.summary && total_matching > 0) {
    lines.push("", ...describeVoteSummary(response.summary, total_matching, Boolean(response.query?.tag)));
  }

  pushCaveats(lines, response.caveats);

  // `people` rows carry no citation, so the note would only cost characters there.
  if (reposDir && rows.some((row) => row.citation)) {
    lines.push(
      "",
      `Each citation.path is a file under ${join(reposDir, "<citation.repo>")}; ` +
        // govbot writes `:` in folder names as `_` on Windows; citations keep the repo's `:`.
        (process.platform === "win32" ? "on this computer each ':' in it is '_' (country_us\\state_il). " : "") +
        "citation.source_url, where present, is the official page to give the person.",
    );
  }
  if (rows.length) lines.push("", rows.map((row) => JSON.stringify(row)).join("\n"));
  return lines.join("\n");
}

/**
 * Totals over every matching vote, newest first in `results` (most on-topic
 * first when a `tag` is set). These let the model answer "how did they vote on
 * the floor" from counts, without paging through thousands of rows or copying
 * the workspace somewhere to tally it.
 */
export function describeVoteSummary(summary: VoteSummary, total: number, tagged = false): string[] {
  const tally = (options?: Record<string, number>) =>
    Object.entries(options ?? {})
      .sort((a, b) => b[1] - a[1])
      .map(([option, count]) => `${option} ${count}`)
      .join(", ");

  const span = summary.dates ? `, ${summary.dates.earliest} to ${summary.dates.latest}` : "";
  const lines = [`Totals across all ${total} matching votes${span} (rows below are ${tagged ? "most on-topic first, then newest" : "newest first"}):`];
  if (summary.person_votes) lines.push(`  This person voted: ${tally(summary.person_votes)}.`);
  lines.push("  By motion:");
  for (const motion of summary.by_motion) {
    const theirs = motion.person_votes ? ` (${tally(motion.person_votes)})` : "";
    lines.push(`    ${motion.motion_text || "(no motion text)"}: ${motion.votes}${theirs}`);
  }
  if (summary.motions_not_listed) {
    lines.push(`    …and ${summary.motions_not_listed} more motions. Narrow with \`motion\`.`);
  }
  return lines;
}

/** Cosponsor names kept per bill in a broad search. */
const COSPONSOR_NAMES = 5;

interface ShapedRow extends Record<string, unknown> {
  cosponsors_total?: number;
}

/**
 * Shape one result row for the model. Everything the CLI returned is kept
 * except where noted, so citation (repo, commit, path, source_url), match, tag
 * scores and vote details pass through untouched. Per-row additions belong here.
 */
export function shapeRow(row: Record<string, unknown>, query: Record<string, unknown>): ShapedRow {
  // With `identifier` or `person` set, the sponsor list is the point of the
  // question, so it is returned whole. (Person-filtered bill rows carry a single
  // `sponsorship` rather than `sponsorships` anyway.)
  if (query.identifier || query.person) return row;
  if (!Array.isArray(row.sponsorships)) return row;
  return compactSponsorships(row, row.sponsorships as Sponsorship[]);
}

interface Sponsorship {
  name?: string;
  primary?: boolean;
  [key: string]: unknown;
}

/**
 * Keep primary sponsors as full objects; reduce everyone else to a capped list
 * of plain names plus a total. A 25-cosponsor bill otherwise costs ~6,000
 * characters of near-identical objects nobody asked about.
 *
 * Edge case: if no sponsor is flagged primary (none in IL or Congress today, but
 * scrapers differ), the list is left alone rather than relabelling a bill's
 * authors as cosponsors.
 */
function compactSponsorships(row: Record<string, unknown>, sponsorships: Sponsorship[]): ShapedRow {
  const primary = sponsorships.filter((s) => s.primary === true);
  if (!primary.length) return row;
  const others = sponsorships.filter((s) => s.primary !== true);

  // Rebuild in the original key order so `sponsorships` stays where it was.
  const shaped: ShapedRow = {};
  for (const [key, value] of Object.entries(row)) {
    if (key !== "sponsorships") {
      shaped[key] = value;
      continue;
    }
    shaped.sponsorships = primary;
    if (others.length) {
      shaped.cosponsors = others.slice(0, COSPONSOR_NAMES).map((s) => s.name ?? "(unnamed)");
      shaped.cosponsors_total = others.length;
    }
  }
  return shaped;
}

function coverageLine(entry: CoverageEntry, withSessions: boolean): string {
  const name = entry.jurisdiction.name ?? entry.jurisdiction.locale.toUpperCase();
  const rollCall =
    entry.roll_call_data === "available"
      ? `${entry.vote_events} recorded votes`
      : entry.roll_call_data === "counts_only"
        ? `${entry.vote_events} vote totals but no individual votes`
        : "NO recorded votes at all";
  const sessions = withSessions
    ? `, sessions ${entry.sessions.join(", ") || "none"}`
    : "";
  return `  ${name}${withSessions ? ` (${entry.jurisdiction.locale})` : ""}: ${entry.bills} bills, ${rollCall}${sessions}.`;
}

function pushCaveats(lines: string[], caveats: string[] | undefined): void {
  if (!caveats?.length) return;
  lines.push("", "Read these before answering:");
  for (const caveat of caveats) lines.push(`  - ${caveat}`);
}

/**
 * When a jurisdiction's data last moved on this computer, or null if it cannot be told.
 * A place can hold one repo per session: one local-time `YYYY-MM-DD` when they agree, else
 * each folder's (`tx-891 2026-12-31, tx-90r 2026-09-01`), so a fresh archive never makes an
 * old current session look new. No network, no `git` process: a folder's date is the
 * newest mtime of `.git/logs/HEAD` (written by the clone and by any pull that moves
 * HEAD), else `.git/HEAD` (set at clone). `FETCH_HEAD` is deliberately not used: a
 * fetch writes it even when the following merge fails, which would show a fresh
 * date on old data. A pull that changes nothing does not bump the date, which errs
 * toward "older". A copied or restored workspace resets file mtimes, so the date can
 * read newer than the data.
 *
 * This is a download date, not the date of the legislature's newest action:
 * `query coverage` does not expose that, and nothing cheap on disk does. A repo
 * whose `.git` is a file (worktree/submodule) has no such files and gives null.
 */
export function downloadedDate(
  locale: string,
  reposDir = join(workspace.dataPath(), "repos"),
): string | null {
  const suffix = repoSuffix(process.env.GOVBOT_REPO_URL_TEMPLATE) || "-legislation";
  let names: string[];
  try {
    names = readdirSync(reposDir);
  } catch {
    return null;
  }
  const dates: [folder: string, date: string | null][] = [];
  for (const name of names.sort()) {
    const path = join(reposDir, name);
    if (folderLocale(name, suffix) !== locale || !isGitRepo(path)) continue;
    let newest = 0;
    for (const file of ["logs/HEAD", "HEAD"]) {
      try {
        newest = Math.max(newest, statSync(join(path, ".git", file)).mtimeMs);
      } catch {
        // missing file: try the next
      }
    }
    dates.push([name, newest > 0 ? new Date(newest).toLocaleDateString("en-CA") : null]);
  }
  if (!dates.some(([, date]) => date)) return null;
  if (new Set(dates.map(([, date]) => date)).size === 1) return dates[0]![1];
  return dates.map(([folder, date]) => `${folder} ${date ?? "date unknown"}`).join(", ");
}

export function describeCoverage(
  response: QueryResponse,
  config: workspace.GovbotConfig,
  filter: { requested: string[]; cloned: string[]; reposDir?: string } = {
    requested: [],
    cloned: [],
  },
): string {
  const lines = [`Workspace: ${workspace.workspacePath()}`, ""];

  // A filter for a state that is not cloned comes back as empty coverage. That
  // means "not this one", not "nothing at all" — say which ones are here. (When
  // some of the filter *is* cloned, the CLI's own caveat names the missing ones.)
  const missing = filter.requested;
  // Downloaded, yet the CLI reads nothing for it: a repo newer than this CLI's list.
  const unread = missing.length ? missing : filter.cloned;
  if (!response.coverage?.length && unread.length && unread.every((l) => filter.cloned.includes(l))) {
    lines.push(
      `${unread.join(", ")} ${unread.length === 1 ? "is" : "are"} downloaded, but this version of govbot can't read ` +
        `${unread.length === 1 ? "it" : "them"}.`,
      repairAdvice("Update govbot"),
    );
    return lines.join("\n");
  }
  if (!response.coverage?.length && missing.length && filter.cloned.length) {
    lines.push(
      `${missing.join(", ")} ${missing.length === 1 ? "is" : "are"} not cloned yet. ` +
        `Cloned here: ${filter.cloned.join(", ")}.`,
    );
    return lines.join("\n");
  }

  if (!response.coverage?.length) {
    lines.push(
      "No government data cloned yet. Ask which state the person is in, then use",
      "clone_government_data — and clone `usa` too if they want Congress.",
    );
    return lines.join("\n");
  }

  lines.push("Cloned to this computer:");
  for (const entry of response.coverage) {
    const name = entry.jurisdiction.name ?? entry.jurisdiction.locale.toUpperCase();
    lines.push(
      `  ${name} (${entry.jurisdiction.locale}) — ${entry.bills} bills, ` +
        `${entry.vote_events} vote events, sessions ${entry.sessions.join(", ") || "none"}`,
    );
    const downloaded = downloadedDate(entry.jurisdiction.locale, filter.reposDir);
    if (downloaded) {
      lines.push(
        `    Downloaded to this computer: ${downloaded}. The legislature may have acted since; ` +
          `this is not the date of its newest action.`,
      );
    } else {
      lines.push("    Download date unknown; the legislature may have acted since.");
    }
    if (entry.roll_call_data === "none") {
      lines.push(
        `    No roll-call votes published. Sponsorship is the only evidence here.`,
      );
    } else if (entry.roll_call_data === "counts_only") {
      lines.push(`    Vote totals only — individual votes are not published.`);
    }
  }

  lines.push(
    "",
    `Topics defined: ${Object.keys(config.tags).length ? Object.keys(config.tags).join(", ") : "none yet"}`,
  );
  if (response.caveats?.length) {
    lines.push("", "Read these before answering:");
    for (const caveat of response.caveats) lines.push(`  - ${caveat}`);
  }
  lines.push("", "Finding someone's representatives:", LOOKUP_LINKS);
  return lines.join("\n");
}

/**
 * Plain-language names for every locale code govbot has, lowercase. Only names
 * that mean exactly one jurisdiction belong here; "washington" is left out on
 * purpose (state `wa` or the District of Columbia).
 */
const LOCALE_NAMES: Record<string, string> = {
  alabama: "al", alaska: "ak", arizona: "az", arkansas: "ar", california: "ca",
  colorado: "co", connecticut: "ct", delaware: "de", florida: "fl", georgia: "ga",
  hawaii: "hi", idaho: "id", illinois: "il", indiana: "in", iowa: "ia",
  kansas: "ks", kentucky: "ky", louisiana: "la", maine: "me", maryland: "md",
  massachusetts: "ma", michigan: "mi", minnesota: "mn", mississippi: "ms",
  missouri: "mo", montana: "mt", nebraska: "ne", nevada: "nv",
  "new hampshire": "nh", "new jersey": "nj", "new mexico": "nm", "new york": "ny",
  "north carolina": "nc", "north dakota": "nd", ohio: "oh", oklahoma: "ok",
  oregon: "or", pennsylvania: "pa", "rhode island": "ri", "south carolina": "sc",
  "south dakota": "sd", tennessee: "tn", texas: "tx", utah: "ut", vermont: "vt",
  virginia: "va", "washington state": "wa", "west virginia": "wv",
  wisconsin: "wi", wyoming: "wy",
  "district of columbia": "dc", "washington dc": "dc", "washington d.c.": "dc",
  "puerto rico": "pr", guam: "gu", "u.s. virgin islands": "vi",
  "us virgin islands": "vi", "virgin islands": "vi",
  "northern mariana islands": "mp", "n. mariana islands": "mp",
  "northern marianas": "mp",
  congress: "usa", federal: "usa", "u.s. congress": "usa", "us congress": "usa",
  "united states": "usa", "u.s.": "usa", us: "usa",
};

const VALID_LOCALES = new Set([
  ...Object.values(LOCALE_NAMES),
  "usa",
]);

/**
 * Accept an OCD id or a plain name ("New York", "Congress") wherever a locale
 * code is expected. Unknown input passes through unchanged; use
 * `resolveLocales` to reject it before any CLI call.
 */
export function normalizeLocale(input: string): string {
  const trimmed = input.trim().toLowerCase().replace(/\s+/g, " ");
  const stateMatch = trimmed.match(/\bstate:([a-z]{2,3})\b/);
  if (stateMatch?.[1]) return stateMatch[1];
  if (trimmed.startsWith("ocd-")) return "usa"; // `country:us` with no state is Congress.
  return LOCALE_NAMES[trimmed] ?? trimmed;
}

/**
 * Normalise every name, or explain in plain words what was not understood.
 * Nothing is guessed: "washington" and unknown names return a message that
 * lists the valid choices, so no CLI call is wasted on them.
 */
export function resolveLocales(
  inputs: string[],
): { codes: string[] } | { problem: string } {
  const codes: string[] = [];
  for (const input of inputs) {
    const code = normalizeLocale(input);
    if (VALID_LOCALES.has(code)) {
      if (!codes.includes(code)) codes.push(code);
      continue;
    }
    if (code === "washington") {
      return {
        problem:
          '"Washington" could mean the state (`wa`) or Washington, D.C. (`dc`). Ask the person which one they mean.',
      };
    }
    return {
      problem:
        `\`${input.trim()}\` is not a jurisdiction govbot knows. Use a state's name or ` +
        "two-letter code (`il`, `ny`), `usa` for Congress, or `dc`, `pr`, `gu`, `vi`, `mp`.",
    };
  }
  return { codes };
}
