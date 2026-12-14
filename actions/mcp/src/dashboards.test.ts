/**
 * Dashboards Claude writes: the path rules, and that a write can't leave its dashboard's
 * folder by any route (absolute paths, `..`, links to folders or files, hard links).
 */

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  chmodSync,
  existsSync,
  linkSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

import { z } from "zod";

import {
  catalogs,
  checkDashboard,
  cloneFolder,
  createDashboard,
  createDashboardSchema,
  dashboardDir,
  idProblem,
  MAX_ENTRIES,
  MAX_FILE_BYTES,
  MAX_NAME,
  nameProblem,
  pathProblem,
  writeDashboardFile,
  writeDashboardFileTool,
} from "./dashboards.js";

const scratch = mkdtempSync(join(tmpdir(), "govbot-mcp-dash-"));
const ws = join(scratch, "workspace");
process.env.GOVBOT_WORKSPACE = ws;
const outside = join(scratch, "outside");
mkdirSync(outside);
const windows = process.platform === "win32";

/** A link to a folder: a junction on Windows (no admin needed), a symlink elsewhere. */
function linkDir(target: string, path: string): void {
  symlinkSync(target, path, windows ? "junction" : "dir");
}

/** A file symlink, or false where the OS won't let this user make one (Windows without Developer Mode). */
function linkFile(target: string, path: string): boolean {
  try {
    symlinkSync(target, path, "file");
    return true;
  } catch (error) {
    if (windows && (error as NodeJS.ErrnoException).code === "EPERM") return false;
    throw error;
  }
}

function makeDashboard(id: string): string {
  const dir = dashboardDir(id);
  mkdirSync(dir, { recursive: true });
  return dir;
}

test("dashboard ids follow the contract", () => {
  for (const ok of ["housing-votes", "a", "x9", "0-start"]) assert.equal(idProblem(ok), null, ok);
  for (const bad of ["", "-x", "Housing", "a_b", "a.b", "../x", "a/b", "x".repeat(64), "for-you", "explore"]) {
    assert.notEqual(idProblem(bad), null, bad);
  }
});

test("paths stay inside the folder and hold on Windows", () => {
  for (const ok of ["index.html", "js/chart.js", "css/site.css", "data/notes.txt", "a-b_c.d.json", "img/logo.svg"]) {
    assert.equal(pathProblem(ok), null, ok);
  }
  const refused = [
    "",
    "/etc/passwd.txt",
    "C:/Windows/x.html",
    "c:x.html",
    "js\\chart.js",
    "\\\\server\\share\\x.html",
    "../x.html",
    "js/../../x.html",
    "./index.html",
    "js//x.js",
    "js/",
    ".git/config.json",
    "js/.hidden.js",
    "con.html",
    "CON",
    "nul.txt",
    "lpt1.js",
    "COM\u00b9.js",
    "aux .html",
    "a:b.html",
    "index.html:stream.txt",
    "x?.html",
    "tab\there.html",
    "index.html.",
    "index.html ",
    "run.exe",
    "go.bat",
    "link.lnk",
    "noext",
    `${"d/".repeat(70)}x.js`,
    `${"n".repeat(70)}.js`,
    // Names a coding agent reads as instructions, at any depth and in any case.
    "CLAUDE.md",
    "claude.local.md",
    "js/Claude.md",
    "AGENTS.md",
    "REQUEST.md",
    "GOVBOT_WAY.md",
    "DASHBOARDS.md",
    "notes.md",
    ".claude/settings.json",
    ".mcp.json",
    // Non-ASCII names, including look-alikes and right-to-left marks.
    "caf\u00e9.html",
    "index\u202Elmth.js",
    "zero\u200Bwidth.js",
    // Files build tools run code from: a later `npm install` would run them.
    "package.json",
    "Package.JSON",
    "node_modules/x.js",
    "vite.config.js",
    "js/eslint.config.mjs",
    "deno.json",
    "gulpfile.js",
    "Gulpfile.mjs",
    "karma.conf.js",
    "js/bs-config.js",
    "nodemon.json",
    "requirements.txt",
  ];
  for (const bad of refused) assert.notEqual(pathProblem(bad), null, JSON.stringify(bad));
});

