/**
 * AI summaries (govbot summarize) reach Claude labelled, and the instructions say how to
 * speak about them. The CLI is a stub that prints one `query bills` answer carrying an
 * `ai_summary`, as `govbot query bills` does when the workspace has a summaries file.
 */

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

import { SERVER_INSTRUCTIONS } from "./instructions.js";

const SERVER = join(dirname(fileURLToPath(import.meta.url)), "index.js");
const SH_STUB = { skip: process.platform === "win32" ? "stub CLIs are sh scripts" : false };

const ANSWER = {
  query: { type: "bills" },
  results: [
    {
      identifier: "HB 1",
      title: "A bill",
      citation: { repo: "wy-legislation", path: "x/metadata.json" },
      ai_summary: {
        label: "AI summary",
        generated_by: "AI",
        summary: "It sets a rule.",
        based_on: "the bill text",
        truncated: false,
        model: "fake",
        generated_at: "2026-12-05T00:00:00Z",
        disclaimer: "Written by an AI model from the bill's text. It can be wrong or leave things out.",
      },
    },
  ],
  truncation: { returned: 1, total_matching: 1, limit: 20 },
  coverage: [],
  caveats: [],
};

function run(): string {
  const root = mkdtempSync(join(tmpdir(), "govbot-ai-"));
  const ws = join(root, "ws");
  mkdirSync(join(ws, "govbot_data", "repos", "wy-legislation", ".git"), { recursive: true });
  const bin = join(root, "govbot");
  writeFileSync(
    bin,
    `#!/bin/sh\nif [ "$1" = "--version" ]; then echo "govbot 9.9.9"; exit 0; fi\ncat <<'EOF'\n${JSON.stringify(ANSWER)}\nEOF\n`,
  );
  chmodSync(bin, 0o755);
  const requests = [
    { jsonrpc: "2.0", id: 1, method: "initialize", params: { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "t", version: "1" } } },
    { jsonrpc: "2.0", method: "notifications/initialized" },
    { jsonrpc: "2.0", id: 2, method: "tools/call", params: { name: "query", arguments: { type: "bills", jurisdictions: ["wy"] } } },
  ];
  const result = spawnSync(process.execPath, [SERVER], {
    input: requests.map((r) => JSON.stringify(r)).join("\n") + "\n",
    env: { ...process.env, GOVBOT_BIN: bin, GOVBOT_WORKSPACE: ws, GOVBOT_NO_UPDATE_CHECK: "1" },
    encoding: "utf8",
  });
  const reply = result.stdout.split("\n").filter(Boolean).map((l) => JSON.parse(l)).find((m) => m.id === 2);
  assert.ok(reply?.result, `no reply: ${result.stdout}${result.stderr}`);
  return reply.result.content.map((c: { text: string }) => c.text).join("\n");
}

test("a bill's ai_summary reaches Claude with its label and disclaimer", SH_STUB, () => {
  const text = run();
  assert.match(text, /"ai_summary"/);
  assert.match(text, /AI summary/);
  assert.match(text, /It can be wrong or leave things out/);
});

test("the instructions say to call it an AI summary and not to pass it off as the bill", () => {
  assert.match(SERVER_INSTRUCTIONS, /AI summaries are not the bill/);
  assert.match(SERVER_INSTRUCTIONS, /ai_summary/);
  assert.match(SERVER_INSTRUCTIONS, /never present it as the\s+legislature's own words/);
});
