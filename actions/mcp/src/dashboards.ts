/**
 * Dashboards Claude builds: `<workspace>/dashboards/<id>/`, under the contract in
 * apps/desktop/DASHBOARDS.md and the rules in apps/desktop/dashboards/GOVBOT_WAY.md.
 *
 * Writing is the risky part: a model chooses the path and the content. Every write goes
 * through `writeDashboardFile`, which only ever creates or replaces a regular file inside one
 * dashboard's folder: no absolute paths, `..`, backslashes, hidden names, names Windows
 * reserves or can't hold, symlinks or hard links along the way, or file types a dashboard
 * has no use for, and a size cap per file and per dashboard.
 *
 * No Markdown either. Govbot Desktop can open Claude Code (which has a shell) in a dashboard
 * folder, and Claude Code reads `CLAUDE.md`, `AGENTS.md` and the folder's `REQUEST.md` and
 * `GOVBOT_WAY.md` as instructions. This tool is called by a model with no shell that may have
 * read prompt-injected text (a bill, a web page), so it must never be able to write those.
 */

import { randomBytes } from "node:crypto";
import { lstat, mkdir, readdir, realpath, rename, rm, writeFile } from "node:fs/promises";
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { basename, join, sep } from "node:path";

import { z } from "zod";

import { CONTRACT, GOVBOT_WAY, REGISTRY, STARTER } from "./dashboard-files.js";
import * as govbot from "./govbot.js";
import type { ToolOutput } from "./tools.js";
import * as workspace from "./workspace.js";

export const ID_PATTERN = /^[a-z0-9][a-z0-9-]{0,62}$/;
/** The two built-in tabs (DASHBOARDS.md section 1). */
export const RESERVED_IDS = new Set(["for-you", "explore"]);
/** The tab bar's name rule (Desktop dashboards.rs `name_problem`, the manifest schema): at most 40
 * characters, and not a built-in tab's name in any case. */
export const MAX_NAME = 40;
/** What a name looks like at a glance: lower case, full-width letters and twin letters (Cyrillic,
 *  Greek) as Latin, only letters, digits and "+" kept. The same fold as dash_frame.rs `name_key`, held
 *  to dashboards/name-rule-cases.json. */
const TWINS: Record<string, string> = Object.fromEntries(
  "\u0430a \u0435e \u043eo \u0440p \u0443y \u0445x \u0456i \u0455s \u0501d \u057du \u0578n \u04cfl \u0261g \u03bfo \u03c1p \u03c5u \u03b1a \u03b5e \u03b9i \u03c4t \u03c7x \u217cl".split(" ").map((p) => [...p]),
);
function nameKey(name: string): string {
  let out = "";
  for (let c of name) {
    const cp = c.codePointAt(0)!;
    if (cp >= 0xff01 && cp <= 0xff5e) c = String.fromCodePoint(cp - 0xfee0);
    for (let l of c.toLowerCase()) {
      l = TWINS[l] ?? l;
      if (/[\p{L}\p{N}+]/u.test(l)) out += l;
    }
  }
  return out;
}
const BUILT_IN_KEYS = new Set(["foryou", "explore", "settings", "add"]);
/** True when the name looks like a built-in tab's. */
function isBuiltInName(name: string): boolean {
  const k = nameKey(name);
  return BUILT_IN_KEYS.has(k) || /^\++$/.test(k);
}
// Control and format characters, as the Desktop's clean_text drops them.
const INVISIBLE = /[\p{Cc}\u00AD\u0600-\u0605\u061C\u06DD\u070F\u180E\u200B-\u200F\u202A-\u202E\u2060-\u206F\uFEFF\uFFF9-\uFFFB\u{110BD}\u{1D173}-\u{1D17A}\u{E0001}\u{E0020}-\u{E007F}]/gu;

