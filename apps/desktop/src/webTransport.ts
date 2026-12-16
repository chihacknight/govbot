// The web view's side of the transport (src/transport.ts): the same UI in a browser, talking to
// the app's built-in server (src-tauri/src/web.rs) instead of Tauri's IPC. No Tauri imports here,
// so `npm test` can run it (tests/webtransport.test.mjs).

export const TOKEN_KEY = "govbot-web-token";

/** The token from the page's address (`/?token=...`), and the address without it. */
export function tokenFromUrl(href: string): { token: string | null; clean: string } {
  const u = new URL(href);
  const token = u.searchParams.get("token");
  u.searchParams.delete("token");
  return { token: token || null, clean: u.pathname + u.search + u.hash };
}

export type SseEvent = { event: string; data: string };

/** Split a Server-Sent Events buffer into whole events and the unfinished rest. Comments
 *  (`: ping`) and events without data are dropped. */
export function parseSse(buffer: string): { events: SseEvent[]; rest: string } {
  const text = buffer.replace(/\r\n?/g, "\n");
  const blocks = text.split("\n\n");
  const rest = blocks.pop() ?? "";
  const events: SseEvent[] = [];
  for (const block of blocks) {
    let event = "message";
    const data: string[] = [];
    for (const line of block.split("\n")) {
      if (!line || line.startsWith(":")) continue;
      const i = line.indexOf(":");
      const field = i < 0 ? line : line.slice(0, i);
      const value = i < 0 ? "" : line.slice(i + 1).replace(/^ /, "");
      if (field === "event") event = value;
      else if (field === "data") data.push(value);
    }
    if (data.length) events.push({ event, data: data.join("\n") });
  }
  return { events, rest };
}

/** What a failed API call rejects with: the command's own error (as Tauri's `invoke` would
 *  reject), else the HTTP status. */
export function apiError(status: number, body: string): unknown {
  try {
    return JSON.parse(body);
  } catch {
    return body || `HTTP ${status}`;
  }
}
