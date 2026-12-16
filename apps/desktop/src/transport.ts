// One transport for the window and the web view. In the desktop window (Tauri), `invoke` and
// `listen` are Tauri's own. In a browser opened from Settings > Web view (or `--serve`), they go
// to the app's built-in server (src-tauri/src/web.rs): POST /api/invoke/<command> and a
// Server-Sent Events stream at /api/events. If the server was started with a token
// (GOVBOT_WEB_TOKEN), the page's address carries it once and it goes in the X-Govbot-Token header;
// it is kept in sessionStorage so reloads keep working. Native-only things degrade: links open in a new tab, the folder picker
// is a text prompt, "Show in folder" shows the path.

import { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { listen as tauriListen, type Event, type EventCallback, type UnlistenFn } from "@tauri-apps/api/event";
import { openUrl as tauriOpenUrl, revealItemInDir as tauriReveal } from "@tauri-apps/plugin-opener";
import { open as tauriOpenDialog } from "@tauri-apps/plugin-dialog";
import { TOKEN_KEY, apiError, parseSse, tokenFromUrl } from "./webTransport.ts";

/** True in a browser (the web view), false in the desktop window. */
export const isWeb = typeof window !== "undefined" && !("__TAURI_INTERNALS__" in window);

let token: string | null = null;
function webToken(): string {
  if (token !== null) return token;
  const { token: fromUrl, clean } = tokenFromUrl(location.href);
  if (fromUrl) {
    sessionStorage.setItem(TOKEN_KEY, fromUrl);
    // Out of the address bar, so it isn't shown or bookmarked by accident.
    history.replaceState(history.state, "", clean);
  }
  token = fromUrl ?? sessionStorage.getItem(TOKEN_KEY) ?? "";
  return token;
}
if (isWeb) webToken();

function tokenHeader(): Record<string, string> {
  const t = webToken();
  return t ? { "x-govbot-token": t } : {};
}

export async function invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (!isWeb) return tauriInvoke<T>(cmd, args);
  const r = await fetch(`/api/invoke/${encodeURIComponent(cmd)}`, {
    method: "POST",
    headers: { "content-type": "application/json", ...tokenHeader() },
    body: JSON.stringify(args ?? {}),
  });
  const body = await r.text();
  if (!r.ok) throw apiError(r.status, body);
  return (body ? JSON.parse(body) : null) as T;
}

// One event stream per page, shared by every listener.
/** Sent to listeners (web view only) each time the event stream connects or reconnects. */
export const STREAM_OPEN = "govbot-stream-open";
const handlers = new Map<string, Set<(e: Event<unknown>) => void>>();
let streaming = false;

async function stream() {
  streaming = true;
  let id = 0;
  for (;;) {
    try {
      const r = await fetch("/api/events", { headers: tokenHeader() });
      // A wrong token won't get better by trying again.
      if (r.status === 401 || r.status === 403) return;
      if (!r.ok || !r.body) throw new Error(`HTTP ${r.status}`);
      // Connected (again): events sent while the stream was down are lost, so listeners of
      // STREAM_OPEN read the state afresh (the jobs store asks for the jobs list).
      for (const h of handlers.get(STREAM_OPEN) ?? []) h({ event: STREAM_OPEN, id: ++id, payload: null } as Event<unknown>);
      const reader = r.body.pipeThrough(new TextDecoderStream()).getReader();
      let buffer = "";
      for (;;) {
        const { value, done } = await reader.read();
        if (done) break;
        const parsed = parseSse(buffer + value);
        buffer = parsed.rest;
        for (const ev of parsed.events) {
          let payload: unknown;
          try {
            payload = JSON.parse(ev.data);
          } catch {
            continue;
          }
          for (const h of handlers.get(ev.event) ?? []) h({ event: ev.event, id: ++id, payload } as Event<unknown>);
        }
      }
    } catch {
      // The app restarted or the network dropped: try again shortly.
    }
    await new Promise((res) => setTimeout(res, 2000));
  }
}

export async function listen<T>(event: string, handler: EventCallback<T>): Promise<UnlistenFn> {
  if (!isWeb) return tauriListen<T>(event, handler);
  const h = handler as (e: Event<unknown>) => void;
  if (!handlers.has(event)) handlers.set(event, new Set());
  handlers.get(event)!.add(h);
  if (!streaming) void stream();
  return () => {
    handlers.get(event)?.delete(h);
  };
}

/** Open a web page: the system browser from the window, a new tab from the web view. */
export async function openUrl(url: string): Promise<void> {
  if (!isWeb) return tauriOpenUrl(url);
  window.open(url, "_blank", "noopener,noreferrer");
}

/** Show a file or folder: Finder / File Explorer from the window. The browser can't open a
 *  folder on the computer running Govbot, so the web view shows the path to copy. */
export async function revealItemInDir(path: string): Promise<void> {
  if (!isWeb) return tauriReveal(path);
  window.prompt("This is on the computer running Govbot. Its path:", path);
}

/** Choose a folder: the native picker in the window, a typed path in the web view. */
export async function pickFolder(opts: { defaultPath?: string; title: string }): Promise<string | null> {
  if (!isWeb) {
    const picked = await tauriOpenDialog({ directory: true, multiple: false, defaultPath: opts.defaultPath, title: opts.title });
    return typeof picked === "string" ? picked : null;
  }
  const typed = window.prompt(`${opts.title}: type the full path of a folder on the computer running Govbot.`, opts.defaultPath ?? "");
  return typed?.trim() || null;
}