/** Why `name` can't be a tab's name, or null. */
export function nameProblem(name: string): string | null {
  const shown = name.replace(INVISIBLE, "").trim();
  if (!shown) return "Give the dashboard a name.";
  if ([...shown].length > MAX_NAME) return `"${shown}" is longer than ${MAX_NAME} characters; pick a shorter name.`;
  if (isBuiltInName(shown)) return `"${shown}" is the name of a built-in tab; pick another name.`;
  return null;
}

/** Text files a dashboard is made of. Anything else (programs, shortcuts, archives) is refused. */
export const ALLOWED_EXTENSIONS = new Set([".html", ".css", ".js", ".mjs", ".json", ".svg", ".txt", ".csv"]);
/**
 * Files an agent reads as instructions (lowercased). Refused at any depth even though `.md` is
 * not an allowed type, so the reason is plain and widening the list later can't open them.
 */
export const INSTRUCTION_NAMES = new Set([
  "claude.md",
  "claude.local.md",
  "agents.md",
  "gemini.md",
  "request.md",
  "govbot_way.md",
  "dashboards.md",
]);
export const MAX_FILE_BYTES = 1024 * 1024;
export const MAX_DASHBOARD_BYTES = 10 * 1024 * 1024;
/** Keeps `<workspace>\dashboards\<id>\<path>` well under Windows' 260-character limit. */
export const MAX_PATH_CHARS = 120;
export const MAX_NAME_CHARS = 64;

/**
 * Files build tools run code from (lowercased): a later `npm install` in the folder, by Claude
 * Code or the person, would run a planted `package.json` script. A static dashboard needs none.
 */
const TOOL_NAMES = new Set(["package.json", "node_modules", "deno.json", "composer.json", "nodemon.json", "requirements.txt"]);
const TOOL_CONFIG = /^(gulp|grunt|jake)file\.|[.-](config|conf)\.(js|mjs|json)$/;
/** Files and folders in one dashboard, so a model can't fill the disk with empty files. */
export const MAX_ENTRIES = 500;

const WINDOWS_RESERVED = /^(con|prn|aux|nul|com[0-9]|lpt[0-9]|conin\$|conout\$)$/i;
/**
 * Plain ASCII only: every OS holds these, nothing in them means anything to a shell or to NTFS
 * (no ':' streams), and no look-alike or right-to-left letters can disguise a name.
 */
const NAME_CHARS = /^[A-Za-z0-9._-]+$/;

export function dashboardsDir(): string {
  return join(workspace.workspacePath(), "dashboards");
}

export function dashboardDir(id: string): string {
  return join(dashboardsDir(), id);
}

/** Why `id` can't name a dashboard, or null when it can. */
export function idProblem(id: string): string | null {
  if (!ID_PATTERN.test(id)) {
    return `"${id}" can't be a dashboard id: use lowercase letters, digits and dashes, starting with a letter or digit, at most 63 characters.`;
  }
  if (RESERVED_IDS.has(id)) return `"${id}" is a built-in tab; pick another id.`;
  return null;
}

/**
 * Why `path` can't be written inside a dashboard folder, or null when it can. Written to hold
 * on every OS: what Windows refuses (reserved names, trailing dots, ':') is refused everywhere,
 * so a dashboard made on a Mac still opens on Windows.
 */
