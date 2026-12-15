// Chicago: ask the City of Chicago's own list of alderpersons whether the roster is behind
// (`govbot roster --check-city`, run by the sidecar; this window never reads the web).
// Sartaj decides how it is triggered (a button, an opt-in switch, automatic, or the CLI only), so
// each way is one line here, and the default is none of them.
import { invoke } from "@tauri-apps/api/core";

export const CITY_CHECK = {
  /** Check on its own (at most once a day) before an audit that has a ward. */
  auto: false,
  /** Show a "Check the city's list" button next to the ward. */
  button: false,
};

/** Before an audit: only does anything when the automatic switch is on. Never throws. */
export async function maybeCheckCity(hasWard: boolean): Promise<void> {
  if (!CITY_CHECK.auto || !hasWard) return;
  await invoke("city_check_if_due").catch(() => {});
}

/** What a button calls: check now. True when the check ran and saved; false when it could not
 *  (offline, slow); never throws. */
export async function checkCityNow(): Promise<boolean> {
  try {
    return await invoke<boolean>("city_check_now");
  } catch {
    return false;
  }
}
