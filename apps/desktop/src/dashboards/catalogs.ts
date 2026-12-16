// The catalog layer as the dashboard host sees it: Tauri commands in src-tauri/src/catalogs.rs.
// `catalogs_list` runs the CLI, so the host reuses its answer for a few seconds.

import { invoke, isWeb } from "../transport.ts";
import type { CatalogInfo, Manifest, QueryRequest, QueryResult } from "./bridge.ts";

type Listed = {
  id: string;
  types?: string[];
  status?: { installed?: boolean; updated?: number | null; fetched_at?: string | null; stale?: boolean; holds?: string | null; part?: string | null };
};

const text = (v: unknown): string | null => (typeof v === "string" && v ? v : null);

/** The registry's catalogs as the bridge needs them. `updated` (Unix seconds, when the copy here
 *  last changed) becomes ISO; `part`, `holds` and `stale` become the coverage note. */
export function toInfo(list: Listed[]): CatalogInfo[] {
  return list.map((c) => ({
    id: c.id,
    installed: c.status?.installed === true,
    types: Array.isArray(c.types) ? c.types : [],
    updated: typeof c.status?.updated === "number" ? new Date(c.status.updated * 1000).toISOString() : null,
    fetched_at: text(c.status?.fetched_at),
    coverage: { part: text(c.status?.part), holds: text(c.status?.holds), stale: c.status?.stale === true },
  }));
}

const FRESH_MS = 5000;
let cached: { at: number; list: Promise<CatalogInfo[]> } | null = null;

export function listCatalogs(): Promise<CatalogInfo[]> {
  if (!cached || Date.now() - cached.at > FRESH_MS) {
    const list = invoke<Listed[]>("catalogs_list", { sizes: false }).then(toInfo);
    cached = { at: Date.now(), list };
    list.catch(() => (cached = null));
  }
  return cached.list;
}

/** A query for one dashboard: the catalog layer checks that its dashboard.json names the catalog,
 *  and keeps only `issues` (what `settings` gives it) of the topics on bill rows. */
export function queryCatalog(dashboard: string, catalog: string, request: QueryRequest, issues: string[]): Promise<QueryResult> {
  return invoke<QueryResult>("catalog_query", { dashboard, catalog, request, issues });
}

/** The frame's URL: the entry page with a one-time token (src-tauri/src/dash_frame.rs). Only the
 *  desktop window serves dashboard pages (their govbot-dash:// scheme), so the web view says so. */
export function frameUrl(id: string, entry: string): Promise<string> {
  if (isWeb) return Promise.reject("This dashboard opens in the Govbot app window. The web view can't show dashboards yet.");
  return invoke<string>("dashboard_frame_url", { id, entry });
}

/** The dashboard's manifest as Rust read and checked it (src-tauri/src/dash_frame.rs). */
export function readManifest(id: string): Promise<Manifest & { entry: string }> {
  return invoke<Manifest & { entry: string }>("dashboard_manifest", { id });
}