export function pathProblem(path: string): string | null {
  if (path.length === 0) return "The path is empty.";
  if (path.includes("\\")) return `Use forward slashes in "${path}", not backslashes.`;
  if (path.startsWith("/") || /^[a-zA-Z]:/.test(path)) {
    return `"${path}" is absolute; give a path inside the dashboard folder, like "index.html" or "js/chart.js".`;
  }
  if (path.length > MAX_PATH_CHARS) return `"${path}" is longer than ${MAX_PATH_CHARS} characters.`;
  const parts = path.split("/");
  for (const part of parts) {
    if (part === "" ) return `"${path}" has an empty folder name ("//" or a trailing "/").`;
    if (part === "." || part === "..") return `"${path}" leaves the dashboard folder or uses "${part}"; it can't.`;
    if (part.startsWith(".")) return `"${part}" is a hidden name; dashboard files can't start with ".".`;
    if (part.length > MAX_NAME_CHARS) return `"${part}" is longer than ${MAX_NAME_CHARS} characters.`;
    if (!NAME_CHARS.test(part)) return `"${part}" can only use the letters A to Z, digits, ".", "-" and "_".`;
    if (part.endsWith(".")) return `"${part}" ends with a dot, which Windows drops.`;
    if (WINDOWS_RESERVED.test(part.split(".")[0]!)) return `"${part}" is a name Windows reserves for a device.`;
    if (INSTRUCTION_NAMES.has(part.toLowerCase())) {
      return `"${part}" is a file coding agents read as instructions; dashboards can't have one.`;
    }
    if (TOOL_NAMES.has(part.toLowerCase()) || TOOL_CONFIG.test(part.toLowerCase())) {
      return `"${part}" is a file build tools run code from; a dashboard is plain pages and can't have one.`;
    }
  }
  const name = parts[parts.length - 1]!;
  const dot = name.lastIndexOf(".");
  const ext = dot > 0 ? name.slice(dot).toLowerCase() : "";
  if (!ALLOWED_EXTENSIONS.has(ext)) {
    return `"${name}" isn't a file type a dashboard uses. Allowed: ${[...ALLOWED_EXTENSIONS].join(" ")}.`;
  }
  return null;
}

export class DashboardError extends Error {}

/** The path's parts, after `pathProblem`; throws its problem. */
function checkedParts(path: string): string[] {
  const problem = pathProblem(path);
  if (problem) throw new DashboardError(problem);
  return path.split("/");
}

/** Total bytes of the regular files under dir, and how many entries (links are never followed). */
async function folderSize(dir: string): Promise<{ bytes: number; entries: number }> {
  let bytes = 0;
  let entries = 0;
  for (const entry of await readdir(dir, { withFileTypes: true })) {
    entries += 1;
    const path = join(dir, entry.name);
    if (entry.isDirectory()) {
      const inner = await folderSize(path);
      bytes += inner.bytes;
      entries += inner.entries;
    } else if (entry.isFile()) bytes += (await lstat(path)).size;
  }
  return { bytes, entries };
}

/**
 * The dashboard's folder, checked: a real folder (not a link) inside a real `dashboards`
 * folder in the workspace. The workspace itself may be reached through a link (a person's
 * choice); nothing from `dashboards` down may be.
 */
async function realDashboardDir(id: string): Promise<string> {
  const idIssue = idProblem(id);
  if (idIssue) throw new DashboardError(idIssue);
  for (const dir of [dashboardsDir(), dashboardDir(id)]) {
    const info = await lstat(dir).catch(() => null);
    if (!info) throw new DashboardError(`There is no dashboard "${id}" yet. Create it with create_dashboard first.`);
    if (info.isSymbolicLink() || !info.isDirectory()) {
      throw new DashboardError(`${dir} is a link or not a folder, so govbot won't write there.`);
    }
  }
  return realpath(dashboardDir(id));
}

/**
 * Create or replace one text file inside a dashboard's folder. Folders on the way are made
 * one at a time and each must be a real folder; the file is written to a new temporary name
 * (exclusive create, so it can't land on a link) and renamed over the old one, which replaces
 * a link rather than following it.
 */
