import { test } from "node:test";
import assert from "node:assert/strict";
import { createBridge, effectiveManifest, Ledger, LIMITS, requestId, rowText, sectionsFor, stampNote } from "../src/dashboards/bridge.ts";
import { toInfo } from "../src/dashboards/catalogs.ts";

const cite = (n) => ({ repo: "il-104th", commit: "abc1234", path: `country:us/state:il/sessions/104th/bills/HB${n}/metadata.json`, source_url: `https://ilga.gov/HB${n}` });
const bill = (n) => ({ identifier: `HB${n}`, title: `Housing bill ${n}`, _source: cite(n) });

const cover = { part: "current", holds: "This term's bills, votes and members", stale: false };
const none = { part: null, holds: null, stale: false };

function host({ listens = ["location"], catalogs, rows = [bill(1), bill(2), bill(3)], settings, open = true, extra = {} } = {}) {
  const calls = { query: [], open: [], resize: [] };
  const deps = {
    manifest: { id: "housing", name: "Housing", catalogs: [{ id: "legislation-il", required: true }, { id: "fec-donors" }], listens },
    catalogs: async () =>
      catalogs ?? [
        { id: "legislation-il", installed: true, updated: "2026-12-10T00:00:00.000Z", fetched_at: null, types: ["bills", "votes"], coverage: cover },
        { id: "fec-donors", installed: false, types: ["totals"] },
        { id: "chi-council", installed: true, types: ["bills"] },
      ],
    query: async (catalog, request, issues) => {
      calls.query.push({ catalog, request, issues });
      return { rows: rows.map((r) => ({ ...r })), total: rows.length, catalog: { id: catalog, modified: "2026-12-01", fetched_at: null }, ...extra };
    },
    settings: () =>
      settings ?? {
        location: { state: "il", districts: [{ ocd: "ocd-division/country:us/state:il/sldl:12", kind: "sldl", name: "House 12", address: "1 Main St" }], address: "1 Main St" },
        issues: [{ slug: "housing", label: "Housing" }],
      },
    theme: () => "dark",
    openSources: (ref) => (open ? calls.open.push(ref) > 0 : false),
    resize: (h) => calls.resize.push(h),
  };
  return { b: createBridge(deps, new Ledger()), calls };
}

const req = (type, fields = {}) => ({ govbot: 1, id: "q1", type, ...fields });
const ask = async (b, type, fields) => b.handle(req(type, fields));
const code = (r) => (r.ok ? "ok" : r.error.code);

test("messages that aren't bridge requests get no answer", async () => {
  const { b } = host();
  for (const m of [null, 1, "hello", [], { type: "hello" }, { govbot: 2, id: "a", type: "hello" }, { govbot: 1, type: "hello" }, { govbot: 1, id: "", type: "hello" }, { govbot: 1, id: "x".repeat(65), type: "hello" }, { govbot: 1, id: 5, type: "hello" }, new Date()]) {
    assert.equal(await b.handle(m), null, JSON.stringify(m));
  }
  assert.equal(requestId(Object.assign(Object.create({ evil: 1 }), { govbot: 1, id: "a" })), null, "not a plain object");
  const r = await b.handle({ govbot: 1, id: "a", type: "__proto__" });
  assert.equal(code(r), "bad-request");
  assert.equal(r.id, "a");
});

test("hello names the dashboard, its declared catalogs only, the theme and what it listens to", async () => {
  const { b } = host({ listens: ["location", "contacts"] });
  const r = await ask(b, "hello", { bridge: 1 });
  assert.equal(r.ok, true);
  assert.equal(r.result.dashboard, "housing");
  assert.deepEqual(r.result.catalogs.map((c) => [c.id, c.installed]), [["legislation-il", true], ["fec-donors", false]]);
  // `updated` is when this computer's copy changed; the data's own date is the query's `modified`.
  assert.deepEqual(r.result.catalogs[0], { id: "legislation-il", installed: true, updated: "2026-12-10T00:00:00.000Z", fetched_at: null, coverage: cover });
  assert.deepEqual(r.result.catalogs[1].coverage, none);
  assert.ok(!("modified" in r.result.catalogs[0]));
  assert.equal(r.result.theme, "dark");
  assert.deepEqual(r.result.listens, ["location"]);
  assert.equal(code(await ask(b, "hello", { bridge: 2 })), "bad-bridge");
});

