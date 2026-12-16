// Rosters: who holds each seat, the state's and Congress's, read from this computer and downloaded
// once if missing. Shared by Settings > You (the district pick, the address lookup) and For You's
// setup (which needs them on disk before `govbot audit`).
import { invoke } from "../transport.ts";
import type { Person, Roster } from "../explorer/people.ts";

let lists = $state.raw<Record<string, Person[]>>({});
/** Per state code: a roster being read, and why the last read failed. Kept per code so For You
 *  reading one state doesn't block or clear Settings' pick of another. */
export const rosterState = $state({ busy: {} as Record<string, boolean>, error: {} as Record<string, string> });

/** The lists read so far, by code ("us" is Congress). */
export const rosters = () => lists;

async function readRoster(code: string): Promise<Person[] | null> {
  const text = await invoke<string | null>("people_roster", { code });
  return text ? (JSON.parse(text) as Roster).people : null;
}
// One roster download at a time: each also writes Congress's list, and two at once (typing
// "Illinois" passes through Idaho) trip over each other's files.
let fetching: Promise<unknown> = Promise.resolve();
function fetchRoster(code: string): Promise<unknown> {
  const next = fetching.then(() => invoke("fetch_roster", { code }));
  fetching = next.catch(() => {});
  return next;
}

/** Read (or download, then read) a state's roster and Congress's. A failure is kept in
 *  `rosterState.error[code]`. `name` names the state in the error. */
export async function loadRosters(code: string, name: string) {
  delete rosterState.error[code];
  rosterState.busy[code] = true;
  try {
    let st = await readRoster(code);
    let us = await readRoster("us");
    if (!st || !us) {
      await fetchRoster(code).catch((e) => {
        throw new Error(`Couldn't download the list of who holds each seat: ${e}`);
      });
      st = await readRoster(code);
      us = await readRoster("us");
    }
    if (!st) throw new Error(`Govbot doesn't have a list of ${name}'s legislators yet, so it can't tell who holds each seat. Pick another state, or try again later.`);
    lists = { ...lists, [code]: st, us: us ?? [] };
  } catch (e) {
    rosterState.error[code] = String(e);
  } finally {
    delete rosterState.busy[code];
  }
}