test("a file is written inside its dashboard, folders and all, with nothing left over", async () => {
  const dir = makeDashboard("writes");
  await writeDashboardFile("writes", "js/lib/chart.js", "export const x = 1;\n");
  assert.equal(readFileSync(join(dir, "js", "lib", "chart.js"), "utf8"), "export const x = 1;\n");
  await writeDashboardFile("writes", "js/lib/chart.js", "export const x = 2;\n");
  assert.equal(readFileSync(join(dir, "js", "lib", "chart.js"), "utf8"), "export const x = 2;\n");
  assert.deepEqual(readdirSync(join(dir, "js", "lib")), ["chart.js"], "a temporary file was left behind");
});

test("writing to a dashboard that doesn't exist is refused, and makes no folder", async () => {
  const out = await writeDashboardFileTool({ id: "nope", path: "index.html", content: "x" });
  assert.equal(out.isError, true);
  assert.match(out.text, /no dashboard "nope"/);
  assert.equal(existsSync(dashboardDir("nope")), false);
});

test("a link to a folder outside can't be written through", async () => {
  const dir = makeDashboard("dirlink");
  linkDir(outside, join(dir, "js"));
  const out = await writeDashboardFileTool({ id: "dirlink", path: "js/evil.js", content: "x" });
  assert.equal(out.isError, true, out.text);
  assert.deepEqual(readdirSync(outside), []);
});

test("a dashboard folder that is itself a link is refused", async () => {
  mkdirSync(join(ws, "dashboards"), { recursive: true });
  linkDir(outside, dashboardDir("linked"));
  const out = await writeDashboardFileTool({ id: "linked", path: "index.html", content: "x" });
  assert.equal(out.isError, true, out.text);
  assert.deepEqual(readdirSync(outside), []);
});

test("a file link isn't followed, and a hard link isn't replaced", async (t) => {
  const dir = makeDashboard("filelinks");
  const secret = join(outside, "secret.txt");
  writeFileSync(secret, "keep");

  linkSync(secret, join(dir, "hard.txt"));
  const hard = await writeDashboardFileTool({ id: "filelinks", path: "hard.txt", content: "changed" });
  assert.equal(hard.isError, true, hard.text);
  assert.equal(readFileSync(secret, "utf8"), "keep");

  if (!linkFile(secret, join(dir, "soft.txt"))) {
    t.diagnostic("file symlinks need Developer Mode on Windows; skipped that half");
    return;
  }
  const soft = await writeDashboardFileTool({ id: "filelinks", path: "soft.txt", content: "changed" });
  assert.equal(soft.isError, true, soft.text);
  assert.equal(readFileSync(secret, "utf8"), "keep");
});

test("the size caps hold per file and per dashboard", async () => {
  makeDashboard("big");
  const tooBig = await writeDashboardFileTool({ id: "big", path: "a.txt", content: "x".repeat(MAX_FILE_BYTES + 1) });
  assert.equal(tooBig.isError, true);
  const mb = "x".repeat(MAX_FILE_BYTES);
  for (let i = 0; i < 10; i++) await writeDashboardFile("big", `part${i}.txt`, mb);
  const over = await writeDashboardFileTool({ id: "big", path: "part10.txt", content: "y" });
  assert.equal(over.isError, true);
  assert.match(over.text, /limit/);
  // Replacing a file counts its new size, not both.
  assert.equal((await writeDashboardFileTool({ id: "big", path: "part0.txt", content: "small" })).isError, undefined);
});

test("a dashboard holds at most MAX_ENTRIES files and folders, empty ones included", async () => {
  const dir = makeDashboard("many");
  for (let i = 0; i < MAX_ENTRIES; i++) writeFileSync(join(dir, `f${i}.txt`), "");
  const over = await writeDashboardFileTool({ id: "many", path: "one-more.txt", content: "" });
  assert.equal(over.isError, true);
  assert.match(over.text, /files and folders/);
  // Replacing a file that is there is still fine.
  assert.equal((await writeDashboardFileTool({ id: "many", path: "f0.txt", content: "x" })).isError, undefined);
});