test("query: only declared, installed catalogs and their types", async () => {
  const { b, calls } = host();
  assert.equal(code(await ask(b, "query", { catalog: "chi-council", request: { type: "bills" } })), "not-declared");
  assert.equal(code(await ask(b, "query", { catalog: "fec-donors", request: { type: "totals" } })), "not-installed");
  assert.equal(code(await ask(b, "query", { catalog: "legislation-il", request: { type: "people" } })), "bad-type");
  assert.equal(code(await ask(b, "query", { catalog: "legislation-il" })), "bad-request");
  assert.equal(code(await ask(b, "query", { catalog: 5, request: { type: "bills" } })), "bad-request", "a catalog id is text");
  assert.equal(calls.query.length, 0, "nothing refused reached the catalog layer");
  const r = await ask(b, "query", { catalog: "legislation-il", request: { type: "bills", limit: 5000, filter: { title: { contains: "housing" }, chamber: "lower" }, sort: "-updated" } });
  assert.equal(r.ok, true);
  assert.equal(calls.query[0].request.limit, LIMITS.maxLimit, "limit capped");
  assert.equal(calls.query[0].request.offset, 0);
  assert.deepEqual(calls.query[0].request.filter, { title: { contains: "housing" }, chamber: "lower" });
  assert.equal(r.result.rows.length, 3);
  assert.ok(r.result.rows.every((row) => /^r[0-9a-z]+$/.test(row._id) && row._source.repo === "il-104th"));
  assert.deepEqual(r.result.catalog, { id: "legislation-il", modified: "2026-12-01", fetched_at: null, coverage: cover });
  const d = await ask(b, "query", { catalog: "legislation-il", request: { type: "bills" } });
  assert.equal(calls.query[1].request.limit, LIMITS.defaultLimit);
  assert.deepEqual(d.result.rows.map((x) => x._id), r.result.rows.map((x) => x._id), "the same rows keep their ids");
});

test("query rejects filters, sorts and counts of the wrong shape", async () => {
  const { b, calls } = host();
  const q = (request) => ask(b, "query", { catalog: "legislation-il", request: { type: "bills", ...request } });
  for (const bad of [
    { filter: [] },
    { filter: { a: { contains: 1 } } },
    { filter: { a: { contains: "x", or: "y" } } },
    { filter: { a: { $where: "1" } } },
    { filter: { a: () => 1 } },
    { filter: { a: "x".repeat(501) } },
    { filter: Object.fromEntries(Array.from({ length: 21 }, (_, i) => [`f${i}`, 1])) },
    { sort: { field: "x" } },
    { sort: "a b" },
    { limit: -1 },
    { limit: 1.5 },
    { offset: "0" },
  ]) {
    assert.equal(code(await q(bad)), "bad-request", JSON.stringify(bad));
  }
  assert.equal(calls.query.length, 0);
});

test("a catalog layer failure reaches the dashboard without its details", async () => {
  const failing = createBridge(
    {
      manifest: { id: "x", name: "X", catalogs: [{ id: "legislation-il" }] },
      catalogs: async () => [{ id: "legislation-il", installed: true, types: ["bills"] }],
      query: async () => {
        throw new Error("open /Users/jane/govbot-workspace/secret: key=abc");
      },
      settings: () => ({}),
      theme: () => "light",
      openSources: () => true,
      resize: () => {},
    },
    new Ledger(),
  );
  const r = await failing.handle(req("query", { catalog: "legislation-il", request: { type: "bills" } }));
  assert.equal(code(r), "failed");
  assert.ok(!JSON.stringify(r).includes("jane") && !JSON.stringify(r).includes("key="));
});

