// Campaign money for the window as a whole: whether a key of one's own for the FEC is saved
// (FecKey.svelte), and the one background fetch of the person's members of Congress
// (`donors_all`, an `fec` job). Money rows read their saved copies and reread them each time a
// fetch ends (`fecRun.gen`). On the FEC's hourly limit the fetch stops, keeps what it got, and
// tries again when the limit is up, while the window is open.
import { invoke } from "@tauri-apps/api/core";

export type Member = { bioguide: string; chamber: string; state: string };

export const fecKey = $state<{ saved: boolean | null }>({ saved: null });
export const fecRun = $state<{ gen: number; busy: boolean; limitedUntil: number | null }>({ gen: 0, busy: false, limitedUntil: null });

let asked: Promise<void> | null = null;
/** Reads the key status once per window (FecKey keeps it current after that). */
export function readFecKey(): Promise<void> {
  asked ??= invoke<boolean>("fec_key_status").then(
    (s) => void (fecKey.saved = s),
    () => void (fecKey.saved = false),
  );
  return asked;
}

let timer: ReturnType<typeof setTimeout> | undefined;
let last = "";
let members: Member[] = [];

/** Fetch these members' money, once: the same list again does nothing (the next try after a
 *  limit, or a new key, passes `again`). Members saved less than a week ago cost nothing. */
export function fetchMoney(list: Member[], again = false): void {
  const key = list.map((m) => m.bioguide).sort().join(",");
  if (!list.length || (key === last && !again)) return;
  last = key;
  members = list;
  clearTimeout(timer);
  fecRun.busy = true;
  invoke<{ fetched: number; limited_until: number | null }>("donors_all", { members: list })
    .then(
      (r) => {
        fecRun.limitedUntil = r.limited_until;
        if (r.limited_until) timer = setTimeout(() => fetchMoney(members, true), r.limited_until * 1000 - Date.now() + 5000);
      },
      () => {},
    )
    .finally(() => {
      fecRun.busy = false;
      fecRun.gen++;
    });
}

/** A key was saved: the limit was the old key's, so try again now. */
export function fetchMoneyAgain(): void {
  fecRun.limitedUntil = null;
  if (members.length) fetchMoney(members, true);
}

/** "3:40 PM" for a Unix time. */
export const clock = (secs: number) => new Date(secs * 1000).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
