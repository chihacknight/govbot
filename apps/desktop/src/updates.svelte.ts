// How Govbot Desktop keeps itself up to date (see "Updates" in apps/desktop/README.md).
//
// 1. On launch, and every 6 hours while open, ask the latest GitHub release for
//    latest.json (Tauri's updater, configured in tauri.conf.json → plugins.updater).
// 2. If it names a newer version, download it in the background. Tauri checks the
//    download's signature against the public key built into this app before using it.
// 3. Show "Restart to update". Restarting installs it; the new version's first launch
//    copies its own govbot CLI and MCP server into ~/.govbot/bin, so those update too.
// If anything fails (offline, a .deb install the updater can't replace), the app keeps
// running the current version; a failed install offers the download page instead.

import { check, type Update } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";
import { getVersion } from "@tauri-apps/api/app";
import { invoke, isWeb } from "./transport.ts";

export type UpdateState =
  | { state: "idle" } // not checked yet, or the last check found nothing newer
  | { state: "checking" }
  | { state: "up_to_date"; checkedAt: number }
  | { state: "downloading"; version: string; percent: number | null }
  | { state: "ready"; version: string }
  | { state: "installing"; version: string }
  | { state: "failed"; version: string | null; message: string };

export const DOWNLOAD_PAGE = "https://getgovbot.org/download/";
const EVERY = 6 * 60 * 60 * 1000;

export const updates = $state<{ current: string; s: UpdateState }>({
  current: "",
  s: { state: "idle" },
});

let pending: Update | null = null;

function log(event: string, detail: unknown) {
  invoke("log_app_event", { event, detail }).catch(() => {});
}

/** Look for a newer version and download it. `quiet` (the automatic checks) shows
 *  nothing when there's no update or the check itself fails, e.g. offline. */
export async function checkForUpdates(quiet = true) {
  const busy = ["checking", "downloading", "ready", "installing"];
  if (busy.includes(updates.s.state)) return;
  updates.s = { state: "checking" };
  let update: Update | null;
  try {
    update = await check();
  } catch (e) {
    log("update_check_failed", String(e));
    updates.s = quiet ? { state: "idle" } : { state: "failed", version: null, message: "Couldn't reach GitHub to check for updates." };
    return;
  }
  if (!update) {
    updates.s = { state: "up_to_date", checkedAt: Date.now() };
    return;
  }
  const version = update.version;
  log("update_found", { from: updates.current, to: version });
  let total = 0;
  let got = 0;
  updates.s = { state: "downloading", version, percent: null };
  try {
    await update.download((e) => {
      if (e.event === "Started") total = e.data.contentLength ?? 0;
      if (e.event === "Progress") {
        got += e.data.chunkLength;
        if (total) updates.s = { state: "downloading", version, percent: Math.round((got / total) * 100) };
      }
    });
    pending = update;
    updates.s = { state: "ready", version };
    log("update_ready", version);
  } catch (e) {
    log("update_download_failed", { version, error: String(e) });
    updates.s = { state: "failed", version, message: "The update didn't download." };
  }
}

/** Install the downloaded update and start the new version. On Windows the installer
 *  closes the app itself and reopens it. */
export async function restartToUpdate() {
  if (!pending || updates.s.state !== "ready") return;
  const version = updates.s.version;
  updates.s = { state: "installing", version };
  try {
    await pending.install();
    log("update_installed", version);
    await relaunch();
  } catch (e) {
    log("update_install_failed", { version, error: String(e) });
    updates.s = { state: "failed", version, message: "The update couldn't be installed here." };
  }
}

/** Start checking: once now, then every 6 hours. Returns a stop function. The web view
 *  (a browser) doesn't update the app: the window it comes from does. */
export function startUpdates(): () => void {
  if (isWeb) return () => {};
  getVersion().then((v) => (updates.current = v)).catch(() => {});
  checkForUpdates();
  const id = setInterval(() => checkForUpdates(), EVERY);
  return () => clearInterval(id);
}