export async function writeDashboardFile(id: string, path: string, content: string): Promise<{ bytes: number }> {
  const parts = checkedParts(path);
  const bytes = Buffer.byteLength(content, "utf8");
  if (bytes > MAX_FILE_BYTES) {
    throw new DashboardError(`${path} is ${bytes} bytes; a dashboard file can be at most ${MAX_FILE_BYTES} (1 MB).`);
  }
  // Case-insensitive: on macOS and Windows "Dashboard.JSON" is the same file.
  if (path.toLowerCase() === "dashboard.json") checkManifest(id, content);

  const root = await realDashboardDir(id);
  // Walk the folders first and make none yet: the caps below count the missing ones, so a
  // refused write leaves nothing behind.
  let dir = root;
  let reached = root;
  const missing: string[] = [];
  for (const part of parts.slice(0, -1)) {
    dir = join(dir, part);
    const info = missing.length ? null : await lstat(dir).catch(() => null);
    if (!info) missing.push(dir);
    else if (info.isSymbolicLink() || !info.isDirectory()) {
      throw new DashboardError(`${path}: "${part}" is a link or a file, not a folder, so govbot won't write through it.`);
    } else reached = dir;
  }
  const target = join(dir, parts[parts.length - 1]!);
  const existing = missing.length ? null : await lstat(target).catch(() => null);
  if (existing && (existing.isSymbolicLink() || !existing.isFile() || existing.nlink > 1)) {
    throw new DashboardError(`${path} is a link or not a plain file, so govbot won't replace it.`);
  }
  // Belt and braces: after the walk, the folder must still resolve inside the dashboard.
  const real = await realpath(reached);
  if (real !== root && !real.startsWith(root + sep)) {
    throw new DashboardError(`${path} resolves outside the dashboard folder, so govbot won't write it.`);
  }
  const size = await folderSize(root);
  const adding = missing.length + (existing ? 0 : 1);
  if (adding && size.entries + adding > MAX_ENTRIES) {
    throw new DashboardError(
      `The dashboard already has ${size.entries} files and folders, and this would add ${adding}; the limit is ${MAX_ENTRIES}.`,
    );
  }
  const total = size.bytes - (existing?.size ?? 0) + bytes;
  if (total > MAX_DASHBOARD_BYTES) {
    throw new DashboardError(`That would make the dashboard ${total} bytes; the limit is ${MAX_DASHBOARD_BYTES} (10 MB).`);
  }
  for (const folder of missing) await mkdir(folder);

  const temp = join(dir, `.${basename(target)}.${randomBytes(6).toString("hex")}.tmp`);
  try {
    await writeFile(temp, content, { flag: "wx" });
    await rename(temp, target);
  } catch (error) {
    await rm(temp, { force: true });
    throw error;
  }
  return { bytes };
}

/** dashboard.json must parse, name this folder, and point `entry` inside it. */
function checkManifest(id: string, content: string): void {
  let manifest: Record<string, unknown>;
  try {
    manifest = JSON.parse(content) as Record<string, unknown>;
  } catch (error) {
    throw new DashboardError(`dashboard.json isn't valid JSON: ${error instanceof Error ? error.message : String(error)}`);
  }
  if (manifest === null || typeof manifest !== "object" || Array.isArray(manifest)) {
    throw new DashboardError("dashboard.json must be a JSON object.");
  }
  if (manifest.id !== id) throw new DashboardError(`dashboard.json's "id" must be "${id}", the folder's name.`);
  // The tab bar would refuse it: say so now rather than leave a dashboard that never shows.
  const nameIssue = nameProblem(typeof manifest.name === "string" ? manifest.name : "");
  if (nameIssue) throw new DashboardError(`dashboard.json "name": ${nameIssue}`);
  if (typeof manifest.entry === "string") {
    const problem = pathProblem(manifest.entry);
    if (problem) throw new DashboardError(`dashboard.json "entry": ${problem}`);
  }
}

// ---------------------------------------------------------------------------
// The catalog registry (DASHBOARDS.md section 2)
// ---------------------------------------------------------------------------

export interface CatalogEntry {
  id: string;
  title: string;
  description: string;
  kind: string;
  types: string[];
  needsKey?: string;
  installed: boolean;
  /** Where "installed" was looked for, so the answer can be checked. */
  lookedAt: string[];
  modified?: string;
}

