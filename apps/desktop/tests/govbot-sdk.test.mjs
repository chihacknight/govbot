// `npm test`: govbot.js, the dashboard bridge (dashboards/sdk/govbot.js), against a fake host.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

// govbot.js is a plain browser script that also exports `create` when it finds `module`.
// Run it as one (this package is "type": "module", so require() would read it as an ES module).
const module = { exports: {} };
new Function("module", readFileSync(new URL("../dashboards/sdk/govbot.js", import.meta.url), "utf8"))(module);
const { create } = module.exports;

const HOST = { name: "host" };

// A page with just enough DOM for govbot.show, and a host the test drives by hand.
function setup({ timeoutMs = 50 } = {}) {
  const sent = [];
  const timers = [];
  let onMessage;
  const attrs = (o) => ({
    _a: {}, getAttribute(k) { return k in this._a ? this._a[k] : null; }, setAttribute(k, v) { this._a[k] = String(v); }, ...o,
  });
  const classes = new Set();
  const root = attrs({ classList: { toggle: (c, on) => (on ? classes.add(c) : classes.delete(c)), contains: (c) => classes.has(c) } });
  const children = [];
  const parent = {
    insertBefore(node, ref) { const i = ref ? children.indexOf(ref) : children.length; children.splice(i, 0, node); node.parentNode = parent; },
  };
  const makeEl = () => {
    const e = attrs({ textContent: "", parentNode: parent, classList: { contains: () => false } });
    Object.defineProperty(e, "nextElementSibling", { get() { return children[children.indexOf(e) + 1] || null; } });
    return e;
  };
  const doc = {
    documentElement: Object.assign(root, { scrollHeight: 321.4 }),
    createElement() {
      const el = attrs({ textContent: "", className: "", listeners: {}, addEventListener(t, f) { this.listeners[t] = f; } });
      el.classList = { contains: (c) => el.className.split(" ").includes(c) };
      Object.defineProperty(el, "nextElementSibling", { get() { return children[children.indexOf(el) + 1] || null; } });
      return el;
    },
  };
  const el = makeEl();
  children.push(el);
  const g = create({
    document: doc,
    timeoutMs,
    post: (m) => sent.push(m),
    listen: (fn) => { onMessage = fn; },
    isHost: (s) => s === HOST,
    setTimeout: (f, ms) => { const t = setTimeout(f, ms); timers.push(t); return t; },
    clearTimeout: (t) => clearTimeout(t),
  });
  const reply = (id, result) => onMessage(HOST, { govbot: 1, id, ok: true, result });
  return { g, sent, reply, send: (src, msg) => onMessage(src, msg), el, children, classes, root };
}

test("hello sends the bridge version and keeps the answer; the theme is applied", async () => {
  const t = setup();
  const p = t.g.hello();
  assert.deepEqual(t.sent[0], { govbot: 1, id: t.sent[0].id, type: "hello", bridge: 1 });
  t.reply(t.sent[0].id, { dashboard: "x", catalogs: [], theme: "dark", listens: [] });
  const r = await p;
  assert.equal(r.theme, "dark");
  assert.equal(t.g.info.dashboard, "x");
  assert.equal(t.root.getAttribute("data-theme"), "dark");
});

test("each request gets its own id and its own answer, in any order", async () => {
  const t = setup();
  const a = t.g.query("legislation-il", { type: "bills", limit: 5 });
  const b = t.g.settings();
  assert.notEqual(t.sent[0].id, t.sent[1].id);
  assert.deepEqual(t.sent[0], { govbot: 1, id: t.sent[0].id, type: "query", catalog: "legislation-il", request: { type: "bills", limit: 5 } });
  assert.equal(t.sent[1].type, "settings");
  t.reply(t.sent[1].id, { issues: [] });
  t.reply(t.sent[0].id, { rows: [], total: 0 });
  assert.deepEqual(await b, { issues: [] });
  assert.deepEqual(await a, { rows: [], total: 0 });
});

test("an error answer rejects with the host's code and message", async () => {
  const t = setup();
  const p = t.g.query("fec-donors", { type: "totals" });
  t.send(HOST, { govbot: 1, id: t.sent[0].id, ok: false, error: { code: "not-declared", message: "Not in dashboard.json" } });
  await assert.rejects(p, (e) => e.code === "not-declared" && e.message === "Not in dashboard.json");
});

test("no answer in time rejects with timeout, and a late answer is ignored", async () => {
  const t = setup({ timeoutMs: 10 });
  const p = t.g.settings();
  await assert.rejects(p, (e) => e.code === "timeout");
  t.reply(t.sent[0].id, {}); // must not throw
});

