import test from "node:test";
import assert from "node:assert/strict";
import { billLink, parseBillLink, planLink } from "../src/explorer/deepLink.ts";

test("a bill link reads back to the bill", () => {
  const b = { state: "il", session: "104th", bill: "HB1369" };
  assert.equal(billLink(b), "govbot://bill/il/104th/HB1369");
  assert.deepEqual(parseBillLink(billLink(b)), { ...b, id: "HB1369" });
});

test("no session, spaces and a trailing slash", () => {
  assert.equal(billLink({ state: "wy", session: "", bill: "HB12" }), "govbot://bill/wy/HB12");
  assert.deepEqual(parseBillLink("govbot://bill/wy/HB12/"), { state: "wy", session: "", bill: "HB12", id: "HB12" });
});

test("case of the scheme and state, query and fragment ignored", () => {
  assert.equal(parseBillLink("GovBot://bill/IL/104th/HB1?utm=x#top")?.state, "il");
});

test("anything unexpected opens nothing", () => {
  for (const bad of [
    "",
    "https://bill/il/104th/HB1",
    "govbot://settings/il/104th/HB1",
    "govbot://bill/il",
    "govbot://bill/il/104th/HB1/extra",
    "govbot://bill/i/104th/HB1",
    "govbot://bill/il1/104th/HB1",
    "govbot://bill/il/../HB1",
    "govbot://bill/il/104th/..",
    "govbot://bill/il/104th/%2e%2e%2fetc",
    "govbot://bill/il/104th/HB1%00",
    "govbot://bill/il/104th/--identifier=x",
    "govbot://bill/il/104th/%E0%A4%A",
    "govbot://bill/il/104th/" + "A".repeat(80),
  ]) {
    assert.equal(parseBillLink(bad), null, bad);
  }
});

test("a session with spaces round-trips; a bill id never has one", () => {
  const b = { state: "ca", session: "20252026 Special Session 1", bill: "AB3" };
  assert.equal(billLink(b), "govbot://bill/ca/20252026%20Special%20Session%201/AB3");
  assert.deepEqual(parseBillLink(billLink(b)), { ...b, id: "AB3" });
  assert.equal(parseBillLink("govbot://bill/ca/2025/AB%203"), null);
});

const part = (part, label, cloned = false) => ({ part, label, cloned });

test("a link opens the bill, or offers the one part that should hold its session", () => {
  const il = [part("current", "104th"), part("archive", "Earlier sessions")];
  assert.deepEqual(planLink(il, "104th"), { open: false, part: il[0], guess: false });
  assert.deepEqual(planLink(il, "103rd"), { open: false, part: il[1], guess: false }, "older session: earlier sessions");
  assert.deepEqual(planLink([{ ...il[0], cloned: true }, il[1]], "104th"), { open: true });
  assert.deepEqual(planLink([il[0], { ...il[1], cloned: true }], "104th"), { open: false, part: il[0], guess: false }, "only the archive is here: offer the current part");
  assert.deepEqual(planLink([part("current", "2025, 2026"), il[1]], "2026"), { open: false, part: part("current", "2025, 2026"), guess: false });
  assert.deepEqual(planLink([part("current", "All sessions, kept up to date", true)], "1999"), { open: true });
  assert.deepEqual(planLink([part("current", "Current session"), il[1]], "2020"), { open: false, part: il[1], guess: true }, "current part doesn't say which sessions: a guess");
  assert.deepEqual(planLink([part("current", "104th")], "103rd"), { open: false, part: part("current", "104th"), guess: true }, "no archive to look in");
  assert.deepEqual(planLink([part("archive", "Earlier sessions")], "2001"), { open: false, part: part("archive", "Earlier sessions"), guess: false });
  assert.deepEqual(planLink([il[0], { ...il[1], cloned: true }], ""), { open: true }, "no session: whatever is downloaded");
  assert.deepEqual(planLink([], "104th"), { open: false, part: null, guess: true });
});