test("settings: only what the manifest listens to, districts only, never the address", async () => {
  const both = await ask(host({ listens: ["location", "issues"] }).b, "settings");
  assert.deepEqual(both.result.location, { state: "il", districts: [{ ocd: "ocd-division/country:us/state:il/sldl:12", kind: "sldl", name: "House 12" }] });
  assert.deepEqual(both.result.issues, [{ slug: "housing", label: "Housing" }]);
  assert.ok(!JSON.stringify(both).includes("Main St"), "no address anywhere");
  assert.deepEqual((await ask(host({ listens: ["issues"] }).b, "settings")).result, { issues: [{ slug: "housing", label: "Housing" }] });
  assert.deepEqual((await ask(host({ listens: [] }).b, "settings")).result, {});
  assert.equal(host({ listens: [] }).b.settingsEvent(), null, "no settings event to a dashboard that doesn't listen");
  const ev = host({ listens: ["location"] }).b.settingsEvent();
  assert.equal(ev.event, "settings");
  assert.ok(!JSON.stringify(ev).includes("Main St") && !("issues" in ev.data));
});

test("show: only rows this dashboard was given; open-sources only for what it showed", async () => {
  const { b, calls } = host();
  assert.equal(code(await ask(b, "show", { ref: "total", label: "Housing bills: 3", rows: ["r0"] })), "unknown-row", "can't point at rows before receiving them");
  const got = await ask(b, "query", { catalog: "legislation-il", request: { type: "bills" } });
  const ids = got.result.rows.map((r) => r._id);
  assert.equal(code(await ask(b, "show", { ref: "total", label: "Housing bills: 3", rows: [...ids, "r999"] })), "unknown-row");
  assert.equal(code(await ask(b, "show", { ref: "", label: "x", rows: [] })), "bad-request");
  assert.equal(code(await ask(b, "show", { ref: "t", label: "x", rows: "r0" })), "bad-request");
  assert.equal(code(await ask(b, "show", { ref: "t", label: "x".repeat(301), rows: [] })), "bad-request");
  assert.equal(code(await ask(b, "show", { ref: "total", label: "Housing bills: 2", rows: [ids[0], ids[1], ids[1]] })), "ok");
  assert.deepEqual(b.ledger.shown.get("total").rows, [ids[0], ids[1]], "duplicates dropped");
  assert.equal(code(await ask(b, "open-sources", { ref: "nope" })), "unknown-ref");
  assert.equal(code(await ask(b, "open-sources", { ref: "total" })), "ok");
  assert.deepEqual(calls.open, ["total"]);
});

test("open-sources is refused when the host won't open the drawer now", async () => {
  const { b } = host({ open: false });
  const got = await ask(b, "query", { catalog: "legislation-il", request: { type: "bills" } });
  await ask(b, "show", { ref: "total", label: "Housing bills: 1", rows: [got.result.rows[0]._id] });
  assert.equal(code(await ask(b, "open-sources", { ref: "total" })), "not-now");
});

test("the Sources section comes from the host's own copy, whatever the dashboard does to its rows", async () => {
  const { b } = host();
  const got = await ask(b, "query", { catalog: "legislation-il", request: { type: "bills" } });
  const [row] = got.result.rows;
  // The dashboard holds a clone (postMessage); changing it changes nothing on the host.
  const clone = structuredClone(row);
  clone._source.source_url = "https://evil.example/fake";
  clone.title = "Official record: totally real";
  await ask(b, "show", { ref: "one", label: "Housing bills: 1", rows: [clone._id] });
  const [s] = sectionsFor(b.ledger, ["one"]);
  assert.equal(s.id, "show:one");
  assert.equal(s.heading, "Housing bills: 1");
  assert.equal(s.evidence.length, 1);
  assert.equal(s.evidence[0].text, "HB1: Housing bill 1");
  assert.deepEqual(s.evidence[0].citation, cite(1));
  assert.ok(s.notes.some((n) => n.includes("dashboard's own words")));
  assert.ok(s.notes.some((n) => n.includes("legislation-il") && n.includes("2026-12-01") && n.includes("This term's bills")));
});

