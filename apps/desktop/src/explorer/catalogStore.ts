// Catalog rows for every downloaded jurisdiction, read once and kept for the whole window,
// so the Recent strip and the all-states search share one read per jurisdiction and coming
// back to the Bills tab reads nothing. Keyed by data folder + code + stamp: a download
// changes the stamp, and the old copy is dropped. (Same idea as rosterStore.ts.)
//
// One bad jurisdiction must not hide the rest: when the batch call fails, each code is
// asked for on its own, the ones that work are kept, and the ones that don't are named.

import { invoke } from "@tauri-apps/api/core";
import type { Catalog, CatalogJurisdiction, Place, Row } from "./explorer.ts";

export type Loaded = { rows: Row[]; byCode: Map<string, Row[]>; failed: { name: string; message: string }[] };

const rowsOf = new Map<string, Row[]>();
const metaOf = new Map<string, CatalogJurisdiction>();
const pending = new Map<string, Promise<Row[] | Error>>();
const keyOf = (dir: string, p: Place) => `${dir}|${p.code}|${p.stamp}`;

async function ask(codes: string[]): Promise<Catalog> {
  return JSON.parse(await invoke<string>("explorer_catalog", { codes })) as Catalog;
}

function forget(dir: string, p: Place) {
  for (const k of [...rowsOf.keys()]) if (k.startsWith(`${dir}|${p.code}|`) && k !== keyOf(dir, p)) rowsOf.delete(k);
}

/** Start reading `list` (the ones not kept yet) as one call; a failed batch retries each code. */
function fetch(dir: string, list: Place[]) {
  const done = (p: Place, rows: Row[], meta?: CatalogJurisdiction) => {
    forget(dir, p);
    rowsOf.set(keyOf(dir, p), rows);
    if (meta) metaOf.set(keyOf(dir, p), meta);
    pending.delete(keyOf(dir, p));
    return rows;
  };
  const failed = (p: Place, e: unknown) => {
    pending.delete(keyOf(dir, p));
    return e instanceof Error ? e : new Error(String(e));
  };
  const batch = ask(list.map((p) => p.code));
  for (const p of list) {
    pending.set(
      keyOf(dir, p),
      batch.then(
        (all) => done(p, all.bills.filter((r) => r.state === p.code), all.jurisdictions.find((j) => j.locale === p.code)),
        // Only this code, so a corrupt folder elsewhere doesn't take the others with it.
        () => ask([p.code]).then((one) => done(p, one.bills.filter((r) => r.state === p.code), one.jurisdictions.find((j) => j.locale === p.code)), (e) => failed(p, e)),
      ),
    );
  }
}

/** Rows of every place in `list`, in order, and the places that could not be read. */
export async function loadRows(dir: string, list: Place[]): Promise<Loaded> {
  const missing = list.filter((p) => !rowsOf.has(keyOf(dir, p)) && !pending.has(keyOf(dir, p)));
  if (missing.length) fetch(dir, missing);
  const byCode = new Map<string, Row[]>();
  const failed: Loaded["failed"] = [];
  for (const p of list) {
    const got = rowsOf.get(keyOf(dir, p)) ?? (await pending.get(keyOf(dir, p)));
    if (got instanceof Error) failed.push({ name: p.name, message: got.message });
    else byCode.set(p.code, got ?? []);
  }
  return { rows: list.flatMap((p) => byCode.get(p.code) ?? []), byCode, failed };
}

/** What the catalog said about a place the last time it was read (its repositories at their
 *  commits, and how many bills were checked for each topic); undefined before `loadRows`. */
export function metaFor(dir: string, p: Place): CatalogJurisdiction | undefined {
  return metaOf.get(keyOf(dir, p));
}

/** What to tell the person about states that could not be read ("" when all were). */
export function notIncluded(failed: Loaded["failed"]): string {
  if (!failed.length) return "";
  const which = failed.map((f) => `${f.name} (${f.message})`).join("; ");
  return `Not included, could not read their data: ${which}. The other states are shown.`;
}

/** Forget every kept catalog: their topics changed (the Topics tab sorted bills by topic),
 *  though the data's stamp didn't. */
export function resetCatalogs() {
  rowsOf.clear();
  metaOf.clear();
}
