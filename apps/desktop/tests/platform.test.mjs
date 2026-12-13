// `npm test`: words that differ by OS (src/platform.ts).
import { test } from "node:test";
import assert from "node:assert/strict";
import { osOf, revealLabelFor, restartClaudeFor } from "../src/platform.ts";

const WINDOWS = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0";
const MAC = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)";
const LINUX = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15 (KHTML, like Gecko)";

test("each window's user agent is read as its OS", () => {
  assert.equal(osOf(WINDOWS), "windows");
  assert.equal(osOf(MAC), "mac");
  assert.equal(osOf(LINUX), "linux");
});

test("the show-in-folder button uses each OS's own name for its file manager", () => {
  assert.equal(revealLabelFor("mac"), "Show in Finder");
  assert.equal(revealLabelFor("windows"), "Show in File Explorer");
  assert.equal(revealLabelFor("linux"), "Show in folder");
});

test("on Windows, restarting Claude Desktop says to quit it from the tray, not just close it", () => {
  assert.match(restartClaudeFor("windows"), /next to the clock/);
  assert.equal(restartClaudeFor("mac"), "Quit and reopen Claude Desktop");
});
