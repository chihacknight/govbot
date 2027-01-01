import { test } from "node:test";
import assert from "node:assert/strict";
import { typedCity, wardPlan, inChicagoBox, IN_CHICAGO, MAYBE_CHICAGO, NOT_CHICAGO } from "../src/politicians/chicagoWard.ts";

const wrigley = { lat: 41.94828, lon: -87.65532 };
test("the city the person typed, when they typed one", () => {
  assert.equal(typedCity("1060 W Addison St, Chicago, IL 60613"), "chicago");
  assert.equal(typedCity("1060 W Addison St, Chicago IL 60613"), "chicago");
  assert.equal(typedCity("1060 W Addison St 60613"), "");
  assert.equal(typedCity("1060 W Addison St, 60613"), "");
  assert.equal(typedCity("500 Chicago Ave, Evanston, IL 60201"), "evanston");
  assert.equal(typedCity("123 Lake St, Oak Park, Illinois 60302"), "oak park");
});

test("Chicago typed: download; a street and zip inside the box: download, asked politely; another city typed: no download", () => {
  assert.deepEqual(wardPlan("1060 W Addison St, Chicago, IL 60613", wrigley), { download: true, line: IN_CHICAGO });
  assert.deepEqual(wardPlan("1060 W Addison St 60613", wrigley), { download: true, line: MAYBE_CHICAGO });
  // 'Chicago Ave' in Evanston: the street's name never triggers the 108 MB download.
  assert.deepEqual(wardPlan("500 Chicago Ave, Evanston, IL 60201", { lat: 42.0481, lon: -87.6805 }), { download: false, line: NOT_CHICAGO });
  assert.deepEqual(wardPlan("123 Lake St, Oak Park, IL 60302", { lat: 41.8886, lon: -87.7845 }), { download: false, line: NOT_CHICAGO });
});

test("a neighbourhood or a typo inside the box takes the 'may be in Chicago' path and downloads", () => {
  assert.deepEqual(wardPlan("5500 S Lake Park Ave, Hyde Park, IL 60637", { lat: 41.7943, lon: -87.587 }), { download: true, line: MAYBE_CHICAGO });
  assert.deepEqual(wardPlan("1060 W Addison St, Chciago, IL 60613", wrigley), { download: true, line: MAYBE_CHICAGO });
  // a known neighbouring town inside the box is believed
  assert.deepEqual(wardPlan("500 Chicago Ave, Evanston, IL 60202", { lat: 42.02599, lon: -87.678 }), { download: false, line: NOT_CHICAGO });
  // a typed town outside the box never downloads
  assert.deepEqual(wardPlan("1 Main St, Naperville, IL 60540", { lat: 41.77, lon: -88.15 }), { download: false, line: NOT_CHICAGO });
});

test("outside the box: no download, a plain line", () => {
  assert.equal(inChicagoBox({ lat: 39.8, lon: -89.65 }), false);
  assert.deepEqual(wardPlan("1 Capitol Ave 62701", { lat: 39.8, lon: -89.65 }), { download: false, line: NOT_CHICAGO });
  assert.equal(inChicagoBox(wrigley), true);
});
