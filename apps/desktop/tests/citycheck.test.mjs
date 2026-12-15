import { test } from "node:test";
import assert from "node:assert/strict";

// The decision (button, opt-in, automatic, CLI only) is one line each; the default is none.
test("the city check is off by default and never throws", async () => {
  const calls = [];
  globalThis.window = globalThis;
  globalThis.__TAURI_INTERNALS__ = { invoke: async (cmd) => { calls.push(cmd); if (cmd === "city_check_now") throw new Error("offline"); return undefined; }, transformCallback: () => 0 };
  const { CITY_CHECK, maybeCheckCity, checkCityNow } = await import("../src/politicians/cityCheck.ts");
  assert.deepEqual(CITY_CHECK, { auto: false, button: false });
  await maybeCheckCity(true);
  assert.deepEqual(calls, [], "automatic is off: nothing runs");
  assert.equal(await checkCityNow(), false, "a failed check answers false, not an error");
  CITY_CHECK.auto = true;
  await maybeCheckCity(false);
  assert.equal(calls.filter((c) => c === "city_check_if_due").length, 0, "no ward: nothing");
  await maybeCheckCity(true);
  assert.equal(calls.filter((c) => c === "city_check_if_due").length, 1, "switched on, with a ward: asks once");
});
