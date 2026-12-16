// Every "Improve tagging" run Claude Code is doing in the background (improve_run.rs), fed by the
// `improve` events and, on start or a reload, by `improve_runs`. The panels (ImproveRun.svelte)
// read runs from here, so a run started from a scorecard shows in "How your issues are found".

import { invoke, listen } from "../transport.ts";
import { newer, runKey, type Run } from "./improveRun.ts";

export const improveRuns = $state({ byKey: {} as Record<string, Run> });

function take(r: Run) {
  const k = runKey(r.slug, r.state);
  if (r.status === "discarded") {
    if (improveRuns.byKey[k]?.started === r.started) delete improveRuns.byKey[k];
    return;
  }
  if (newer(improveRuns.byKey[k], r)) improveRuns.byKey[k] = r;
}

let started = false;
/** Start listening (once per window). */
export function startImproveRuns() {
  if (started) return;
  started = true;
  void listen<Run>("improve", (e) => take(e.payload));
  invoke<Run[]>("improve_runs")
    .then((list) => list.forEach(take))
    .catch(() => {
      // An app without headless runs: the clipboard flow stands.
    });
}

/** Whether Improve can run Claude Code here: installed, with Govbot connected. Asked on every
 *  click (it only reads a file), so connecting later counts at once. */
export async function canRunHere(): Promise<boolean> {
  try {
    return await invoke<boolean>("improve_available");
  } catch {
    return false;
  }
}

export async function startRun(slug: string, state: string, label: string): Promise<Run> {
  startImproveRuns();
  const r = await invoke<Run>("improve_start", { slug, state, label });
  take(r);
  return r;
}

export function stopRun(r: Run) {
  void invoke("improve_cancel", { id: r.job_id }).catch(() => {});
}

export async function applyRun(r: Run) {
  take(await invoke<Run>("improve_apply", { slug: r.slug, state: r.state }));
}

export async function closeRun(r: Run) {
  await invoke("improve_discard", { slug: r.slug, state: r.state }).catch(() => {});
  take({ ...r, status: "discarded" });
}