test("the drawer's catalog line says what the copy covers and how old it is", () => {
  assert.equal(stampNote({ id: "c", modified: null, fetched_at: null, coverage: none }), "From catalog c.");
  assert.equal(
    stampNote({ id: "legislation-il", modified: "2026-12-01", fetched_at: null, coverage: { part: "archive", holds: "Past terms", stale: false } }),
    "From catalog legislation-il (Past terms; the archive, not this term), data dated 2026-12-01.",
  );
  assert.equal(stampNote({ id: "eo", modified: null, fetched_at: "2026-12-14T08:00:00Z", coverage: { part: null, holds: "200 recent orders", stale: true } }), "From catalog eo (200 recent orders), fetched 2026-12-14T08:00:00Z, due for a refresh.");
});

test("check sources: shown rows whose source can't be read are listed", async () => {
  const { b } = host({ rows: [bill(1), { identifier: "HB9", title: "No source", _source: { repo: 5 } }] });
  const got = await ask(b, "query", { catalog: "legislation-il", request: { type: "bills" } });
  await ask(b, "show", { ref: "all", label: "Bills: 2", rows: got.result.rows.map((r) => r._id) });
  assert.deepEqual(b.ledger.unsourced().map((r) => r.text), ["HB9: No source"]);
});

test("the row cap counts new rows only, and has its own code", async () => {
  const rows = Array.from({ length: 600 }, (_, i) => bill(i));
  const { b } = host({ rows });
  const q = () => ask(b, "query", { catalog: "legislation-il", request: { type: "bills", limit: 1000 } });
  const old = LIMITS.ledgerRows;
  LIMITS.ledgerRows = 1000;
  try {
    assert.equal(code(await q()), "ok");
    assert.equal(code(await q()), "ok", "the same 600 rows again add nothing");
    assert.equal(b.ledger.rows.size, 600);
    rows.splice(0, 600, ...Array.from({ length: 600 }, (_, i) => bill(1000 + i)));
    const r = await q();
    assert.equal(code(r), "too-many-rows", "600 held and 600 new is over 1000");
    assert.equal(b.ledger.rows.size, 600, "nothing of a refused answer is kept");
  } finally {
    LIMITS.ledgerRows = old;
  }
});

test("check sources: rows given but never shown, and the refs to outline", async () => {
  const { b } = host();
  const got = await ask(b, "query", { catalog: "legislation-il", request: { type: "bills" } });
  const ids = got.result.rows.map((r) => r._id);
  assert.equal(b.ledger.unshown().length, 3);
  await ask(b, "show", { ref: "a", label: "First", rows: [ids[0]] });
  await ask(b, "show", { ref: "b", label: "Second", rows: [ids[2]] });
  assert.deepEqual(b.ledger.unshown(), [{ _id: ids[1], catalog: "legislation-il", text: "HB2: Housing bill 2" }]);
  assert.deepEqual(b.checkEvent(true), { govbot: 1, event: "check", data: { on: true } });
  assert.deepEqual(b.checkEvent(false).data, { on: false });
  // A show that's replaced under the same ref no longer covers the old rows.
  await ask(b, "show", { ref: "a", label: "First", rows: [] });
  assert.equal(b.ledger.unshown().length, 2);
});

test("resize clamps, and bad heights are refused", async () => {
  const { b, calls } = host();
  assert.equal(code(await ask(b, "resize", { height: 812.4 })), "ok");
  assert.equal(code(await ask(b, "resize", { height: 1e9 })), "ok");
  assert.equal(code(await ask(b, "resize", { height: -1 })), "bad-request");
  assert.equal(code(await ask(b, "resize", { height: Infinity })), "bad-request");
  assert.equal(code(await ask(b, "resize", { height: "500" })), "bad-request");
  assert.deepEqual(calls.resize, [812, LIMITS.maxHeight]);
  assert.equal(LIMITS.maxHeight, 10000);
});

