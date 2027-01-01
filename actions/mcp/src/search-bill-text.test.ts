/**
 * search_bill_text: how the search's answer is put to the model, and what it says
 * when the text can't be searched. A fake `govbot` stands in for the CLI's failures.
 */

import assert from "node:assert/strict";
import { chmodSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

import { searchBillText, summarizePassages, type PassagesResponse } from "./tools.js";

function passage(id: string, state = "il"): Record<string, unknown> {
  return {
    state,
    session: "104th",
    id,
    bill: id,
    title: "RENT-SECURITY DEPOSITS",
    kind: "passage",
    section: "",
    text: "Prohibits a landlord from increasing rent by more than 3.5% in a 12-month period.",
    redline: false,
    scores: { bm25: 26.3, dense: 0.51, rrf: 0.047 },
    citation: {
      repo: `${state}-legislation`,
      commit: "8f2e29c",
      path: `country:us/state:${state}/sessions/104th/bills/${id}/files/bill_content_Introduced_extracted.txt`,
      source_url: `https://ilga.gov/Legislation/BillStatus?DocNum=${id}`,
    },
  };
}

function response(
  mode: PassagesResponse["query"]["mode"],
  results: Record<string, unknown>[],
  vectors: { done: number; docs: number } | null = { done: 314275, docs: 314275 },
): PassagesResponse {
  return {
    query: { text: "landlord raise rent", jurisdictions: ["il"], session: null, mode },
    results,
    truncation: { returned: results.length, total_matching: 356, limit: 10 },
    coverage: [
      {
        jurisdiction: "il",
        repos: [{ repo: "il-legislation", index: "ready", bills: 12100, bills_without_text: 709, vectors }],
      },
    ],
    caveats: ["Passages are excerpts of each bill's most final version; amendments are not searched."],
  };
}

function rowsOf(text: string): Record<string, unknown>[] {
  return text
    .split("\n")
    .filter((line) => line.startsWith("{"))
    .map((line) => JSON.parse(line) as Record<string, unknown>);
}

test("a ranked answer says how it ranked, what it searched, and cites each passage", () => {
  const repos = join("/home", "x", "govbot_data", "repos");
  const text = summarizePassages(response("hybrid", [passage("SB3530"), passage("SB1964")]), repos);
  assert.match(text, /^The 2 passages that best match the question, ranked by its words and by its meaning; one per bill, best first \(356 bills matched\)\./);
  assert.match(text, /il-legislation: 12,100 bills \(709 with no text yet\), searched by words and meaning\./);
  assert.match(text, /Read these before answering:\n  - Passages are excerpts/);
  assert.match(text, /an excerpt \(about 110 words\)/);
  assert.ok(text.includes(join(repos, "<citation.repo>")));
  const rows = rowsOf(text);
  assert.equal(rows.length, 2);
  assert.equal(rows[0]?.id, "SB3530");
  // The order is the ranking; the fused numbers would only cost characters.
  assert.equal(rows[0]?.scores, undefined);
  assert.deepEqual(rows[0]?.citation, passage("SB3530").citation);
});

test("a state with no or partial meaning index is named as searched by words", () => {
  const none = summarizePassages(response("bm25", [passage("SB3530")], null));
  assert.match(none, /ranked by its words only/);
  assert.match(none, /il-legislation: .* searched by words only \(no meaning index yet\)\./);
  // Meaning waits for a complete index (a part would rank its own bills first).
  const partial = summarizePassages(response("bm25", [passage("SB3530")], { done: 43008, docs: 501540 }));
  assert.match(partial, /ranked by its words only/);
  assert.match(partial, /il-legislation: .* searched by words only \(its meaning index is 8% built\)\./);
  const complete = summarizePassages(response("hybrid", [passage("SB3530")]));
  assert.match(complete, /il-legislation: .* searched by words and meaning\./);
});

test("a repo left out of the search says so", () => {
  const r = response("hybrid", [passage("SB3530")]);
  r.coverage[0]?.repos.push({ repo: "il-104th", index: "missing" }, { repo: "il-old", index: "unreadable" });
  const text = summarizePassages(r);
  assert.match(text, /il-104th: NOT searched, its text isn't indexed yet\./);
  assert.match(text, /il-old: NOT searched, its index can't be read\./);
});

test("a bill number returns that bill's text in order, not a ranking", () => {
  const whole = response("identifier", [passage("HB304"), passage("HB304")]);
  whole.truncation.total_matching = 2;
  assert.match(summarizePassages(whole), /^2 passages of the bill named in the question, in the bill's order\./);

  // A longer bill than the limit: how to read on.
  const text = summarizePassages(response("identifier", [passage("HB304"), passage("HB304")]));
  assert.match(text, /^2 passages of the bill named in the question, in the bill's order \(it has 356; ask again with a higher `limit`, up to 50, to read further\)\./);

  // At the 50 cap there is no reading on here: say so, never "ask again".
  const capped = response("identifier", Array.from({ length: 50 }, () => passage("HB304")));
  const atCap = summarizePassages(capped);
  assert.match(atCap, /\(it has 356; only the first 50 can be read here, so for the rest point to the bill's official page\)\./);
  assert.doesNotMatch(atCap, /ask again/);
});

test("a ranked answer says how to read more of one bill", () => {
  const text = summarizePassages(response("hybrid", [passage("SB3530")]));
  assert.match(text, /To read more of one bill, search its bill number with its jurisdiction and session/);
});

test("a passage whose redline was lost keeps its mark for the model", () => {
  const text = summarizePassages(response("hybrid", [{ ...passage("HB0045", "wy"), redline: true }]));
  assert.equal(rowsOf(text)[0]?.redline, true);
});

test("no match says so, with no empty rows or citation note", () => {
  const text = summarizePassages(response("hybrid", []), "/repos");
  assert.match(text, /^No passage of the indexed bill text matches\./);
  assert.doesNotMatch(text, /citation\.path/);
  assert.equal(rowsOf(text).length, 0);
});

// The failures below need a stub CLI, an sh script, which Windows can't start.
const unix = process.platform !== "win32";

function fakeGovbot(stderr: string): void {
  const dir = mkdtempSync(join(tmpdir(), "govbot-mcp-passages-"));
  const bin = join(dir, "govbot");
  writeFileSync(bin, `#!/bin/sh\necho "${stderr}" >&2\nexit 1\n`);
  chmodSync(bin, 0o755);
  process.env.GOVBOT_BIN = bin;
  process.env.GOVBOT_WORKSPACE = join(dir, "ws");
}

test("downloaded but not indexed: the command to index, and query meanwhile", { skip: !unix }, async () => {
  fakeGovbot("Error: None of the asked-for jurisdictions has a search index yet. Run \\`govbot index bills\\` first.");
  const out = await searchBillText({ text: "rent", jurisdictions: ["il"] });
  assert.equal(out.isError, true);
  assert.match(out.text, /downloaded, but their text has not been indexed/);
  assert.match(out.text, /index bills --govbot-dir ".*govbot_data"/);
  assert.match(out.text, /use `query` with `text`/);
});

test("not downloaded: the CLI's own clone advice is passed on", { skip: !unix }, async () => {
  fakeGovbot("Error: Nothing is downloaded for ca yet. Run \\`govbot clone ca\\` first.");
  const out = await searchBillText({ text: "rent", jurisdictions: ["ca"] });
  assert.equal(out.isError, true);
  assert.match(out.text, /Nothing is downloaded for ca yet\. Run `govbot clone ca` first\./);
  assert.match(out.text, /clone_government_data/);
});

test("a CLI too old for the search is told apart from missing data", { skip: !unix }, async () => {
  fakeGovbot("error: invalid value 'passages' for '[KIND]'");
  const out = await searchBillText({ text: "rent" });
  assert.equal(out.isError, true);
  assert.match(out.text, /older than this connector/);
});