test("messages from anyone but the host, or not shaped as the bridge, are ignored", async () => {
  const t = setup({ timeoutMs: 20 });
  const p = t.g.settings();
  const id = t.sent[0].id;
  t.send({ name: "stranger" }, { govbot: 1, id, ok: true, result: { location: { state: "il" } } });
  t.send(HOST, { id, ok: true, result: {} }); // no govbot: 1
  t.send(HOST, { govbot: 2, id, ok: true, result: {} });
  t.send(HOST, null);
  t.send(HOST, "hello");
  await assert.rejects(p, (e) => e.code === "timeout");
});

test("events reach their listeners; theme sets data-theme; off stops them", () => {
  const t = setup();
  const got = [];
  const off = t.g.on("settings", (d) => got.push(d));
  t.send(HOST, { govbot: 1, event: "settings", data: { issues: [{ slug: "housing", label: "Housing" }] } });
  off();
  t.send(HOST, { govbot: 1, event: "settings", data: {} });
  assert.equal(got.length, 1);
  assert.equal(got[0].issues[0].slug, "housing");
  t.send(HOST, { govbot: 1, event: "theme", data: "dark" });
  assert.equal(t.root.getAttribute("data-theme"), "dark");
  t.send(HOST, { govbot: 1, event: "theme", data: "pink" });
  assert.equal(t.root.getAttribute("data-theme"), "dark");
  t.send(HOST, { govbot: 1, event: "check", data: { on: true } });
  assert.ok(t.classes.has("gb-check"));
});

test("a throwing listener does not stop the next one", () => {
  const t = setup();
  let ok = false;
  t.g.on("theme", () => { throw new Error("bad"); });
  t.g.on("theme", () => { ok = true; });
  t.send(HOST, { govbot: 1, event: "theme", data: "light" });
  assert.ok(ok);
});

test("query checks its arguments before sending anything", async () => {
  const t = setup();
  await assert.rejects(t.g.query("", { type: "bills" }), (e) => e.code === "bad-request");
  await assert.rejects(t.g.query("legislation-il"), (e) => e.code === "bad-request");
  await assert.rejects(t.g.query("legislation-il", { limit: 1 }), (e) => e.code === "bad-request");
  assert.equal(t.sent.length, 0);
});

test("show writes the value as text, sends ref, row ids and label, and adds one source button", async () => {
  const t = setup();
  const p = t.g.show(t.el, 41, [{ _id: 7 }, { _id: "a" }, { _id: 7 }, { nope: 1 }, 9], "Votes on housing: 41");
  assert.equal(t.el.textContent, "41");
  const m = t.sent[0];
  assert.equal(m.type, "show");
  assert.deepEqual(m.rows, [7, "a", 9]);
  assert.equal(m.label, "Votes on housing: 41");
  assert.equal(m.ref, t.el.getAttribute("data-govbot-ref"));
  t.reply(m.id, {});
  await p;
  const btn = t.children[1];
  assert.equal(btn.className, "gb-source");
  assert.equal(btn.getAttribute("aria-label"), "Source for Votes on housing: 41");
  // showing the same element again keeps its ref and its one button
  const p2 = t.g.show(t.el, 42, [{ _id: 1 }]);
  assert.equal(t.sent[1].ref, m.ref);
  assert.equal(t.sent[1].label, "42");
  assert.equal(t.children.length, 2);
  t.reply(t.sent[1].id, {});
  await p2;
  // the button opens the sources for the same ref
  btn.listeners.click();
  assert.deepEqual(t.sent[2], { govbot: 1, id: t.sent[2].id, type: "open-sources", ref: m.ref });
});

test("show keeps the number on screen when the host never answers", async () => {
  const t = setup({ timeoutMs: 10 });
  t.el.setAttribute("data-label", "Bills");
  await assert.rejects(t.g.show(t.el, 3, []), (e) => e.code === "timeout");
  assert.equal(t.el.textContent, "3");
  assert.equal(t.sent[0].label, "Bills");
});

test("resize sends the given height, or the page's own, rounded up", async () => {
  const t = setup();
  const a = t.g.resize(500);
  const b = t.g.resize();
  assert.equal(t.sent[0].height, 500);
  assert.equal(t.sent[1].height, 322);
  assert.equal(t.sent[1].type, "resize");
  t.reply(t.sent[0].id, {});
  t.reply(t.sent[1].id, {});
  await Promise.all([a, b]);
});

test("with no host the call rejects with no-host", async () => {
  const g = create({ document: null, post() { throw new Error("none"); }, listen() {}, isHost: () => false, setTimeout, clearTimeout });
  await assert.rejects(g.settings(), (e) => e.code === "no-host");
});