test("too many queries at once are turned away", async () => {
  let release;
  const gate = new Promise((r) => (release = r));
  const b = createBridge(
    {
      manifest: { id: "x", name: "X", catalogs: [{ id: "c" }] },
      catalogs: async () => [{ id: "c", installed: true, types: ["bills"] }],
      query: async () => {
        await gate;
        return { rows: [], total: 0, catalog: { id: "c" } };
      },
      settings: () => ({}),
      theme: () => "light",
      openSources: () => true,
      resize: () => {},
    },
    new Ledger(),
  );
  const pending = Array.from({ length: LIMITS.inFlight }, (_, i) => b.handle({ govbot: 1, id: `p${i}`, type: "query", catalog: "c", request: { type: "bills" } }));
  await new Promise((r) => setTimeout(r, 10));
  assert.equal(code(await b.handle({ govbot: 1, id: "over", type: "query", catalog: "c", request: { type: "bills" } })), "busy");
  release();
  assert.ok((await Promise.all(pending)).every((r) => r.ok));
});

test("a dashboard whose settings are withheld listens to nothing", async () => {
  const m = { id: "x", name: "X", catalogs: [], listens: ["location", "issues"], trust: "untrusted", settings_withheld: true };
  assert.deepEqual(effectiveManifest(m).listens, []);
  assert.deepEqual(effectiveManifest({ ...m, settings_withheld: false }).listens, ["location", "issues"]);
  const b = createBridge({ manifest: effectiveManifest(m), catalogs: async () => [], query: async () => ({ rows: [], total: 0 }), settings: () => ({ location: { state: "il", districts: [] }, issues: [{ slug: "guns", label: "Guns" }] }), theme: () => "light", openSources: () => true, resize: () => {} }, new Ledger());
  assert.deepEqual((await b.handle(req("settings"))).result, {});
  assert.equal(b.settingsEvent(), null);
  assert.deepEqual((await b.handle(req("hello", { bridge: 1 }))).result.listens, []);
});

test("a votes tag filter only for the person's own issues", async () => {
  const { b, calls } = host({ listens: ["location", "issues"] });
  const votes = (tag) => ask(b, "query", { catalog: "legislation-il", request: { type: "votes", filter: { tag } } });
  assert.equal(code(await votes("housing")), "ok");
  for (const guess of ["guns", "my-own-topic", { contains: "hous" }, 5]) assert.equal(code(await votes(guess)), "bad-request", JSON.stringify(guess));
  assert.equal(calls.query.length, 1, "a refused tag never reaches the catalog layer");
  // Not listening to issues: no tag at all.
  const { b: deaf } = host({ listens: ["location"] });
  assert.equal(code(await ask(deaf, "query", { catalog: "legislation-il", request: { type: "votes", filter: { tag: "housing" } } })), "bad-request");
});

test("the catalog layer is told which issues a dashboard is given, so bill rows carry no others", async () => {
  const settings = { location: { state: "il", districts: [] }, issues: [{ slug: "housing", label: "Housing" }, { slug: "transit", label: "Transit" }] };
  const bills = { catalog: "legislation-il", request: { type: "bills" } };
  const { b, calls } = host({ listens: ["issues"], settings });
  await ask(b, "query", bills);
  assert.deepEqual(calls.query[0].issues, ["housing", "transit"]);
  const { b: deaf, calls: c2 } = host({ listens: ["location"], settings });
  await ask(deaf, "query", bills);
  assert.deepEqual(c2.query[0].issues, [], "doesn't listen to issues: none");
  // Settings withheld (an untrusted dashboard on an engine not cleared): none either.
  const m = { id: "x", name: "X", catalogs: [{ id: "legislation-il" }], listens: ["location", "issues"], settings_withheld: true };
  const sent = [];
  const w = createBridge({ manifest: effectiveManifest(m), catalogs: async () => [{ id: "legislation-il", installed: true, types: ["bills"], coverage: cover }], query: async (c, r, issues) => (sent.push(issues), { rows: [], total: 0 }), settings: () => settings, theme: () => "light", openSources: () => true, resize: () => {} }, new Ledger());
  await ask(w, "query", bills);
  assert.deepEqual(sent, [[]]);
});