interface Dataset {
  identifier?: unknown;
  title?: unknown;
  description?: unknown;
  modified?: unknown;
  "x-govbot"?: { kind?: unknown; types?: unknown; repos?: unknown; needs_key?: unknown };
  distribution?: unknown;
}

const strings = (value: unknown): string[] =>
  Array.isArray(value) ? value.filter((v): v is string => typeof v === "string") : [];

/** The registry's datasets, or null when this build has no registry. */
export function registryDatasets(registry: unknown = REGISTRY): Dataset[] | null {
  if (!registry || typeof registry !== "object") return null;
  const datasets = (registry as { dataset?: unknown }).dataset;
  return Array.isArray(datasets) ? (datasets as Dataset[]) : null;
}

/**
 * Is a catalog on this computer? Read where the app keeps it (`catalogs.rs` `local_status`):
 * `git`: every repo it lists is a checkout under `<data>/repos/<name>`, or else every earlier
 * session's repo (`distribution` entries marked "(archive)"; the app reads those as the catalog
 * with only earlier sessions downloaded, `legislation_status`); Chicago's council is
 * `<data>/repos/chi-legislation`; executive orders `<data>/exec_orders/federal.json`; Illinois
 * elections `<data>/catalogs/il-elections.json`; donors `<workspace>/donors/` (turned on, or a
 * saved member). A live catalog the person turned off (`<data>/catalogs/off.json`) is not installed.
 */
export function catalogs(workspaceDir = workspace.workspacePath(), registry: unknown = REGISTRY): CatalogEntry[] {
  const data = join(workspaceDir, "govbot_data");
  const off = offIn(data);
  const datasets = registryDatasets(registry) ?? [];
  const out: CatalogEntry[] = [];
  for (const d of datasets) {
    if (typeof d.identifier !== "string" || !ID_PATTERN.test(d.identifier)) continue;
    const x = d["x-govbot"] ?? {};
    const kind = typeof x.kind === "string" ? x.kind : "unknown";
    const { lookedAt, installed } =
      kind === "live" && off.includes(d.identifier)
        ? { lookedAt: [], installed: false }
        : localCopy(d.identifier, kind, strings(x.repos), data, workspaceDir, archiveRepos(d));
    out.push({
      id: d.identifier,
      title: typeof d.title === "string" ? d.title : d.identifier,
      description: typeof d.description === "string" ? d.description : "",
      kind,
      types: strings(x.types),
      ...(typeof x.needs_key === "string" ? { needsKey: x.needs_key } : {}),
      installed,
      lookedAt,
      ...(typeof d.modified === "string" ? { modified: d.modified } : {}),
    });
  }
  return out.sort((a, b) => Number(b.installed) - Number(a.installed) || a.id.localeCompare(b.id));
}

/**
 * The folder under `<data>/repos/` that `govbot clone` puts a repo in, as the CLI's table says
 * (`actions/govbot/src/locale_generated.rs` `data_repos`, which the app reads through
 * `govbot clone --list`): a state's old one-repo history (`govbot-history/al-legislation-data`)
 * goes to `<code>-legislation`; every other repo to its own name. A test holds this to the table.
 */
export function cloneFolder(repo: string): string {
  const [owner = "", name = ""] = repo.split("/");
  return owner === "govbot-history" ? `${name.split("-")[0]}-legislation` : name;
}

