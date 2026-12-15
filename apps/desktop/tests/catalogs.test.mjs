import { test } from "node:test";
import assert from "node:assert/strict";
import { busy, creditFor, keepSizes, keyNote, metaLine, removeWarning, sections, usedByLine } from "../src/catalogs/catalogs.ts";

// Shaped like `catalogs_list` (src-tauri/src/catalogs.rs).
const status = (s = {}) => ({ installed: false, supported: true, size_bytes: null, updated: null, fetched_at: null, stale: false, holds: null, has_key: null, used_by: [], ...s });
const cat = (id, title, kind, s, more = {}) => ({ id, title, description: "", kind, types: ["x"], status: status(s), ...more });
const now = Math.floor(Date.now() / 1000);

const il = cat("legislation-il", "Illinois legislation", "git", { installed: true, size_bytes: 812e6, updated: now, holds: "104th", part: "current", used_by: [{ id: "housing-votes", name: "Housing votes", required: true }] });
const al = cat("legislation-al", "Alabama legislation", "git", {});
const eo = cat("federal-executive-orders", "Federal executive orders", "live", { installed: true, size_bytes: 90e3, updated: now - 3 * 86400, holds: "200 recent orders", stale: true });
const fec = cat("fec-donors", "Campaign money for members of Congress", "live", { has_key: false }, { needs_key: "fec" });
const chi = cat("chi-council", "Chicago City Council", "zip", {});
const job = (key, state = "running") => ({ id: key, key, state });

test("saved catalogs come first; states not downloaded are left to the list of states", () => {
  const { saved, offered } = sections([eo, al, fec, il, chi]);
  assert.deepEqual(saved.map((c) => c.id), ["federal-executive-orders", "legislation-il"]);
  assert.deepEqual(offered.map((c) => c.id), ["fec-donors", "chi-council"], "by title: Campaign before Chicago");
});

test("the line says what it holds, how big and how fresh", () => {
  assert.equal(metaLine(il), "104th · 812 MB · updated today");
  assert.equal(metaLine(eo), "200 recent orders · 90 KB · fetched 3 days ago · out of date");
  assert.equal(metaLine(fec), "Not fetched yet.");
  assert.equal(metaLine(chi), "Not on this computer.");
  assert.match(metaLine(cat("x", "X", "live", { supported: false })), /Update Govbot Desktop/);
});

test("removing names the dashboards that use it, and what each will do", () => {
  assert.equal(usedByLine(il), "Used by Housing votes");
  assert.equal(usedByLine(eo), "No dashboard uses it yet");
  assert.equal(removeWarning(il), "Remove Illinois legislation from this computer? Housing votes needs it and will show “Needs: Illinois legislation” until you add it again.");
  const by = (...u) => ({ ...il, status: { ...il.status, used_by: u } });
  assert.match(removeWarning(by({ id: "a", name: "A", required: true }, { id: "b", name: "B", required: true }, { id: "c", name: "C", required: true })), /A, B and C need it and will show/);
  assert.equal(
    removeWarning(by({ id: "for-you", name: "For You" }, { id: "explore", name: "Explore" })),
    "Remove Illinois legislation from this computer? For You and Explore show it only while it is on this computer.",
  );
  assert.equal(
    removeWarning(by({ id: "h", name: "Housing votes", required: true }, { id: "for-you", name: "For You" })),
    "Remove Illinois legislation from this computer? Housing votes needs it and will show “Needs: Illinois legislation” until you add it again. For You shows it only while it is on this computer.",
  );
  assert.equal(removeWarning(eo), "Remove Federal executive orders from this computer? No dashboard uses it.");
});

test("a running job marks the catalog it works on", () => {
  assert.equal(busy(il, [job("download:il:current")]), "fetching");
  assert.equal(busy(il, [job("remove:il:current")]), "removing");
  assert.equal(busy(il, [job("download:wi:current")]), null);
  assert.equal(busy(eo, [job("exec_orders")]), "fetching");
  assert.equal(busy(fec, [job("fec:K000391,D000563")]), "fetching");
  assert.equal(busy(chi, [job("remove:chi:current")]), "removing");
  assert.equal(busy(cat("il-elections", "E", "live", {}), [job("catalog:il-elections")]), "fetching");
  assert.equal(busy(cat("il-elections", "E", "live", {}), [job("remove:catalog:il-elections")]), "removing");
});

test("credits and the key note", () => {
  assert.deepEqual(creditFor(il), ["states"]);
  assert.deepEqual(creditFor(chi), ["chicago", "portal"]);
  assert.deepEqual(creditFor(cat("il-elections", "E", "live", {})), []);
  assert.match(keyNote(fec), /shared demo key/);
  assert.equal(keyNote({ ...fec, status: status({ has_key: true }) }), "Uses your own FEC key.");
  assert.equal(keyNote(eo), null);
});

test("a quick re-read keeps the sizes it already knew, unless the copy changed", () => {
  const quick = (c, s = {}) => ({ ...c, status: { ...c.status, size_bytes: null, ...s } });
  assert.equal(keepSizes([quick(il)], [il])[0].status.size_bytes, 812e6);
  assert.equal(keepSizes([quick(il, { updated: now + 60 })], [il])[0].status.size_bytes, null, "updated since");
  assert.equal(keepSizes([quick(il, { installed: false })], [il])[0].status.size_bytes, null, "removed");
  assert.equal(keepSizes([quick(il)], null)[0].status.size_bytes, null);
});