test("the entry cap counts the folders a write would make, and a refused write makes none", async () => {
  const dir = makeDashboard("nearly");
  const have = readdirSync(dir).length;
  for (let i = have; i < MAX_ENTRIES - 2; i++) writeFileSync(join(dir, `f${i}.txt`), "");
  const before = readdirSync(dir).length;
  const deep = await writeDashboardFileTool({ id: "nearly", path: "a/b/c.txt", content: "" });
  assert.equal(deep.isError, true);
  assert.match(deep.text, /would add 3/);
  assert.equal(readdirSync(dir).length, before, "no empty folders left behind");
  assert.equal((await writeDashboardFileTool({ id: "nearly", path: "a/c.txt", content: "" })).isError, undefined);
});

test("a dashboard's name follows the tab bar's rule", () => {
  assert.equal(nameProblem("Housing votes"), null);
  assert.equal(nameProblem("é".repeat(MAX_NAME)), null);
  for (const bad of ["", "  ", "x".repeat(MAX_NAME + 1), "Settings", "EXPLORE", "for you", "+", "Sett\u00ADings", "Explore\u200B"]) {
    assert.notEqual(nameProblem(bad), null, JSON.stringify(bad));
  }
});

test("dashboard.json must parse, name its folder and keep entry inside", async () => {
  makeDashboard("manifest");
  const write = (content: string) => writeDashboardFileTool({ id: "manifest", path: "dashboard.json", content });
  assert.equal((await write("{not json")).isError, true);
  assert.equal((await write('{"id": "other"}')).isError, true);
  assert.equal((await write('{"id": "manifest", "entry": "../index.html"}')).isError, true);
  assert.equal((await write('{"id": "manifest", "name": "Settings", "entry": "index.html"}')).isError, true);
  assert.equal((await write(`{"id": "manifest", "name": "${"x".repeat(41)}", "entry": "index.html"}`)).isError, true);
  assert.equal((await write('{"id": "manifest", "name": "Manifest", "entry": "index.html"}')).isError, undefined);
  // Another spelling is the same file on macOS and Windows, so it is checked too.
  const shouted = await writeDashboardFileTool({ id: "manifest", path: "DASHBOARD.JSON", content: '{"id": "explore"}' });
  assert.equal(shouted.isError, true);
});

test("create_dashboard makes the folder and manifest, and never touches an existing one", async () => {
  const args = {
    id: "housing-votes",
    name: "Housing votes",
    description: "How my state rep voted on housing bills.",
    catalogs: [{ id: "legislation-il", required: true }],
    listens: ["location" as const],
  };
  const out = await createDashboard(args);
  assert.equal(out.isError, undefined, out.text);
  const manifest = JSON.parse(readFileSync(join(dashboardDir("housing-votes"), "dashboard.json"), "utf8"));
  assert.equal(manifest.id, "housing-votes");
  assert.equal(manifest.bridge, 1);
  assert.deepEqual(manifest.catalogs, args.catalogs);
  assert.deepEqual(manifest.listens, ["location"]);
  assert.ok(existsSync(join(dashboardDir("housing-votes"), manifest.entry)));

  writeFileSync(join(dashboardDir("housing-votes"), "index.html"), "mine");
  const again = await createDashboard(args);
  assert.equal(again.isError, true);
  assert.equal(readFileSync(join(dashboardDir("housing-votes"), "index.html"), "utf8"), "mine");

  assert.equal((await createDashboard({ ...args, id: "explore" })).isError, true);
  const named = async (name: string) => (await createDashboard({ ...args, id: "named-one", name })).isError;
  assert.equal(await named("Explore"), true, "a built-in tab's name");
  assert.equal(await named("x".repeat(41)), true, "over 40 characters");
  assert.equal(await named("   "), true);
  // The input schema counts as the tab bar does: 40 characters after trimming, not UTF-16 units.
  const nameOk = (name: string) => z.object(createDashboardSchema).shape.name.safeParse(name).success;
  assert.equal(nameOk("🏠".repeat(40)), true, "40 characters that are 80 UTF-16 units");
  assert.equal(nameOk(` ${"x".repeat(40)} `), true, "spaces around are trimmed");
  assert.equal(nameOk("x".repeat(41)), false);
  assert.equal(nameOk("Ex\u200Bplore"), false, "an invisible character doesn't hide a built-in name");
  assert.equal((await createDashboard({ ...args, id: "../up" })).isError, true);
  assert.equal(existsSync(join(ws, "up")), false);
});

