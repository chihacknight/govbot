// Loads rosters through the people_roster command and keeps them, so the people list and
// every bill panel share one read per jurisdiction. A roster that was never downloaded is
// `missing`, which is a state to show ("roster not downloaded, try again"), not an error.

import { invoke } from "@tauri-apps/api/core";
import { indexRoster, type Roster, type RosterIndex } from "./people.ts";

export type Loaded = { roster: Roster; index: RosterIndex };
export type RosterState = { kind: "ok"; loaded: Loaded } | { kind: "missing" } | { kind: "error"; message: string };

const cache = new Map<string, Promise<RosterState>>();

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

/** The roster of a two-letter jurisdiction code, read once until `forget` or a fetch. */
export function loadRoster(code: string): Promise<RosterState> {
  let p = cache.get(code);
  if (!p) cache.set(code, (p = read(code)));
  return p;
}

export function forgetRoster(code?: string) {
  if (code) cache.delete(code);
  else cache.clear();
}

/** Download a jurisdiction's roster (network, once), then read it again. */
export async function downloadRoster(code: string): Promise<RosterState> {
  await invoke("fetch_roster", { code });
  forgetRoster(code);
  return loadRoster(code);
}
