#!/usr/bin/env node
// Rebuilds src/explorer/us-states.json, the outlines the Explorer's map draws.
//
// Source: us-atlas 3.0.1 `states-10m.json` (ISC), a redistribution of the US Census Bureau's
// 2017 cartographic boundary files (public domain). Each state is projected with d3's
// Albers USA (lower 48 conic equal-area, Alaska and Hawaii as insets) and written as one SVG
// path. Puerto Rico and the other territories are left out: the map is the 50 states + DC.
//
// Run from apps/desktop (the packages are not dependencies of the app, so --no-save):
//   npm install --no-save --ignore-scripts us-atlas@3.0.1 topojson-client@3.1.0 d3-geo@3.1.2
//   node scripts/make-us-states.mjs
// Same inputs, same output: the file is a pure function of these pinned versions (the
// packages are exact and install scripts are off, so nothing else runs on your machine).
import { readFileSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { geoAlbersUsa, geoPath } from "d3-geo";
import { feature } from "topojson-client";

const require = createRequire(import.meta.url);
const atlas = JSON.parse(readFileSync(require.resolve("us-atlas/states-10m.json"), "utf8"));
const out = new URL("../src/explorer/us-states.json", import.meta.url);

const POSTAL = {
  Alabama: "AL", Alaska: "AK", Arizona: "AZ", Arkansas: "AR", California: "CA", Colorado: "CO",
  Connecticut: "CT", Delaware: "DE", "District of Columbia": "DC", Florida: "FL", Georgia: "GA",
  Hawaii: "HI", Idaho: "ID", Illinois: "IL", Indiana: "IN", Iowa: "IA", Kansas: "KS", Kentucky: "KY",
  Louisiana: "LA", Maine: "ME", Maryland: "MD", Massachusetts: "MA", Michigan: "MI", Minnesota: "MN",
  Mississippi: "MS", Missouri: "MO", Montana: "MT", Nebraska: "NE", Nevada: "NV", "New Hampshire": "NH",
  "New Jersey": "NJ", "New Mexico": "NM", "New York": "NY", "North Carolina": "NC", "North Dakota": "ND",
  Ohio: "OH", Oklahoma: "OK", Oregon: "OR", Pennsylvania: "PA", "Rhode Island": "RI",
  "South Carolina": "SC", "South Dakota": "SD", Tennessee: "TN", Texas: "TX", Utah: "UT", Vermont: "VT",
  Virginia: "VA", Washington: "WA", "West Virginia": "WV", Wisconsin: "WI", Wyoming: "WY",
};

const projection = geoAlbersUsa().scale(1300).translate([487.5, 305]);
const path = geoPath(projection).digits(1);
const states = [];
let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
for (const f of feature(atlas, atlas.objects.states).features) {
  const id = POSTAL[f.properties.name];
  if (!id) continue; // Puerto Rico and the like
  const d = path(f);
  if (!d) continue;
  states.push({ id, name: f.properties.name, d });
  const [[a, b], [c, e]] = path.bounds(f); // the extent of what was drawn
  minX = Math.min(minX, a); minY = Math.min(minY, b); maxX = Math.max(maxX, c); maxY = Math.max(maxY, e);
}
states.sort((a, b) => a.id.localeCompare(b.id));
if (states.length !== 51) throw new Error(`expected 50 states + DC, got ${states.length}`);

const pad = 4;
const r = (n) => Math.round(n);
const viewBox = `${r(minX - pad)} ${r(minY - pad)} ${r(maxX - minX + 2 * pad)} ${r(maxY - minY + 2 * pad)}`;
// The ISC license asks for its notice to travel with copies, so it travels in the file.
const source =
  "us-atlas 3.0.1 states-10m (ISC License, Copyright 2013-2019 Michael Bostock), from US Census Bureau cartographic boundary files (public domain); projected with d3-geo geoAlbersUsa; made by apps/desktop/scripts/make-us-states.mjs";
const text = JSON.stringify({ source, viewBox, states });
writeFileSync(out, text);
console.log(`${states.length} states, viewBox ${viewBox}, ${text.length} bytes`);
