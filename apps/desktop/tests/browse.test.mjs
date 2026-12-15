// `npm test`: the + tab's Browse list (src/dashboards/browse.ts).
import { test } from "node:test";
import assert from "node:assert/strict";
import { addLine, adding, buttonLabel, confirmLine, missing, percent, readItems, seesLine, stateOf, whyNot } from "../src/dashboards/browse.ts";

const item = (over = {}) => ({
  id: "demo", name: "Demo", version: "1.0.0", author: "A", description: "d", size_bytes: 23359, installed: null, source: "none", update: false, listens: ["location", "issues"], withheld: false,
  catalogs: [{ id: "legislation-il", title: "Illinois legislation", required: true, installed: false, live: false, large: true, repos: ["govbot-data/il-104th"] }], ...over,
});
const job = (over = {}) => ({ id: "j1", key: "dashboard:demo", kind: "download", title: "Adding Demo", tab: "add", journey_id: null, state: "running", steps: ["Downloading", "Checking", "Getting its catalogs"], step: 0, line: null, counts: null, started: 1, ended: null, eta_seconds: null, error: null, retryable: false, ...over });

test("the host's list keeps only well-formed items and fills the gaps", () => {
  assert.deepEqual(readItems(null), []);
  const l = readItems([{ id: "a", name: "A" }, { name: "no id" }, null, { id: "b", name: "B", catalogs: [{ id: "x" }, {}, { id: "y", title: "Y", required: true, installed: true }], installed: "0.1.0", size_bytes: 5 }]);
  assert.deepEqual(l.map((i) => i.id), ["a", "b"]);
  assert.equal(l[0].installed, null);
  assert.deepEqual(l[1].catalogs.map((c) => [c.id, c.title, c.required, c.installed, c.live]), [["x", "x", false, false, false], ["y", "Y", true, true, false]]);
  assert.equal(l[1].installed, "0.1.0");
  assert.equal(l[0].source, "none");
  assert.equal(readItems([{ id: "z", name: "Z", source: "yours", listens: ["issues", "x"] }])[0].listens.length, 1);
});

test("a card is new, current, has an update, or is not Govbot's to replace", () => {
  assert.equal(stateOf(item()), "new");
  assert.equal(stateOf(item({ installed: "1.0.0", source: "registry" })), "added");
  assert.equal(stateOf(item({ installed: "0.9.0", source: "registry", update: true })), "update");
  assert.equal(stateOf(item({ installed: "0.1.0", source: "yours" })), "yours");
  assert.equal(stateOf(item({ installed: "0.1.0", source: "changed" })), "changed");
  assert.match(whyNot("yours"), /did not add it/);
  assert.match(whyNot("changed"), /You changed this dashboard/);
  assert.equal(whyNot("new"), "");
});

test("the card says what the dashboard can see of the person, and when Govbot holds it back", () => {
  assert.match(seesLine(item()), /^It can see the state and districts you chose in For You and the issues you picked\. It can also tell which data catalogs are on this computer\. It never gets your address/);
  assert.match(seesLine(item({ listens: ["issues"] })), /^It can see the issues you picked\./);
  assert.match(seesLine(item({ listens: [] })), /^It is not shown your districts or issues\. It can also tell which data catalogs/);
  const held = seesLine(item({ withheld: true }));
  assert.match(held, /^It asks for the state and districts you chose in For You and the issues you picked, but on this computer Govbot does not show them/);
  assert.doesNotMatch(held, /It can see the state/);
});

test("what Add will download is said before it starts", () => {
  assert.match(addLine(item()), /Adds the dashboard \(23 KB\), then downloads Illinois legislation, which is not on this computer yet\. Data like this can be a large download\./);
  const here = item({ catalogs: [{ id: "a", title: "A", required: true, installed: true }, { id: "b", title: "B", required: true, installed: true }] });
  assert.match(addLine(here), /A and B are already on this computer/);
  assert.match(addLine(item({ catalogs: [] })), /needs no other data/);
  const two = item({ catalogs: [{ id: "a", title: "A", required: true, installed: false }, { id: "b", title: "B", required: true, installed: false }, { id: "c", title: "C", required: false, installed: false }] });
  assert.deepEqual(missing(two).map((c) => c.id), ["a", "b"]);
  assert.match(addLine(two), /then downloads A and B, which are not/);
  const live = item({ catalogs: [{ id: "a", title: "A", required: true, installed: false, live: false }, { id: "f", title: "Campaign money", required: true, installed: false, live: true }] });
  assert.match(addLine(live), /then downloads A and turns on Campaign money, which are not/);
});