function localCopy(id: string, kind: string, repos: string[], data: string, ws: string, archive: string[] = []): { lookedAt: string[]; installed: boolean } {
  if (kind === "git") {
    const checkouts = (names: string[]) => names.map((repo) => join(data, "repos", cloneFolder(repo)));
    const all = (dirs: string[]) => dirs.length > 0 && dirs.every(isCheckout);
    const current = checkouts(repos);
    if (all(current)) return { lookedAt: current, installed: true };
    const earlier = checkouts(archive);
    return all(earlier) ? { lookedAt: earlier, installed: true } : { lookedAt: [...current, ...earlier], installed: false };
  }
  const file = (path: string) => ({ lookedAt: [path], installed: isKind(path, "file") });
  switch (id) {
    case "chi-council": {
      const dir = join(data, "repos", "chi-legislation");
      return { lookedAt: [dir], installed: isKind(dir, "dir") };
    }
    case "federal-executive-orders":
      return file(join(data, "exec_orders", "federal.json"));
    case "il-elections":
      return file(join(data, "catalogs", "il-elections.json"));
    case "fec-donors": {
      const dir = join(ws, "donors");
      let members: string[] = [];
      try {
        members = readdirSync(dir).filter((n) => /^[A-Z][0-9]{6}\.json$/.test(n));
      } catch {}
      return { lookedAt: [dir], installed: isKind(join(dir, "catalog.json"), "file") || members.length > 0 };
    }
    default:
      return { lookedAt: [], installed: false };
  }
}

/** The repos of a catalog's earlier sessions: `distribution` entries marked "(archive)". */
function archiveRepos(d: Dataset): string[] {
  if (!Array.isArray(d.distribution)) return [];
  return d.distribution
    .filter((x) => x && typeof x.title === "string" && typeof x.description === "string" && x.description.includes("(archive)"))
    .map((x) => x.title as string);
}

function isKind(path: string, kind: "file" | "dir"): boolean {
  try {
    const st = statSync(path);
    return kind === "file" ? st.isFile() : st.isDirectory();
  } catch {
    return false;
  }
}

function offIn(data: string): string[] {
  try {
    const v: unknown = JSON.parse(readFileSync(join(data, "catalogs", "off.json"), "utf8"));
    return strings(v);
  } catch {
    return [];
  }
}

function isCheckout(path: string): boolean {
  try {
    return statSync(path).isDirectory() && (existsSync(join(path, ".git")) || existsSync(join(path, "HEAD")));
  } catch {
    return false;
  }
}

// ---------------------------------------------------------------------------
// The tools
// ---------------------------------------------------------------------------

const fail = (text: string): ToolOutput => ({ isError: true, text });

/** Runs a tool body, turning a DashboardError (a refusal with a reason) into a plain error result. */
async function refusals(body: () => Promise<ToolOutput>): Promise<ToolOutput> {
  try {
    return await body();
  } catch (error) {
    if (error instanceof DashboardError) return fail(error.message);
    throw error;
  }
}

export const listCatalogsSchema = {};

export async function listCatalogs(): Promise<ToolOutput> {
  const list = catalogs();
  if (registryDatasets() === null) {
    return {
      text:
        "This build of govbot has no catalog registry yet, so there is no list of catalogs to offer. " +
        "Tell the person; they can update govbot (Settings in Govbot Desktop) and try again.",
      data: { catalogs: [] },
    };
  }
  const lines = ["Catalogs a dashboard can name in dashboard.json `catalogs` (installed first):", ""];
  for (const c of list) {
    const extra = [
      c.installed ? "installed" : "not installed (the dashboard tab will offer to install it)",
      `kind ${c.kind}`,
      c.types.length ? `query types: ${c.types.join(", ")}` : "no query types",
      c.needsKey ? `needs the person's ${c.needsKey} key, saved in Settings` : "",
    ].filter(Boolean);
    lines.push(`- \`${c.id}\`: ${c.title}. ${extra.join("; ")}.`);
    if (c.description) lines.push(`  ${c.description}`);
  }
  lines.push(
    "",
    "If what the person wants isn't in any catalog, build what you can, say plainly what is missing, " +
      "and tell them they can request a catalog from the + tab. Never fetch it yourself.",
  );
  return { text: lines.join("\n"), data: { catalogs: list } };
}

export const dashboardGuideSchema = {};

