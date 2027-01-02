/**
 * Guard the committed MCP tool/resource/prompt surface snapshot.
 *
 * `render-snapshots.sh` writes `__snapshots__/surface.json`, which is how tool
 * description and schema changes show up for review. Running the same render in
 * `npm test` keeps the snapshot from drifting silently.
 */

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const mcpRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const requestsPath = join(mcpRoot, "__snapshots__", "requests-surface.jsonl");
const snapshotPath = join(mcpRoot, "__snapshots__", "surface.json");
const sessionScript = join(mcpRoot, "scripts", "mcp-session.mjs");

type JsonValue =
  | null
  | boolean
  | number
  | string
  | JsonValue[]
  | { [key: string]: JsonValue };

/** Mirror `scripts/normalize-snapshot.py` so the check runs without Python (including Windows CI). */
export function normalizeSurface(messages: unknown[]): string {
  const normalized = messages.map((msg) => {
    if (msg && typeof msg === "object" && !Array.isArray(msg)) {
      const record = { ...(msg as Record<string, unknown>) };
      const result = record.result;
      if (result && typeof result === "object" && !Array.isArray(result)) {
        const resCopy = { ...(result as Record<string, unknown>) };
        if ("serverInfo" in resCopy && resCopy.serverInfo && typeof resCopy.serverInfo === "object") {
          resCopy.serverInfo = {
            ...(resCopy.serverInfo as Record<string, unknown>),
            version: "<version>",
          };
          const instructions = typeof resCopy.instructions === "string" ? resCopy.instructions : "";
          resCopy.instructions = `<${instructions.length} characters>`;
        }
        record.result = resCopy;
      }
      return record;
    }
    return msg;
  });
  return `${escapeNonAscii(JSON.stringify(sortKeys(normalized as JsonValue), null, 2))}\n`;
}

function sortKeys(value: JsonValue): JsonValue {
  if (Array.isArray(value)) {
    return value.map(sortKeys);
  }
  if (value !== null && typeof value === "object") {
    const out: { [key: string]: JsonValue } = {};
    for (const key of Object.keys(value).sort()) {
      out[key] = sortKeys(value[key]!);
    }
    return out;
  }
  return value;
}

function escapeNonAscii(text: string): string {
  return text.replace(/[^\x00-\x7f]/g, (ch) =>
    `\\u${ch.charCodeAt(0).toString(16).padStart(4, "0")}`,
  );
}

function formatFirstDiff(expected: string, actual: string): string {
  const expLines = expected.split("\n");
  const actLines = actual.split("\n");
  const len = Math.max(expLines.length, actLines.length);
  const diffs: string[] = [];
  for (let i = 0; i < len; i++) {
    if (expLines[i] !== actLines[i]) {
      const start = Math.max(0, i - 2);
      const end = Math.min(len, i + 4);
      diffs.push(`First difference at line ${i + 1}:`);
      for (let j = start; j < end; j++) {
        if (expLines[j] === actLines[j]) {
          diffs.push(`  ${j + 1}: ${expLines[j] ?? ""}`);
        } else {
          if (j < expLines.length) diffs.push(`- ${j + 1}: ${expLines[j]}`);
          if (j < actLines.length) diffs.push(`+ ${j + 1}: ${actLines[j]}`);
        }
      }
      break;
    }
  }
  return diffs.join("\n");
}

function renderCurrentSurface(): string {
  const workspace = mkdtempSync(join(tmpdir(), "govbot-mcp-surface-"));
  try {
    const run = spawnSync(process.execPath, [sessionScript, requestsPath], {
      cwd: mcpRoot,
      encoding: "utf8",
      env: {
        ...process.env,
        GOVBOT_WORKSPACE: workspace,
        GOVBOT_NO_UPDATE_CHECK: "1",
      },
    });
    assert.equal(
      run.status,
      0,
      `mcp-session.mjs exited with ${run.status}: ${run.stderr}`,
    );
    return normalizeSurface(JSON.parse(run.stdout) as unknown[]);
  } finally {
    rmSync(workspace, { recursive: true, force: true });
  }
}

test("normalizeSurface masks server version and instructions length", () => {
  const sample = [
    {
      id: 1,
      jsonrpc: "2.0",
      result: {
        serverInfo: { name: "govbot", version: "9.9.9-test" },
        instructions: "hello",
      },
    },
  ];
  const parsed = JSON.parse(normalizeSurface(sample));
  assert.equal(parsed[0].result.serverInfo.version, "<version>");
  assert.equal(parsed[0].result.instructions, "<5 characters>");
});

test("committed __snapshots__/surface.json matches current MCP surface", () => {
  const expected = readFileSync(snapshotPath, "utf8").replace(/\r\n/g, "\n");
  const actual = renderCurrentSurface();
  if (actual !== expected) {
    assert.fail(
      `MCP tool surface does not match __snapshots__/surface.json.\n` +
        `${formatFirstDiff(expected, actual)}\n` +
        `Run actions/mcp/render-snapshots.sh to regenerate the snapshot.`,
    );
  }
});
