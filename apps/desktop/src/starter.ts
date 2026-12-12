// The places Govbot Desktop downloads by itself the first time it opens on Windows, so the
// Explorer has something to show (per request, Dec 2026). Only each place's current session.

/** Wanted first, in this order. */
export const STARTER = ["il", "wi", "mi", "mn", "dc"];
/** Stand-ins for a wanted place that has no current session to download (Minnesota, between
 *  sessions, has only its archive). */
export const STARTER_SPARES = ["oh", "in", "ia"];
export const STARTER_COUNT = 5;
/** Set once the first-launch download has started, so it never runs twice. */
export const STARTER_KEY = "govbot-starter-downloaded";

type Listed = { code: string; parts: { part: string; cloned: boolean }[] };

/** The codes to download: the wanted ones that have a current session, topped up from the
 *  spares; none when anything is downloaded already (not a first launch). */
export function starterPicks(list: Listed[]): string[] {
  if (list.some((j) => j.parts.some((p) => p.cloned))) return [];
  const ok = new Set(list.filter((j) => j.parts.some((p) => p.part === "current")).map((j) => j.code));
  return [...STARTER, ...STARTER_SPARES].filter((c) => ok.has(c)).slice(0, STARTER_COUNT);
}
