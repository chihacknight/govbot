// The Explorer's map: which jurisdictions are on this computer, how busy each is, and what
// the map can't hold (Congress, territories). The rules are the website's old Explore
// Legislation map (#160, #353): heat steps from quantiles of the non-zero counts, and a
// hatch for what isn't here. Pure, so `npm test` covers it.

/** One jurisdiction Govbot can download, from the Data list. */
export type Jurisdiction = { code: string; name: string };
/** The overview command's answer (src-tauri/src/overview.rs): bills per downloaded code. */
export type Overview = { states: { code: string; bills: number }[]; failed: { code: string; error: string }[] };

/** -1 not downloaded, 0 downloaded with no bills, then 1 (quieter) to 3 (busiest). */
export type Level = -1 | 0 | 1 | 2 | 3;

/** The fills, on the map's fixed dark background (#0A0E16): each step at least 1.7:1 from
 *  the next, the quietest 1.9:1 from the background (#353). -1 is the hatch pattern. */
export const FILL: Record<Level, string> = {
  [-1]: "url(#map-hatch)",
  0: "#3A4253",
  1: "#2A74A8",
  2: "#64BFEE",
  3: "#D2EEFC",
};
export const LEVEL_LABEL: Record<Level, string> = {
  [-1]: "Not downloaded",
  0: "No bills yet",
  1: "Quieter",
  2: "Active",
  3: "Busiest",
};

/** Each code's level. Downloaded codes are the keys of `counts`; the thresholds are the
 *  67th and 90th percentiles of the non-zero counts, as on the site, taken by nearest rank
 *  so two or three states still get different shades (one state is simply "busiest"). */
export function levels(codes: string[], counts: Map<string, number>): Map<string, Level> {
  const nz = [...counts.values()].filter((n) => n > 0).sort((a, b) => a - b);
  const q = (p: number) => (nz.length ? nz[Math.max(0, Math.ceil(nz.length * p) - 1)] : 0);
  const t2 = q(0.67);
  const t3 = q(0.9);
  const out = new Map<string, Level>();
  for (const c of codes) {
    const n = counts.get(c);
    out.set(c, n === undefined ? -1 : n <= 0 ? 0 : n >= t3 ? 3 : n >= t2 ? 2 : 1);
  }
  return out;
}

/** What the 50-state map can't show: Congress first, then the rest by name. */
export function offMap(all: Jurisdiction[], mapCodes: Set<string>): Jurisdiction[] {
  return all
    .filter((j) => !mapCodes.has(j.code))
    .sort((a, b) => Number(b.code === "usa") - Number(a.code === "usa") || a.name.localeCompare(b.name));
}

/** The list view: downloaded first (busiest first), then the rest by name. */
export function listOrder(all: Jurisdiction[], counts: Map<string, number>): Jurisdiction[] {
  return [...all].sort((a, b) => {
    const na = counts.get(a.code);
    const nb = counts.get(b.code);
    if ((na === undefined) !== (nb === undefined)) return na === undefined ? 1 : -1;
    return (nb ?? 0) - (na ?? 0) || a.name.localeCompare(b.name);
  });
}

/** The accessible name of a state on the map: "Illinois, 12,809 bills" / "Texas, not
 *  downloaded" / "Maine, downloaded but couldn't be read". */
export function stateLabel(name: string, n: number | undefined, unreadable = false): string {
  if (unreadable) return `${name}, downloaded but couldn't be read`;
  if (n === undefined) return `${name}, not downloaded`;
  return `${name}, ${n.toLocaleString("en-US")} ${n === 1 ? "bill" : "bills"}`;
}