test("a repo is looked for in the folder govbot clone puts it in (the CLI's table)", () => {
  const table = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "..", "..", "govbot", "src", "locale_generated.rs"), "utf8");
  const pairs = [...table.matchAll(/\("([a-z0-9-]+\/[^"]+)", "([^"]+)"\)/g)].map((m) => [m[1]!, m[2]!] as const);
  assert.ok(pairs.length > 50, `the table has the data repos (${pairs.length})`);
  assert.ok(pairs.some(([repo]) => repo.startsWith("govbot-history/")), "and history repos");
  for (const [repo, folder] of pairs) assert.equal(cloneFolder(repo), folder, repo);

  // A state whose earlier sessions are its old history repo plus session archives.
  const ws = join(scratch, "history-ws");
  const registry = {
    dataset: [{ identifier: "legislation-al", title: "Alabama", "x-govbot": { kind: "git", types: ["bills"], repos: ["govbot-history/al-legislation-data", "govbot-archive/al-2025rs"] } }],
  };
  mkdirSync(join(ws, "govbot_data", "repos", "al-2025rs", ".git"), { recursive: true });
  assert.equal(catalogs(ws, registry)[0]!.installed, false);
  mkdirSync(join(ws, "govbot_data", "repos", "al-legislation", ".git"), { recursive: true });
  const al = catalogs(ws, registry)[0]!;
  assert.equal(al.installed, true);
  assert.ok(al.lookedAt.includes(join(ws, "govbot_data", "repos", "al-legislation")));
});

test("a catalog is installed where the app keeps it", () => {
  const ws = join(scratch, "catalog-ws");
  const data = join(ws, "govbot_data");
  const registry = {
    dataset: [
      { identifier: "legislation-tx", title: "Texas", "x-govbot": { kind: "git", types: ["bills"], repos: ["govbot-data/tx-90r"], earlier_repos: ["govbot-archive/tx-891", "govbot-archive/tx-892"] } },
      { identifier: "legislation-il", title: "Illinois", "x-govbot": { kind: "git", types: ["bills"], repos: ["govbot-data/il-104th", "govbot-data/il-history"] } },
      { identifier: "fec-donors", title: "FEC", "x-govbot": { kind: "live", types: ["totals"], needs_key: "fec" } },
      { identifier: "federal-executive-orders", title: "EOs", "x-govbot": { kind: "live" } },
      { identifier: "il-elections", title: "Elections", "x-govbot": { kind: "live" } },
      { identifier: "chi-council", title: "Chicago", "x-govbot": { kind: "zip", types: ["bills"] } },
      { identifier: "Bad Id", title: "skipped" },
    ],
  };
  mkdirSync(join(data, "repos", "il-104th", ".git"), { recursive: true });
  const byId = () => Object.fromEntries(catalogs(ws, registry).map((c) => [c.id, c]));
  const before = byId();
  assert.equal(before["legislation-il"]!.installed, false, "one of two repos is not enough");
  for (const id of ["legislation-tx", "fec-donors", "federal-executive-orders", "il-elections", "chi-council"]) assert.equal(before[id]!.installed, false, id);

  // The real registry names them as data: Illinois's earlier sessions are its history repo
  // (described "(history)", which matching the text "(archive)" missed).
  const il = (catalogs(join(scratch, "real-ws")).find((c) => c.id === "legislation-il"))!;
  assert.equal(il.installed, false);
  mkdirSync(join(scratch, "real-ws", "govbot_data", "repos", "il-legislation", ".git"), { recursive: true });
  assert.equal(catalogs(join(scratch, "real-ws")).find((c) => c.id === "legislation-il")!.installed, true, "IL with only its earlier sessions");

  // Only earlier sessions downloaded counts, as the app reads them; half of them does not.
  mkdirSync(join(data, "repos", "tx-891", ".git"), { recursive: true });
  assert.equal(byId()["legislation-tx"]!.installed, false, "one of two earlier sessions is not enough");
  mkdirSync(join(data, "repos", "tx-892", ".git"), { recursive: true });
  assert.equal(byId()["legislation-tx"]!.installed, true);

  mkdirSync(join(data, "repos", "il-history", ".git"), { recursive: true });
  mkdirSync(join(data, "repos", "chi-legislation"), { recursive: true });
  mkdirSync(join(data, "exec_orders"), { recursive: true });
  writeFileSync(join(data, "exec_orders", "federal.json"), "{}");
  mkdirSync(join(data, "catalogs"), { recursive: true });
  writeFileSync(join(data, "catalogs", "il-elections.json"), "{}");
  mkdirSync(join(ws, "donors"), { recursive: true });
  writeFileSync(join(ws, "donors", "H123456.json"), "{}");
  const list = byId();
  for (const id of ["legislation-il", "fec-donors", "federal-executive-orders", "il-elections", "chi-council"]) assert.equal(list[id]!.installed, true, id);
  assert.equal(list["fec-donors"]!.needsKey, "fec");
  assert.deepEqual(list["federal-executive-orders"]!.lookedAt, [join(data, "exec_orders", "federal.json")]);
  assert.equal(list["Bad Id"], undefined);

  // Turned off in Settings: not installed, whatever is saved.
  writeFileSync(join(data, "catalogs", "off.json"), JSON.stringify(["il-elections"]));
  assert.equal(byId()["il-elections"]!.installed, false);
  assert.equal(byId()["federal-executive-orders"]!.installed, true);
  assert.deepEqual(catalogs(ws, null), []);
});

