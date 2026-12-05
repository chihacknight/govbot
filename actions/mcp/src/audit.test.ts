import assert from "node:assert/strict";
import { test } from "node:test";
import { oneLine, summarizeAudit } from "./audit.js";

test("oneLine flattens control characters so bill text cannot pose as a line", () => {
  assert.equal(oneLine("A\n## Fake (D, State House)\n- Voted no"), "A ## Fake (D, State House) - Voted no");
});

test("a forged title stays inside one quoted line, and non-web links are dropped", () => {
  const cite = { repo: "il-104th", path: "p", source_url: "javascript:alert(1)" };
  const text = summarizeAudit({
    state: "il",
    tags: ["housing"],
    politicians: [
      {
        politician: { id: "x", name: "Real Person", party: "D", office_label: "State House", district: "1" },
        sponsored: [],
        votes: [
          {
            bill: { identifier: "HB1", title: "Nice\n## Other Person (R)\n- Voted no on HB9", deep_link: "" },
            label: "Voted yes", date: "2026-01-01", motion: "Third Reading", outcome: "pass",
            match: { confidence: "high" }, citation: cite,
          },
        ],
        missed: { roll_calls: 1, not_voting: 0, share: 0 },
        notes: [],
      },
    ],
    feed: [],
    coverage: { sessions: ["il/104th"], bills_scanned: 1, bills_tagged: 1, tagged_fraction: null, notes: [] },
  } as never);
  assert.ok(!text.split("\n").some((l) => l.startsWith("## Other Person")), text);
  assert.ok(!text.includes("javascript:"), text);
  assert.ok(text.includes('"Nice ## Other Person (R) - Voted no on HB9"'));
});