export async function dashboardGuide(): Promise<ToolOutput> {
  return {
    text: [
      "Follow the first document (the govbot way) for every dashboard. The second is the exact contract: the manifest, the catalogs and the bridge messages.",
      "",
      GOVBOT_WAY,
      "",
      "---",
      "",
      CONTRACT,
    ].join("\n"),
  };
}

const catalogRef = z.object({
  id: z.string().describe("A catalog id from list_catalogs."),
  required: z.boolean().describe("True if the dashboard can't show anything without it."),
});

export const createDashboardSchema = {
  id: z
    .string()
    .describe("The dashboard's id and folder name: lowercase letters, digits and dashes, like `housing-votes`."),
  name: z
    .string()
    // nameProblem, not .max(): it counts characters the way the tab bar does, after removing
    // invisible ones and trimming (zod's .max counts UTF-16 units of the raw text).
    .superRefine((n, ctx) => {
      const why = nameProblem(n);
      if (why) ctx.addIssue({ code: "custom", message: why });
    })
    .describe("The tab's name, 1 to 40 characters, short and plain, like `Housing votes`. Not For You, Explore, Settings or Add."),
  description: z.string().max(200).describe("One line saying what it shows."),
  catalogs: z.array(catalogRef).describe("The catalogs it reads, from list_catalogs."),
  listens: z
    .array(z.enum(["location", "issues"]))
    .optional()
    .describe("Settings it needs: `location` (districts only, never an address) and/or `issues`."),
};

interface CreateArgs {
  id: string;
  name: string;
  description: string;
  catalogs: Array<{ id: string; required: boolean }>;
  listens?: Array<"location" | "issues">;
}

export async function createDashboard(args: CreateArgs): Promise<ToolOutput> {
  return refusals(async () => {
    const idIssue = idProblem(args.id);
    if (idIssue) return fail(idIssue);
    const nameIssue = nameProblem(args.name);
    if (nameIssue) return fail(nameIssue);
    const known = registryDatasets() ? new Set(catalogs().map((c) => c.id)) : null;
    const unknown = known ? args.catalogs.filter((c) => !known.has(c.id)).map((c) => c.id) : [];
    if (unknown.length) {
      return fail(`Not in the catalog registry: ${unknown.join(", ")}. Call list_catalogs for the ids that exist.`);
    }

    await workspace.ensure();
    const parent = dashboardsDir();
    const parentInfo = await lstat(parent).catch(() => null);
    if (!parentInfo) await mkdir(parent);
    const dir = dashboardDir(args.id);
    if (await lstat(dir).catch(() => null)) {
      return fail(`A dashboard "${args.id}" already exists at ${dir}. Change its files with write_dashboard_file, or pick another id.`);
    }
    await mkdir(dir);
    try {
      return await fillDashboard(args, dir);
    } catch (error) {
      // Only this call made the folder: no half-made dashboard is left behind.
      await rm(dir, { recursive: true, force: true });
      throw error;
    }
  });
}

/** The starter and dashboard.json, into the new, empty `dir`. */
async function fillDashboard(args: CreateArgs, dir: string): Promise<ToolOutput> {
  const files = STARTER;
  const starterManifest = files["dashboard.json"] ? (JSON.parse(files["dashboard.json"]) as Record<string, unknown>) : {};
  // The starter's own author and listens are about the starter, not this dashboard.
  const { listens: _starterListens, author: _starterAuthor, ...base } = starterManifest;
  const manifest = {
    ...base,
    id: args.id,
    name: args.name,
    version: "0.1.0",
    description: args.description,
    entry: typeof base.entry === "string" ? base.entry : "index.html",
    bridge: 1,
    catalogs: args.catalogs,
    ...(args.listens?.length ? { listens: args.listens } : {}),
  };
  const written: string[] = [];
  for (const [path, content] of Object.entries(files)) {
    if (path === "dashboard.json") continue;
    await writeDashboardFile(args.id, path, content);
    written.push(path);
  }
  await writeDashboardFile(args.id, "dashboard.json", JSON.stringify(manifest, null, 2) + "\n");
  written.push("dashboard.json");

  return {
    text: [
      `Created the dashboard "${args.name}" at ${dir}`,
      `Files: ${written.sort().join(", ")}.`,
      "",
      "Next: if you haven't, call dashboard_guide and follow it. Change files with write_dashboard_file, " +
        "then run check_dashboard and fix everything it reports. Govbot Desktop shows the tab as Draft until the check passes.",
    ].join("\n"),
    data: { id: args.id, folder: dir, files: written },
  };
}

