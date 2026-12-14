// `npm test`: the data credits (src/credits/credits.ts).
import { test } from "node:test";
import assert from "node:assert/strict";
import { CREDITS, creditText } from "../src/credits/credits.ts";

test("credits are linked and read right", () => {
  assert.match(creditText("states"), /^Powered by Open States/);
  assert.ok(creditText("chicago").startsWith("Powered by DataMade (Councilmatic)"));
  assert.match(creditText("money"), /straight from the FEC \(fec\.gov\)/);
  for (const c of Object.values(CREDITS)) for (const l of c.links) assert.match(l.url, /^https:\/\//);
});

import { badgeText } from "../src/credits/credits.ts";
test("badges are short and lead with the source", () => {
  assert.equal(badgeText("states"), "Powered by Open States");
  assert.equal(badgeText("chicago"), "Powered by DataMade (Councilmatic)");
  assert.equal(badgeText("execOrders"), "From the Federal Register");
  assert.equal(badgeText("money"), "From FEC.gov");
});
