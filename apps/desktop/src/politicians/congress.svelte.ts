// Congress for "My Politicians". The state comes first so its cards show in a few minutes;
// Congress (a bigger download, and its own tagging run) follows while the person looks.
// The job lives here, outside the component, so it keeps going while they use other tabs.
// When it finishes, the saved setup records it (`Mine.congress`), so a return visit does not
// redo it; a visit that finds it unfinished (the app was closed) starts it again.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { MINE_KEY, readMine, scoredKey, tagProgress } from "./mine.ts";

type Phase = "idle" | "downloading" | "tagging" | "done" | "error";
type Job = { key: string; tags: string[]; own: Record<string, string> };

/** Where the Congress job is: `key` is the setup (state and issues) it is for. */
export const congress = $state({ phase: "idle" as Phase, key: "", line: "", error: "" });

let wanted: Job | null = null;
let running = false;
let listening = false;

/** Get Congress ready for this setup: download it if `have()` says it isn't here, then find
 *  its bills on the issues. Calling it again while it runs only updates what is wanted. */
export function getCongress(job: Job, have: () => boolean, download: (code: string) => Promise<string | null>) {
  wanted = job;
  if (running || (congress.phase === "done" && congress.key === job.key)) return;
  void run(have, download);
}

async function run(have: () => boolean, download: (code: string) => Promise<string | null>) {
  running = true;
  if (!listening) {
    listening = true;
    void listen<{ code: string; line: string }>("govbot-progress", (e) => {
      if (e.payload.code !== "tag:usa") return;
      const said = tagProgress(e.payload.line.trim());
      if (said) congress.line = said;
    });
  }
  try {
    while (wanted && !(congress.phase === "done" && congress.key === wanted.key)) {
      const job: Job = wanted;
      congress.key = job.key;
      congress.error = "";
      congress.line = "";
      if (!have()) {
        congress.phase = "downloading";
        const problem = await download("usa");
        if (problem) throw new Error(problem);
      }
      congress.phase = "tagging";
      await invoke("my_tag", { code: "usa", tags: job.tags, own: job.own });
      if (wanted.key !== job.key) continue; // the issues changed meanwhile: score again
      const m = readMine(localStorage.getItem(MINE_KEY));
      if (m && scoredKey(m) === job.key) localStorage.setItem(MINE_KEY, JSON.stringify({ ...m, congress: job.key }));
      congress.phase = "done";
    }
  } catch (e) {
    congress.phase = "error";
    congress.error = e instanceof Error ? e.message : String(e);
  } finally {
    running = false;
  }
}