export const writeDashboardFileSchema = {
  id: z.string().describe("The dashboard's id, as given to create_dashboard."),
  path: z
    .string()
    .describe("Where in the dashboard's folder, with forward slashes: `index.html`, `js/chart.js`. No absolute paths or `..`."),
  content: z.string().describe("The whole file's text (at most 1 MB). It replaces the file if it exists."),
};

export async function writeDashboardFileTool(args: { id: string; path: string; content: string }): Promise<ToolOutput> {
  return refusals(async () => {
    const { bytes } = await writeDashboardFile(args.id, args.path, args.content);
    return {
      text: `Wrote ${args.path} (${bytes} bytes) in ${dashboardDir(args.id)}.`,
      data: { id: args.id, path: args.path, bytes },
    };
  });
}

export const checkDashboardSchema = {
  id: z.string().describe("The dashboard's id."),
};

/** What `govbot dash check --json` prints (DASHBOARDS.md, "The source checker"). */
interface CheckResult {
  ok: boolean;
  errors: number;
  warnings: number;
  findings: Array<{ level: "error" | "warning"; rule?: string; file?: string; line?: number; message: string }>;
}

/** `govbot dash check <folder> --json`, as the tool's answer. */
export async function checkDashboard(args: { id: string }): Promise<ToolOutput> {
  return refusals(async () => {
    const dir = await realDashboardDir(args.id);
    const result = await govbot.run(["dash", "check", dir, "--json"], { timeoutMs: 60_000 });
    let parsed: CheckResult | null = null;
    try {
      const value = JSON.parse(result.stdout) as CheckResult;
      if (typeof value.ok === "boolean" && Array.isArray(value.findings)) parsed = value;
    } catch {
      // Not the JSON answer: handled below.
    }
    if (!parsed) {
      if (/unrecognized subcommand|unexpected argument|invalid value 'dash'/i.test(result.stderr)) {
        return fail(
          "This govbot can't check dashboards yet (it has no `govbot dash check`). Tell the person the check " +
            "couldn't run and that the tab will stay a Draft until govbot is updated; don't call the dashboard finished.",
        );
      }
      return fail(`\`govbot dash check\` didn't answer as expected (exit ${result.code}).\n\n${(result.stderr || result.stdout).slice(-2000)}`);
    }
    const list = (level: string) =>
      parsed!.findings
        .filter((f) => f.level === level)
        .map((f) => `- ${f.file ? `${f.file}${f.line ? `:${f.line}` : ""}: ` : ""}${f.message}${f.rule ? ` (${f.rule})` : ""}`);
    const warnings = list("warning");
    const warningLines = warnings.length ? ["", "Warnings (they don't keep it a Draft, but fix them if you can):", ...warnings] : [];
    if (parsed.ok) {
      return {
        text: [`${args.id} passes the dashboard check. Govbot Desktop will show it without the Draft label.`, ...warningLines].join("\n"),
        data: parsed,
      };
    }
    const lines = [`${args.id} doesn't pass the dashboard check yet. Fix each of these errors, then check again:`, "", ...list("error"), ...warningLines];
    return { isError: true, text: lines.join("\n"), data: parsed };
  });
}

export { CONTRACT, GOVBOT_WAY };
