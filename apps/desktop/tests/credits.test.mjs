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