test("the running add job is found by its key, and only while it runs", () => {
  const i = item();
  assert.equal(adding(i, [job()])?.id, "j1");
  assert.equal(adding(i, [job({ state: "done" })]), undefined);
  assert.equal(adding(i, [job({ key: "dashboard:other" })]), undefined);
});

test("the bar counts files while downloading and says nothing after", () => {
  assert.equal(percent(job({ counts: { done: 1, total: 4, unit: "files" } })), 25);
  assert.equal(percent(job({ step: 2, counts: { done: 1, total: 4, unit: "files" } })), null);
  assert.equal(percent(job()), null);
});

test("button words name the dashboard", () => {
  assert.equal(buttonLabel(item(), "new"), "Add Demo");
  assert.equal(buttonLabel(item(), "update"), "Update Demo");
  assert.equal(buttonLabel(item(), "added"), "Open Demo");
});

test("a size from GitHub goes on the card, and a missing one keeps the plain warning", () => {
  const withSize = addLine(item(), { "legislation-il": 85 });
  assert.match(withSize, /downloads Illinois legislation \(about 85 MB\), which is not on this computer yet\.$/);
  assert.doesNotMatch(withSize, /large download/);
  assert.match(addLine(item(), { "legislation-il": null }), /large download\.$/);
  assert.match(addLine(item(), {}), /large download\.$/);
});

const store = () => {
  const m = new Map();
  return { getItem: (k) => m.get(k) ?? null, setItem: (k, v) => void m.set(k, v), raw: m };
};
const answer = (kb) => async () => ({ ok: true, json: async () => ({ size: kb }) });

test("repo sizes are asked of GitHub once, summed, and a failure says nothing", async () => {
  const { repoMb, forgetSizes } = await import("../src/repoSize.ts");
  forgetSizes();
  let calls = 0;
  const get = async (u) => (calls++, { ok: true, json: async () => ({ size: u.endsWith("a/b") ? 51200 : 1024 }) });
  const storage = store();
  assert.equal(await repoMb(["a/b", "c/d"], { get, storage }), 51);
  assert.equal(calls, 2);
  assert.equal(await repoMb(["a/b"], { get: answer(0), storage }), 50, "a repository already asked about is not asked again");
  assert.equal(calls, 2);
  assert.equal(await repoMb(["tiny/one"], { get: answer(10), storage }), 1, "never 0 MB");
  assert.equal(await repoMb([], { get: answer(1), storage }), null);
  assert.equal(await repoMb(["not a repo"], { get: answer(1), storage }), null, "only owner/name is put in the address");
  assert.equal(await repoMb(["../../x/y"], { get: answer(1), storage }), null);
  forgetSizes();
});

test("a size is kept for a day on disk, so a restart asks nothing", async () => {
  const { repoMb, forgetSizes } = await import("../src/repoSize.ts");
  forgetSizes();
  const storage = store();
  let t = 1_000_000;
  const now = () => t;
  let calls = 0;
  const get = async () => (calls++, { ok: true, json: async () => ({ size: 2048 }) });
  assert.equal(await repoMb(["o/r"], { get, storage, now }), 2);
  forgetSizes(); // a new session
  t += 23 * 3600 * 1000;
  assert.equal(await repoMb(["o/r"], { get, storage, now }), 2);
  assert.equal(calls, 1, "answered from storage");
  forgetSizes();
  t += 2 * 3600 * 1000; // now more than a day old
  assert.equal(await repoMb(["o/r"], { get, storage, now }), 2);
  assert.equal(calls, 2, "asked again after a day");
  // a damaged or odd store is ignored, not trusted
  forgetSizes();
  storage.raw.set("govbot-repo-kb", '{"o/r":["x",1],"p/q":[-5,1]}');
  assert.equal(await repoMb(["p/q"], { get, storage, now }), 2);
  storage.raw.set("govbot-repo-kb", "not json");
  forgetSizes();
  assert.equal(await repoMb(["p/q"], { get, storage, now }), 2);
  forgetSizes();
});

