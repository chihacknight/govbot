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

test("the Chicago Data Portal and the Census Bureau are credited where their data is used", () => {
  assert.equal(badgeText("portal"), "Ward map from the City of Chicago Data Portal");
  assert.equal(badgeText("census"), "From the U.S. Census Bureau");
  assert.match(creditText("census"), /address lookup from the U\.S\. Census Bureau/);
  assert.equal(CREDITS.portal.links[0].url, "https://data.cityofchicago.org");
  assert.equal(CREDITS.census.links[0].url, "https://www.census.gov");
});
