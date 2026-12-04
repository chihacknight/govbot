import test from "node:test";
import assert from "node:assert/strict";
import { billLink, parseBillLink } from "../src/explorer/deepLink.ts";

test("a bill link reads back to the bill", () => {
  const b = { state: "il", session: "104th", bill: "HB1369" };
  assert.equal(billLink(b), "govbot://bill/il/104th/HB1369");
  assert.deepEqual(parseBillLink(billLink(b)), { ...b, id: "HB1369" });
});

test("no session, spaces and a trailing slash", () => {
  assert.equal(billLink({ state: "wy", session: "", bill: "HB 12" }), "govbot://bill/wy/HB%2012");
  assert.deepEqual(parseBillLink("govbot://bill/wy/HB%2012/"), { state: "wy", session: "", bill: "HB 12", id: "HB 12" });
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
