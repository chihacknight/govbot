// Whether a key of one's own for the FEC is saved (FecKey.svelte sets it). Money rows fetch
// on their own only when it is: the shared demo key allows about 10 calls an hour, so without
// one a row waits for a click.
import { invoke } from "@tauri-apps/api/core";

export const fecKey = $state<{ saved: boolean | null }>({ saved: null });

let asked: Promise<void> | null = null;
/** Reads the key status once per window (FecKey keeps it current after that). */
export function readFecKey(): Promise<void> {
  asked ??= invoke<boolean>("fec_key_status").then(
    (s) => void (fecKey.saved = s),
    () => void (fecKey.saved = false),
  );
  return asked;
}
