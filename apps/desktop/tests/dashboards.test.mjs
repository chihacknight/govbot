// `npm test`: the tab bar's dashboards (src/dashboards.ts) and Create your own with Claude
// (src/dashboards/create.ts).
import { test } from "node:test";
import assert from "node:assert/strict";
import { dashIdOf, dashScreen, menuMove, tabMove, readListing, screenAfterList } from "../src/dashboards.ts";
import { builtLine, claudeDesktopPrompt, copiedLine, draftReason, idFor } from "../src/dashboards/create.ts";

const d = (id) => ({ id, name: id, version: "", description: "", icon: "" });

test("a dashboard's screen name round-trips, built-in screens are not dashboards", () => {
  assert.equal(dashIdOf(dashScreen("housing-votes")), "housing-votes");
  for (const s of ["home", "explorer", "settings", "add"]) assert.equal(dashIdOf(s), null);
});

test("a removed dashboard's tab sends you back to For You; others stay", () => {
  assert.equal(screenAfterList("dash:gone", [d("a")]), "home");
  assert.equal(screenAfterList("dash:a", [d("a")]), "dash:a");
  assert.equal(screenAfterList("explorer", []), "explorer");
  assert.equal(screenAfterList("add", []), "add");
});

test("a listing from the host keeps only well-formed entries", () => {
  assert.deepEqual(readListing(null), { dashboards: [], problems: [] });
  assert.deepEqual(readListing({ dashboards: "x", problems: 3 }), { dashboards: [], problems: [] });
  const l = readListing({ dashboards: [d("a"), { id: 1 }, null], problems: [{ folder: "b", message: "m" }, {}] });
  assert.deepEqual(l.dashboards.map((x) => x.id), ["a"]);
  assert.equal(l.problems.length, 1);
});

test("menu keys wrap, and other keys are left alone", () => {
  assert.equal(menuMove("ArrowDown", 3, 4), 0);
  assert.equal(menuMove("ArrowUp", 0, 4), 3);
  assert.equal(menuMove("ArrowUp", -1, 4), 3, "nothing focused yet: Up lands on the last item");
  assert.equal(menuMove("Home", 2, 4), 0);
  assert.equal(menuMove("End", 0, 4), 3);
  assert.equal(menuMove("a", 0, 4), null);
  assert.equal(menuMove("ArrowDown", 0, 0), null);
});

const ID = /^[a-z0-9][a-z0-9-]{0,62}$/;

test("an id comes from the name and always fits the contract", () => {
  assert.equal(idFor("Housing votes"), "housing-votes");
  assert.equal(idFor("  José's rent & eviction bills!  "), "jose-s-rent-eviction-bills");
  assert.equal(idFor("Explore"), "explore-2", "built-in tab names are taken");
  assert.equal(idFor("Housing votes", ["housing-votes", "housing-votes-2"]), "housing-votes-3");
  assert.equal(idFor("住宅"), "my-dashboard");
  assert.equal(idFor("---"), "my-dashboard");
  for (const name of ["x".repeat(200), "a ".repeat(100), "Ünïcödé — ‘quotes’", "../../etc", "C:\\Windows", "con"]) {
    assert.match(idFor(name, ["x".repeat(55)]), ID, name);
  }
});

test("the Claude Desktop prompt names every dashboard tool in order and says no fetching", () => {
  const p = claudeDesktopPrompt({ name: " Housing votes ", request: "How my rep voted on housing.\n" });
  assert.match(p, /called "Housing votes"/);
  assert.match(p, /How my rep voted on housing\.\n/);
  const order = ["dashboard_guide", "list_catalogs", "create_dashboard", "write_dashboard_file", "check_dashboard"].map((t) => p.indexOf(t));
  assert.ok(order.every((at, i) => at > 0 && (i === 0 || at > order[i - 1])), order.join(","));
  assert.match(p, /instead of fetching/);
  assert.doesNotMatch(p, /\u2014/, "no em dashes");
});

test("status lines say what happened and what's next", () => {
  assert.match(copiedLine(true), /Paste it into a new chat in Claude Desktop/);
  assert.match(copiedLine(false), /copy it/);
  assert.match(builtLine("/home/a/govbot-workspace/dashboards/x"), /dashboards\/x and opened Claude Code/);
});

test("a dashboard is a Draft until the check runs and finds no errors; warnings don't count", () => {
  assert.equal(draftReason({ ran: true, ok: true, errors: 0, message: "" }), "");
  assert.match(draftReason({ ran: true, ok: false, errors: 1, message: "" }), /found 1 error\./);
  assert.match(draftReason({ ran: true, ok: false, errors: 3, message: "" }), /found 3 errors/);
  assert.match(draftReason({ ran: false, ok: false, errors: 0, message: "This govbot can't check dashboards yet." }), /didn't run: This govbot/);
});

test("tab row keys: Left and Right wrap, Home and End jump, others are left alone", () => {
  assert.equal(tabMove("ArrowRight", 3, 4), 0);
  assert.equal(tabMove("ArrowLeft", 0, 4), 3);
  assert.equal(tabMove("ArrowLeft", 2, 4), 1);
  assert.equal(tabMove("Home", 2, 4), 0);
  assert.equal(tabMove("End", 0, 4), 3);
  assert.equal(tabMove("ArrowDown", 0, 4), null);
  assert.equal(tabMove("ArrowRight", 0, 0), null);
});

test("a dashboard's name is held to the host's rule before anything is made", async () => {
  const { nameProblem, MAX_NAME } = await import("../src/dashboards/create.ts");
  assert.equal(nameProblem(""), "");
  assert.equal(nameProblem("Housing votes"), "");
  assert.equal(nameProblem("x".repeat(MAX_NAME)), "");
  assert.match(nameProblem("x".repeat(MAX_NAME + 1)), /40 characters or fewer/);
  assert.match(nameProblem(" For You "), /already/);
  assert.match(nameProblem("EXPLORE"), /already/);
  assert.match(nameProblem("+"), /already/);
  assert.match(nameProblem("Sett\u00ADings"), /already/, "cleaned as the app cleans it");
});

test("the tab-name rule holds to the shared cases (look-alikes of the built-in tabs are refused)", async () => {
  const { nameProblem } = await import("../src/dashboards/create.ts");
  const { readFileSync } = await import("node:fs");
  const cases = JSON.parse(readFileSync(new URL("../dashboards/name-rule-cases.json", import.meta.url), "utf8"));
  for (const n of cases.refused) assert.notEqual(nameProblem(n), "", JSON.stringify(n));
  for (const n of cases.allowed) assert.equal(nameProblem(n), "", JSON.stringify(n));
});
