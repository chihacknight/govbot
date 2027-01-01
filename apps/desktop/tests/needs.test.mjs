// src/dashboards/needs.ts: the "Needs: ..." line, which job installs a need, and the
// "Request a catalog" issue link.
import { test } from "node:test";
import assert from "node:assert/strict";
import { installKey, needsLine, requestCatalogUrl } from "../src/dashboards/needs.ts";

test("the heading names what is missing", () => {
  const n = (title) => ({ id: title, title, install: null });
  assert.equal(needsLine([n("U.S. Congress legislation")]), "Needs: U.S. Congress legislation");
  assert.equal(needsLine([n("A"), n("B")]), "Needs: A and B");
  assert.equal(needsLine([n("A"), n("B"), n("C")]), "Needs: A, B and C");
});

test("an install is shown as on its way by its job", () => {
  assert.ok(installKey("legislation-il")("download:il:current"));
  assert.ok(!installKey("legislation-il")("download:ilx:current"));
  assert.ok(!installKey("legislation-usa")("download:us:current"));
  assert.ok(installKey("chi-council")("download:chi:current"));
  assert.ok(installKey("federal-executive-orders")("exec_orders"));
  assert.ok(installKey("fec-donors")("fec:all"));
});

test("Request a catalog opens a filled-in issue that says nothing about the person", () => {
  const url = new URL(requestCatalogUrl({ tab: "For You", version: "0.2.0" }));
  assert.equal(url.origin + url.pathname, "https://github.com/chihacknight/govbot/issues/new");
  assert.equal(url.searchParams.get("template"), "catalog-request.md");
  assert.equal(url.searchParams.get("title"), "Catalog request: ");
  const body = url.searchParams.get("body");
  assert.match(body, /What data would you like to see\?/);
  assert.match(body, /Where does it come from\?/);
  assert.match(body, /Asked from Govbot Desktop 0\.2\.0, For You\.$/);
  assert.doesNotMatch(requestCatalogUrl({ tab: "Settings", version: null }), /null/);
});