test("check_dashboard reports dash check's findings, and says when this govbot can't check", { skip: windows && "the stub CLI is an sh script" }, async () => {
  makeDashboard("checked");
  const stub = join(scratch, "govbot-stub");
  const answer = join(scratch, "answer.txt");
  writeFileSync(stub, `#!/bin/sh\ncat "${answer}"\nexit 1\n`);
  chmodSync(stub, 0o755);
  process.env.GOVBOT_BIN = stub;

  // The shape `govbot dash check --json` prints (DASHBOARDS.md).
  const warning = { level: "warning", rule: "no-h1", file: "index.html", line: 3, message: "no <h1>" };
  const error = { level: "error", rule: "no-network", file: "index.html", line: 12, message: "fetch() is not allowed" };
  writeFileSync(answer, JSON.stringify({ folder: "x", id: "checked", ok: false, errors: 1, warnings: 1, findings: [error, warning] }));
  const bad = await checkDashboard({ id: "checked" });
  assert.equal(bad.isError, true);
  assert.match(bad.text, /errors[^]*index\.html:12: fetch\(\) is not allowed \(no-network\)[^]*Warnings[^]*no <h1>/);

  writeFileSync(answer, JSON.stringify({ ok: true, errors: 0, warnings: 1, findings: [warning] }));
  const passed = await checkDashboard({ id: "checked" });
  assert.equal(passed.isError, undefined, "warnings don't fail the check");
  assert.match(passed.text, /passes[^]*Warnings[^]*no <h1>/);

  // An answer in any other shape is not read as a pass.
  writeFileSync(answer, JSON.stringify({ ok: true, problems: [] }));
  assert.equal((await checkDashboard({ id: "checked" })).isError, true);

  writeFileSync(stub, "#!/bin/sh\necho \"error: unrecognized subcommand 'dash'\" >&2\nexit 2\n");
  const old = await checkDashboard({ id: "checked" });
  assert.equal(old.isError, true);
  assert.match(old.text, /can't check dashboards yet/);
  delete process.env.GOVBOT_BIN;
});

test("the embedded guide, contract, registry and starter match the repo", () => {
  const script = join(dirname(fileURLToPath(import.meta.url)), "..", "scripts", "embed-dashboard-files.mjs");
  const run = spawnSync(process.execPath, [script, "--check"], { encoding: "utf8" });
  assert.equal(run.status, 0, run.stderr);
});

test("the tab-name rule holds to the shared cases (look-alikes of the built-in tabs are refused)", () => {
  const cases = JSON.parse(readFileSync(new URL("../../../apps/desktop/dashboards/name-rule-cases.json", import.meta.url), "utf8"));
  for (const n of cases.refused) assert.notEqual(nameProblem(n), null, JSON.stringify(n));
  for (const n of cases.allowed) assert.equal(nameProblem(n), null, JSON.stringify(n));
});