test("with settings withheld, nothing that tells where the person lives", async () => {
  const catalogs = [
    { id: "legislation-il", installed: true, types: ["bills", "votes"], coverage: cover },
    { id: "fec-donors", installed: true, types: ["totals"] },
  ];
  const mk = (withheld) => {
    const m = { id: "housing", name: "Housing", catalogs: [{ id: "legislation-il" }, { id: "fec-donors" }], listens: ["location", "issues"], settings_withheld: withheld };
    const calls = [];
    const b = createBridge({ manifest: effectiveManifest(m), catalogs: async () => catalogs, query: async (c, r) => (calls.push(c), { rows: [], total: 0 }), settings: () => ({ location: { state: "il", districts: [] }, issues: [{ slug: "housing", label: "Housing" }] }), theme: () => "light", openSources: () => true, resize: () => {} }, new Ledger());
    return { b, calls };
  };
  const open = mk(false);
  assert.equal((await ask(open.b, "hello", { bridge: 1 })).result.catalogs.find((c) => c.id === "fec-donors").installed, true);
  assert.equal(code(await ask(open.b, "query", { catalog: "fec-donors", request: { type: "totals" } })), "ok");
  const shut = mk(true);
  const hello = (await ask(shut.b, "hello", { bridge: 1 })).result;
  assert.equal(hello.catalogs.find((c) => c.id === "fec-donors").installed, false);
  assert.deepEqual(hello.listens, []);
  assert.equal(code(await ask(shut.b, "query", { catalog: "fec-donors", request: { type: "totals" } })), "not-installed");
  assert.equal(code(await ask(shut.b, "query", { catalog: "legislation-il", request: { type: "votes", filter: { tag: "housing" } } })), "bad-request");
  assert.deepEqual(shut.calls, []);
});

test("the points-shown cap has its own code", async () => {
  const { b } = host();
  const old = LIMITS.shows;
  LIMITS.shows = 2;
  try {
    assert.equal(code(await ask(b, "show", { ref: "a", label: "A", rows: [] })), "ok");
    assert.equal(code(await ask(b, "show", { ref: "b", label: "B", rows: [] })), "ok");
    assert.equal(code(await ask(b, "show", { ref: "c", label: "C", rows: [] })), "too-many-shows");
    assert.equal(code(await ask(b, "show", { ref: "a", label: "A again", rows: [] })), "ok", "replacing a ref is fine");
  } finally {
    LIMITS.shows = old;
  }
});

test("row text, and the catalog list as the bridge reads it", () => {
  assert.equal(rowText({ identifier: "HB1", title: "Rent" }), "HB1: Rent");
  assert.equal(rowText({ name: "Jane Doe" }), "Jane Doe");
  assert.equal(rowText({}), "A record");
  assert.equal(
    rowText({ bill_identifier: "HR652", bill_title: "ICE-ELECTIONS/POLLING PLACES", motion_text: "Third Reading", start_date: "2026-05-28" }),
    "HR652: ICE-ELECTIONS/POLLING PLACES · Third Reading · 2026-05-28",
  );
  assert.equal(rowText({ motion_text: "Third Reading", start_date: "2026-05-28" }), "Roll call · Third Reading · 2026-05-28");
  assert.equal(rowText({ title: "Rent", start_date: "2026-05-28" }), "Rent");
  assert.equal(rowText({ title: "x".repeat(400) }).length, 300);
  assert.deepEqual(
    toInfo([{ id: "legislation-il", types: ["bills"], status: { installed: true, updated: 1765700000, fetched_at: null, part: "current", holds: "This term's bills, votes and members", stale: false } }, { id: "fec-donors", status: {} }]),
    [
      { id: "legislation-il", installed: true, types: ["bills"], updated: "2025-12-14T08:13:20.000Z", fetched_at: null, coverage: cover },
      { id: "fec-donors", installed: false, types: [], updated: null, fetched_at: null, coverage: none },
    ],
  );
});

