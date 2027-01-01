// `npm test`: the web view's transport helpers (src/webTransport.ts).
import { test } from "node:test";
import assert from "node:assert/strict";
import { tokenFromUrl, parseSse, apiError } from "../src/webTransport.ts";

test("the token comes from the address and is taken out of it", () => {
  assert.deepEqual(tokenFromUrl("http://127.0.0.1:4317/?token=abc123#x"), { token: "abc123", clean: "/#x" });
  assert.deepEqual(tokenFromUrl("http://127.0.0.1:4317/?a=1&token=t"), { token: "t", clean: "/?a=1" });
  assert.deepEqual(tokenFromUrl("http://127.0.0.1:4317/"), { token: null, clean: "/" });
});

test("server-sent events are split into whole events, the rest kept", () => {
  const { events, rest } = parseSse(': connected\n\nevent: job\ndata: {"id":"1"}\n\nevent: govbot-progress\ndata: {"co');
  assert.deepEqual(events, [{ event: "job", data: '{"id":"1"}' }]);
  assert.equal(rest, 'event: govbot-progress\ndata: {"co');
  const more = parseSse(rest + 'de":"il"}\n\n');
  assert.deepEqual(more.events, [{ event: "govbot-progress", data: '{"code":"il"}' }]);
  assert.equal(more.rest, "");
});

test("CRLF line ends and multi-line data are read", () => {
  const { events } = parseSse("event: x\r\ndata: a\r\ndata: b\r\n\r\n");
  assert.deepEqual(events, [{ event: "x", data: "a\nb" }]);
});

test("a failed call rejects with the command's own error", () => {
  assert.equal(apiError(500, '"no network"'), "no network");
  assert.equal(apiError(502, "Bad Gateway"), "Bad Gateway");
  assert.equal(apiError(502, ""), "HTTP 502");
});