test("a refusal is remembered for 15 minutes: no loop, no second repository asked", async () => {
  const { repoMb, forgetSizes } = await import("../src/repoSize.ts");
  forgetSizes();
  const storage = store();
  let t = 5_000_000;
  const now = () => t;
  let calls = 0;
  const limited = async () => (calls++, { ok: false, status: 403, json: async () => ({}) });
  assert.equal(await repoMb(["a/one", "b/two"], { get: limited, storage, now }), null);
  assert.equal(calls, 1, "the second repository is not asked once the first failed");
  for (let i = 0; i < 20; i++) assert.equal(await repoMb(["a/one"], { get: limited, storage, now }), null);
  assert.equal(calls, 1, "twenty more asks inside the cooldown send nothing");
  t += 16 * 60 * 1000;
  assert.equal(await repoMb(["a/one"], { get: answer(1024), storage, now }), 1, "asked again after the cooldown");
  // offline (the request throws) is the same
  forgetSizes();
  let thrown = 0;
  const offline = async () => { thrown++; throw new Error("offline"); };
  assert.equal(await repoMb(["c/three"], { get: offline, storage, now }), null);
  assert.equal(await repoMb(["c/three"], { get: offline, storage, now }), null);
  assert.equal(thrown, 1);
  // a clock that went backwards does not make a failure last for ever
  t -= 3600 * 1000;
  assert.equal(await repoMb(["c/three"], { get: answer(1024), storage, now }), 1);
  forgetSizes();
});

test("two cards asking about one repository at once send one request", async () => {
  const { repoMb, forgetSizes } = await import("../src/repoSize.ts");
  forgetSizes();
  let calls = 0;
  const get = async () => { calls++; await new Promise((r) => setTimeout(r, 20)); return { ok: true, json: async () => ({ size: 3072 }) }; };
  const storage = store();
  const [x, y] = await Promise.all([repoMb(["o/r"], { get, storage }), repoMb(["o/r"], { get, storage })]);
  assert.deepEqual([x, y, calls], [3, 3, 1]);
  forgetSizes();
});

test("a download is confirmed first: which catalog, its size, and that it covers only that", () => {
  const il = item();
  const line = confirmLine(il, { [il.catalogs[0].id]: 759 });
  assert.match(line, /needs Illinois legislation, from Open States \(about 759 MB\), which is not on this computer yet\./);
  assert.match(line, /Adding it downloads that data now and keeps it on this computer\. The dashboard can read only Illinois legislation\./);
  assert.match(confirmLine(il, {}), /size not known, can be large/);
  const opt = item({ catalogs: [{ id: "il", title: "Illinois legislation", required: true, installed: false, live: false }, { id: "fec", title: "Campaign money", required: false, installed: false, live: true }] });
  assert.match(confirmLine(opt), /can read only Illinois legislation and Campaign money if you have it\./);
  const have = item({ catalogs: [{ id: "il", title: "Illinois legislation", required: true, installed: false, live: false }, { id: "fec", title: "Campaign money", required: false, installed: true, live: true }] });
  assert.match(confirmLine(have), /can read only Illinois legislation and Campaign money\./);
  assert.equal(confirmLine(item({ catalogs: [] })), "");
  const here = item({ catalogs: [{ id: "a", title: "A", required: true, installed: true }] });
  assert.equal(confirmLine(here), "");
  const live = item({ catalogs: [{ id: "f", title: "Campaign money", required: true, installed: false, live: true }] });
  assert.equal(confirmLine(live), "");
});

test("the Add confirmation credits catalogs in Settings' own words", async () => {
  const { creditName } = await import("../src/dashboards/browse.ts");
  const h = (id) => ({ id, title: id, required: true, installed: false, live: false, large: false, repos: [] });
  assert.equal(creditName(h("legislation-il")), "Open States");
  assert.equal(creditName(h("chi-council")), "DataMade and the City of Chicago Data Portal");
  assert.equal(creditName(h("federal-executive-orders")), "the Federal Register");
  assert.equal(creditName(h("fec-donors")), "FEC.gov");
  assert.equal(creditName(h("something-else")), null);
});
