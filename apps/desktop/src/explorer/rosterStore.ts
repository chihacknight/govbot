// Loads rosters through the people_roster command and keeps them, so the people list and
// every bill panel share one read per jurisdiction. A roster that was never downloaded is
// `missing`, which is a state to show ("roster not downloaded, try again"), not an error.
//
// Only rosters that were read are kept: `missing` and errors are asked again next time (a
// data download fetches the roster in the background). Everything is dropped when the data
// folder or what's downloaded in it changes (`resetRosters`).

import { invoke } from "@tauri-apps/api/core";
import { indexRoster, type Roster, type RosterIndex } from "./people.ts";

export type Loaded = { roster: Roster; index: RosterIndex };
export type RosterState = { kind: "ok"; loaded: Loaded } | { kind: "missing" } | { kind: "error"; message: string };

const cache = new Map<string, Promise<RosterState>>();
let generation = "";

async function read(code: string): Promise<RosterState> {
  try {
    const text = await invoke<string | null>("people_roster", { code });
    if (!text) return { kind: "missing" };
    const roster = JSON.parse(text) as Roster;
    return { kind: "ok", loaded: { roster, index: indexRoster(roster.people) } };
  } catch (e) {
    return { kind: "error", message: String(e) };
  }
}

/** Forget every roster when `key` (the data folder and its downloads) differs from last time. */
export function resetRosters(key: string) {
  if (key === generation) return;
  generation = key;
  cache.clear();
}

/** A roster by its file code (`rosterCode`): read once while it is there. */
export function loadRoster(code: string): Promise<RosterState> {
  let p = cache.get(code);
  if (!p) {
    p = read(code);
    cache.set(code, p);
    p.then((s) => {
      if (s.kind !== "ok" && cache.get(code) === p) cache.delete(code);
    });
  }
  return p;
}

/** Download a roster (network, once), then read it again. On failure the cached state is
 *  dropped too, since the CLI can fail after writing one of its files. */
export async function downloadRoster(code: string): Promise<RosterState> {
  try {
    await invoke("fetch_roster", { code });
  } finally {
    cache.delete(code);
  }
  return loadRoster(code);
}