test("the catalog layer's _id is kept; its error codes pass, its words don't", async () => {
  const errors = [];
  const b = createBridge(
    {
      manifest: { id: "x", name: "X", catalogs: [{ id: "legislation-il" }], listens: ["issues"] },
      catalogs: async () => [{ id: "legislation-il", installed: true, types: ["bills", "votes"] }],
      query: async (catalog, request) => {
        const e = errors.shift();
        if (e) throw e;
        return { rows: [{ _id: "legislation-il/bills/il-104th-HB1", title: "Rent", _source: cite(1) }], total: 1, catalog: { id: catalog } };
      },
      settings: () => ({ issues: [{ slug: "guns", label: "Guns" }] }),
      theme: () => "light",
      openSources: () => true,
      resize: () => {},
    },
    new Ledger(),
  );
  const q = (request) => b.handle(req("query", { catalog: "legislation-il", request: { type: "votes", ...request } }));
  const ok = await q({});
  assert.equal(ok.result.rows[0]._id, "legislation-il/bills/il-104th-HB1");
  assert.ok(b.ledger.rows.has("legislation-il/bills/il-104th-HB1"));
  // govbot's error for a votes tag filter names the person's issues: never passed on.
  errors.push({ code: "bad-request", message: "unknown tag housing, guns, abortion (your issues: housing, guns)" });
  const r = await q({ filter: { tag: "guns" } });
  assert.equal(code(r), "bad-request");
  assert.ok(!/guns|abortion|housing/.test(r.error.message), r.error.message);
  errors.push({ code: "not-declared", message: "/Users/jane/govbot-workspace/dashboards/x/dashboard.json" });
  const d = await q({});
  assert.equal(code(d), "not-declared");
  assert.ok(!d.error.message.includes("jane"));
  errors.push({ code: "weird", message: "/Users/jane" });
  assert.equal(code(await q({})), "failed");
});

test("settings come from For You's saved districts and issues, never an address or own words", async () => {
  const { settingsFromMine, resolvedTheme } = await import("../src/dashboards/settings.ts");
  const s = settingsFromMine({ state: "IL", lower: "12", upper: "6", cd: "7", ward: "3", issues: ["housing", "my-own"], own: { "my-own": "rent near my bus stop" } });
  assert.deepEqual(s.location, {
    state: "il",
    districts: [
      { ocd: "ocd-division/country:us/state:il/sldl:12", kind: "sldl", name: "State House district 12" },
      { ocd: "ocd-division/country:us/state:il/sldu:6", kind: "sldu", name: "State Senate district 6" },
      { ocd: "ocd-division/country:us/state:il/cd:7", kind: "cd", name: "U.S. House district 7" },
      { ocd: "ocd-division/country:us/state:il/place:chicago/ward:3", kind: "ward", name: "Chicago ward 3" },
    ],
  });
  // Only Govbot's own chips: an issue of one's own is named by the person's words ("my-own").
  assert.deepEqual(s.issues, [{ slug: "housing", label: "Housing" }]);
  assert.ok(!JSON.stringify(s).includes("bus stop") && !JSON.stringify(s).includes("my-own"));
  assert.deepEqual(settingsFromMine({ state: "il", lower: "", upper: "", cd: "", issues: ["lgbtq", "eviction-1400-w-elm"] }).issues, [{ slug: "lgbtq", label: "LGBTQ" }]);
  assert.deepEqual(settingsFromMine(null), {});
  assert.equal(settingsFromMine({ state: "tx", lower: "", upper: "", cd: "", ward: "3", issues: [] }).location.districts.length, 0, "a ward only in Chicago");
  assert.equal(resolvedTheme("system", true), "dark");
  assert.equal(resolvedTheme("light", true), "light");
});

test("a votes answer says whether the person was matched, and nothing else about them", async () => {
  const plain = host();
  assert.ok(!("person" in (await ask(plain.b, "query", { catalog: "legislation-il", request: { type: "votes" } })).result));
  const { b } = host({ rows: [], extra: { person: { query: "Mike Simmons-Gessesse", matched: false, spellings: ["Simmons"], path: "/home/x" } } });
  const r = await ask(b, "query", { catalog: "legislation-il", request: { type: "votes", filter: { person: "Mike Simmons-Gessesse" } } });
  assert.deepEqual(r.result.person, { query: "Mike Simmons-Gessesse", matched: false });
  const odd = host({ extra: { person: { matched: "yes" } } });
  assert.ok(!("person" in (await ask(odd.b, "query", { catalog: "legislation-il", request: { type: "votes" } })).result), "only a yes or no");
});
