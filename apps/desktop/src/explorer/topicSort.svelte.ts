// The Topics tab's "Sort by topic" run, kept here rather than in the view so leaving the tab
// neither loses its progress nor lets a second run start; and the places it has sorted,
// remembered on this computer, so a place where none of the built-in topics matched a bill
// isn't offered again. A place is keyed by folder + code + its data's stamp: new data (a
// download or update) can be sorted again.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { ISSUES, tagProgress } from "../politicians/mine.ts";
import { sortedState, topicSetOf } from "./topics.ts";
import { resetCatalogs } from "./catalogStore.ts";
import type { Place } from "./explorer.ts";

const SORTED_KEY = "govbot-topics-sorted";

function readSorted(): string[] {
  try {
    const v = JSON.parse(localStorage.getItem(SORTED_KEY) ?? "[]");
    return Array.isArray(v) ? v.filter((x) => typeof x === "string") : [];
  } catch {
    return [];
  }
}

type Running = { code: string; name: string; line: string; done: number; of: number };
/** `round` goes up after every run: the catalogs read before it lack the new topics. */
export const topicSort = $state<{ running: Running | null; error: string; round: number; sorted: string[] }>({
  running: null,
  error: "",
  round: 0,
  sorted: readSorted(),
});

const TOPIC_SET = topicSetOf(ISSUES);
const keyOf = (folder: string, p: Place) => `${folder}|${p.code}|${p.stamp}|${TOPIC_SET}`;
/** "older": sorted here before the topic set last changed, so it lacks the newer topics. */
export const sortState = (folder: string, p: Place) => sortedState(topicSort.sorted, folder, p.code, String(p.stamp), TOPIC_SET);
export const wasSorted = (folder: string, p: Place) => sortState(folder, p) !== "never";

export async function sortPlaces(folder: string, list: Place[]) {
  if (topicSort.running || !list.length) return;
  topicSort.error = "";
  const off = await listen<{ code: string; line: string }>("govbot-progress", (e) => {
    const r = topicSort.running;
    if (!r || e.payload.code !== `tag:${r.code}`) return;
    const said = tagProgress(e.payload.line.trim());
    if (said) r.line = said;
  });
  try {
    for (const [i, p] of list.entries()) {
      topicSort.running = { code: p.code, name: p.name, line: "starting", done: i, of: list.length };
      try {
        await invoke<string>("my_tag", { code: p.code, tags: [...ISSUES], own: {} });
      } catch (e) {
        topicSort.error = `${p.name}: ${String(e)}`;
        break;
      }
      topicSort.sorted = [...topicSort.sorted.filter((k) => !k.startsWith(`${folder}|${p.code}|`)), keyOf(folder, p)];
      try {
        localStorage.setItem(SORTED_KEY, JSON.stringify(topicSort.sorted));
      } catch {
        // Not remembered: the place is offered again next time.
      }
    }
  } finally {
    off();
    topicSort.running = null;
    resetCatalogs();
    topicSort.round++;
  }
}
