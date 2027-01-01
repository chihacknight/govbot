// The host side of the dashboard bridge (DASHBOARDS.md section 3). Pure logic, no DOM and no
// Tauri: DashboardHost.svelte feeds it each message that came from its own frame and posts back
// what it returns. A dashboard is untrusted code, so every message is checked for shape and
// size, every query against the manifest, and every `show` against the rows this host handed
// over. The ledger is what the Sources drawer and "Check sources" read: a dashboard can point at
// rows, never write a source.

import type { Citation } from "../politicians/audit.ts";
import type { Evidence, SourceSection } from "../home/sources.ts";

export type Manifest = {
  id: string;
  name: string;
  catalogs: { id: string; required?: boolean }[];
  listens?: string[];
  /** From Rust: `built-in` (Govbot's own, by content) or `untrusted` (registry or Claude-built). */
  trust?: "built-in" | "untrusted";
  /** From Rust: send this dashboard no settings (the Q55 switch, src-tauri/src/dash_frame.rs). */
  settings_withheld?: boolean;
};

/** The manifest as the bridge honours it: a dashboard whose settings are withheld listens to
 *  nothing, so `settings` answers `{}`, no settings event goes out and `hello` lists no listens. */
/** Catalogs whose rows tell where the person lives (`fec-donors` holds their own members, each
 *  with an FEC id that spells out the state and district). A dashboard whose settings are withheld
 *  is told they aren't installed. */
export const LOCATION_CATALOGS = new Set(["fec-donors"]);

export function effectiveManifest<M extends Manifest>(m: M): M {
  return m.settings_withheld ? { ...m, listens: [] } : m;
}

/** What a catalog's copy on this computer covers, in the catalog layer's words: `part` is
 *  legislation's `current` (this term) or `archive`, `holds` says what is in it ("This term's
 *  bills, votes and members"), `stale` is a live copy past its refresh time. */
export type Coverage = { part: string | null; holds: string | null; stale: boolean };
/** One catalog as the catalog layer (src-tauri/src/catalogs.rs) reports it. `updated` is when
 *  the copy on this computer last changed (ISO), not the data's own date. */
export type CatalogInfo = { id: string; installed: boolean; types: string[]; updated?: string | null; fetched_at?: string | null; coverage?: Coverage };
/** A query's stamp: `modified` is the data's own date (null when it has none), `fetched_at` when
 *  this computer got it from a live source. */
export type CatalogStamp = { id: string; modified: string | null; fetched_at: string | null; coverage: Coverage };
export type QueryRequest = { type: string; filter?: Record<string, unknown>; sort?: unknown; limit: number; offset: number };
/** What the catalog layer answers; the bridge adds the coverage to the stamp it passes on. */
export type QueryResult = {
  rows: Record<string, unknown>[];
  total: number;
  catalog?: { id?: string; modified?: string | null; fetched_at?: string | null };
  /** Votes filtered by `person`: whether govbot found them in the records. */
  person?: { query?: unknown; matched?: unknown };
};
export type Settings = {
  location?: { state: string; districts: { ocd: string; kind: string; name: string }[] };
  issues?: { slug: string; label: string }[];
};
export type Theme = "light" | "dark";

/** What the host needs from the app. All of it is trusted; nothing from the dashboard is. */
export type HostDeps = {
  manifest: Manifest;
  catalogs: () => Promise<CatalogInfo[]>;
  /** `issues`: the slugs `settings` gives this dashboard. Bill rows carry no other topics: the
   *  catalog layer takes the rest out (custom topic names included) before it filters. */
  query: (catalog: string, request: QueryRequest, issues: string[]) => Promise<QueryResult>;
  settings: () => Settings;
  theme: () => Theme;
  /** Opens the drawer at `ref`; false when the host won't now (no click in the frame just before,
   *  the drawer already open, or backing off after the person closed it). */
  openSources: (ref: string) => boolean;
  resize: (height: number) => void;
};

export type Reply = { govbot: 1; id: string; ok: true; result: unknown } | { govbot: 1; id: string; ok: false; error: { code: string; message: string } };

export const LIMITS = {
  id: 64,
  ref: 200,
  label: 300,
  showRows: 5000,
  filterKeys: 20,
  text: 500,
  defaultLimit: 100,
  maxLimit: 1000,
  inFlight: 8,
  maxHeight: 10000,
  ledgerRows: 200_000,
  shows: 5000,
};

const TYPES = new Set(["hello", "query", "settings", "show", "open-sources", "resize"]);

class BridgeError extends Error {
  code: string;
  constructor(code: string, message: string) {
    super(message);
    this.code = code;
  }
}
const fail = (code: string, message: string): never => {
  throw new BridgeError(code, message);
};

/** A plain `{...}` object: not an array, not null, not a class instance. */
function isPlain(v: unknown): v is Record<string, unknown> {
  if (v === null || typeof v !== "object" || Array.isArray(v)) return false;
  const proto = Object.getPrototypeOf(v);
  return proto === Object.prototype || proto === null;
}

const shortText = (v: unknown, max: number): v is string => typeof v === "string" && v.length > 0 && v.length <= max;

/** The request id a message carries, if it is a well-formed bridge request at all. Anything
 *  else is dropped without an answer: it isn't speaking the bridge. */
export function requestId(data: unknown): string | null {
  if (!isPlain(data) || data.govbot !== 1) return null;
  return shortText(data.id, LIMITS.id) ? data.id : null;
}

/** A filter value: a plain scalar for equality, or `{ contains: text }`. */
function checkFilter(f: unknown): Record<string, unknown> | undefined {
  if (f === undefined) return undefined;
  if (!isPlain(f)) return fail("bad-request", "filter must be an object");
  const keys = Object.keys(f);
  if (keys.length > LIMITS.filterKeys) fail("bad-request", `filter has more than ${LIMITS.filterKeys} fields`);
  const out: Record<string, unknown> = {};
  for (const k of keys) {
    if (!shortText(k, 64)) fail("bad-request", "filter field names are 1 to 64 characters");
    const v = f[k];
    if (v === null || typeof v === "boolean" || (typeof v === "number" && Number.isFinite(v)) || (typeof v === "string" && v.length <= LIMITS.text)) {
      out[k] = v;
    } else if (isPlain(v) && Object.keys(v).length === 1 && typeof v.contains === "string" && v.contains.length <= LIMITS.text) {
      out[k] = { contains: v.contains };
    } else {
      fail("bad-request", `filter.${k} must be a value or { contains: text }`);
    }
  }
  return out;
}

/** `sort` is a field name, "-field" for descending. */
function checkSort(s: unknown): string | undefined {
  if (s === undefined) return undefined;
  if (typeof s !== "string" || !/^-?[A-Za-z0-9_.]{1,64}$/.test(s)) return fail("bad-request", 'sort is a field name, "-field" for descending');
  return s;
}

function checkCount(v: unknown, name: string, dflt: number, max: number): number {
  if (v === undefined) return dflt;
  if (typeof v !== "number" || !Number.isInteger(v) || v < 0) return fail("bad-request", `${name} must be a whole number`);
  return Math.min(v, max);
}

/** One row the host handed over: which catalog, and the host's own copy of it. */
type Held = { catalog: CatalogStamp; row: Record<string, unknown> };
/** One point the dashboard put on screen. */
export type Shown = { ref: string; label: string; rows: string[] };

/** Everything one dashboard was given and showed, for one load of its page: the host starts a
 *  new ledger on every load, so the drawer and "Check sources" describe what is on screen now. */
export class Ledger {
  rows = new Map<string, Held>();
  shown = new Map<string, Shown>();
  private keys = new Map<string, string>();
  private next = 0;

  /** An `_id` for a row the catalog layer gave none: the same row (same catalog, file and
   *  record) keeps one id for the load. */
  idFor(catalog: string, row: Record<string, unknown>): string {
    const src = isPlain(row._source) ? row._source : {};
    const recordId = row.id ?? row.identifier ?? null;
    const key = JSON.stringify([catalog, src.repo ?? null, src.path ?? null, recordId ?? stripped(row)]);
    let id = this.keys.get(key);
    if (!id) {
      id = `r${(this.next++).toString(36)}`;
      this.keys.set(key, id);
    }
    return id;
  }

  /** Rows handed over that no `show` ever pointed at: numbers or rows on screen without a source. */
  unshown(): { _id: string; catalog: string; text: string }[] {
    const seen = new Set<string>();
    for (const s of this.shown.values()) for (const r of s.rows) seen.add(r);
    return [...this.rows].filter(([id]) => !seen.has(id)).map(([id, h]) => ({ _id: id, catalog: h.catalog.id, text: rowText(h.row) }));
  }

  /** Rows a `show` pointed at whose `_source` Govbot can't read: shown, but with no record to go to. */
  unsourced(): { _id: string; catalog: string; text: string }[] {
    const ids = new Set<string>();
    for (const s of this.shown.values()) for (const r of s.rows) ids.add(r);
    return [...ids].flatMap((id) => {
      const h = this.rows.get(id);
      return h && !citationOf(h.row) ? [{ _id: id, catalog: h.catalog.id, text: rowText(h.row) }] : [];
    });
  }
}

function stripped(row: Record<string, unknown>): string {
  const { _id: _a, _source: _b, ...rest } = row;
  return JSON.stringify(rest);
}

/** A row in a sentence, from the host's copy: its title or name, else its identifier. A roll call
 *  also names its motion and date, so a list of them reads "HB1: Rent  ·  Third Reading  ·  2026-05-28". */
export function rowText(row: Record<string, unknown>): string {
  const pick = (...keys: string[]) => {
    for (const k of keys) if (typeof row[k] === "string" && (row[k] as string).trim()) return (row[k] as string).trim();
    return null;
  };
  const id = pick("identifier", "bill_identifier", "bill_id", "id");
  const what = pick("title", "bill_title", "name", "description", "motion");
  const base = id && what ? `${id}: ${what}` : (what ?? id);
  // Only a roll call has a motion_text: its motion and date say which vote this is.
  const motion = pick("motion_text");
  const when = motion ? pick("start_date", "date") : null;
  const text = [base ?? (motion ? "Roll call" : "A record"), motion, when].filter((x) => x).join(" · ");
  return text.length > 300 ? `${text.slice(0, 299)}…` : text;
}

function citationOf(row: Record<string, unknown>): Citation | undefined {
  const s = row._source;
  if (!isPlain(s) || typeof s.repo !== "string" || typeof s.path !== "string") return undefined;
  return {
    repo: s.repo,
    path: s.path,
    ...(typeof s.commit === "string" ? { commit: s.commit } : {}),
    ...(typeof s.source_url === "string" ? { source_url: s.source_url } : {}),
  };
}

/** The Sources drawer's sections for what a dashboard showed, built only from the host's own
 *  copies of the rows. The label is the dashboard's words, and the drawer says so. */
export function sectionsFor(ledger: Ledger, refs: Iterable<string>): SourceSection[] {
  const out: SourceSection[] = [];
  for (const ref of refs) {
    const s = ledger.shown.get(ref);
    if (!s) continue;
    const held = s.rows.map((id) => ledger.rows.get(id)).filter((h): h is Held => !!h);
    const stamps = new Map(held.map((h) => [h.catalog.id, h.catalog]));
    const evidence: Evidence[] = held.map((h) => ({ text: rowText(h.row), citation: citationOf(h.row) }));
    out.push({
      id: `show:${ref}`,
      heading: s.label,
      evidence,
      notes: [
        "The heading is the dashboard's own words. The list is what Govbot handed it for this point, with each record's source.",
        ...[...stamps.values()].map(stampNote),
      ],
      empty: "The dashboard pointed at no records for this.",
    });
  }
  return out;
}

/** One catalog's line in the drawer: which catalog, what its copy covers, and its dates. */
export function stampNote(c: CatalogStamp): string {
  const cover = [c.coverage.holds, c.coverage.part === "archive" ? "the archive, not this term" : null].filter(Boolean).join("; ");
  return [
    `From catalog ${c.id}${cover ? ` (${cover})` : ""}`,
    c.modified ? `, data dated ${c.modified}` : "",
    c.fetched_at ? `, fetched ${c.fetched_at}` : "",
    c.coverage.stale ? ", due for a refresh" : "",
    ".",
  ].join("");
}

const NO_COVERAGE: Coverage = { part: null, holds: null, stale: false };

/** The host for one dashboard. `handle` takes a message that already passed the frame and
 *  origin checks, and returns the reply to post back (null: not a bridge request, no answer). */
export function createBridge(deps: HostDeps, ledger = new Ledger()) {
  const declared = new Set(deps.manifest.catalogs.map((c) => c.id));
  const listens = new Set(deps.manifest.listens ?? []);
  let inFlight = 0;

  const hidden = (catalog: string) => !!deps.manifest.settings_withheld && LOCATION_CATALOGS.has(catalog);

  function settingsFor(): Settings {
    const s = deps.settings();
    const out: Settings = {};
    if (listens.has("location") && s.location) {
      // Districts only: whatever else the app knows about where the person lives stays here.
      out.location = { state: s.location.state, districts: s.location.districts.map((d) => ({ ocd: d.ocd, kind: d.kind, name: d.name })) };
    }
    if (listens.has("issues") && s.issues) out.issues = s.issues.map((i) => ({ slug: i.slug, label: i.label }));
    return out;
  }

  async function query(msg: Record<string, unknown>) {
    const catalog = msg.catalog;
    if (!shortText(catalog, LIMITS.id)) return fail("bad-request", "catalog is a catalog id");
    if (!declared.has(catalog)) return fail("not-declared", `${catalog} is not in this dashboard's catalogs`);
    const r = msg.request;
    if (!isPlain(r) || !shortText(r.type, 64)) return fail("bad-request", "request needs a type");
    const known = (await deps.catalogs()).find((c) => c.id === catalog);
    if (!known?.installed || hidden(catalog)) return fail("not-installed", `${catalog} is not installed`);
    if (!known.types.includes(r.type)) return fail("bad-type", `${catalog} has no ${r.type} records`);
    const request: QueryRequest = {
      type: r.type,
      filter: checkFilter(r.filter),
      sort: checkSort(r.sort),
      limit: Math.max(1, checkCount(r.limit, "limit", LIMITS.defaultLimit, LIMITS.maxLimit)),
      offset: checkCount(r.offset, "offset", 0, Number.MAX_SAFE_INTEGER),
    };
    // A `tag` filter (votes by issue) only for one of the person's own issues, as `settings` gives
    // them: anything else would let a dashboard guess at issues it was never sent, and with
    // settings withheld it gets none.
    if (request.filter && "tag" in request.filter) {
      const mine = new Set((settingsFor().issues ?? []).map((i) => i.slug));
      const tag = request.filter.tag;
      if (typeof tag !== "string" || !mine.has(tag)) return fail("bad-request", "filter.tag must be one of the issues settings gives");
    }
    if (inFlight >= LIMITS.inFlight) return fail("busy", "Too many queries at once");
    inFlight++;
    let res: QueryResult;
    try {
      res = await deps.query(catalog, request, (settingsFor().issues ?? []).map((i) => i.slug));
    } catch (e) {
      // The catalog layer's code is passed on, its words are not: they can hold a path, or the
      // person's issues (the CLI's error for a votes `tag` filter names them).
      const code = isPlain(e) && typeof e.code === "string" ? e.code : "";
      if (code === "not-declared") return fail(code, `${catalog} is not in this dashboard's catalogs`);
      if (code === "not-installed") return fail(code, `${catalog} is not installed`);
      if (code === "bad-type") return fail(code, `${catalog} has no ${r.type} records`);
      if (code === "bad-request") return fail(code, `${catalog} can't use that filter, sort or limit`);
      throw e;
    } finally {
      inFlight--;
    }
    const stamp: CatalogStamp = { id: catalog, modified: res.catalog?.modified ?? null, fetched_at: res.catalog?.fetched_at ?? null, coverage: known.coverage ?? NO_COVERAGE };
    // The catalog layer's `<catalog>/<type>/<key>` when it gives one, else one of our own.
    const ids = res.rows.map((row) => (typeof row._id === "string" && row._id.length > 0 && row._id.length <= 300 ? row._id : ledger.idFor(catalog, row)));
    // Only rows the ledger doesn't hold yet count toward the cap: reading the same rows again is free.
    const fresh = new Set(ids.filter((id) => !ledger.rows.has(id))).size;
    if (ledger.rows.size + fresh > LIMITS.ledgerRows) return fail("too-many-rows", `This page has read ${LIMITS.ledgerRows} records; reload it to start again`);
    const rows = res.rows.map((row, i) => {
      const _id = ids[i];
      // The ledger keeps its own copy; the dashboard gets a structured clone through postMessage.
      const held = { ...row, _id };
      ledger.rows.set(_id, { catalog: stamp, row: held });
      return held;
    });
    // Only these two fields, as the catalog layer gives them for a `person` filter.
    const person = isPlain(res.person) && typeof res.person.matched === "boolean" ? { query: typeof res.person.query === "string" ? res.person.query : null, matched: res.person.matched } : undefined;
    return person ? { rows, total: res.total, catalog: stamp, person } : { rows, total: res.total, catalog: stamp };
  }

  function show(msg: Record<string, unknown>) {
    if (!shortText(msg.ref, LIMITS.ref)) return fail("bad-request", `ref is 1 to ${LIMITS.ref} characters`);
    if (!shortText(msg.label, LIMITS.label)) return fail("bad-request", `label is 1 to ${LIMITS.label} characters`);
    const rows = msg.rows;
    if (!Array.isArray(rows) || rows.length > LIMITS.showRows || !rows.every((r) => typeof r === "string")) {
      return fail("bad-request", `rows is a list of up to ${LIMITS.showRows} _ids`);
    }
    const unknown = rows.find((r) => !ledger.rows.has(r));
    if (unknown !== undefined) return fail("unknown-row", `${unknown.slice(0, 64)} is not a row this dashboard was given`);
    if (!ledger.shown.has(msg.ref) && ledger.shown.size >= LIMITS.shows) return fail("too-many-shows", `This page has shown ${LIMITS.shows} points; reload it to start again`);
    ledger.shown.set(msg.ref, { ref: msg.ref, label: msg.label, rows: [...new Set(rows as string[])] });
    return {};
  }

  async function run(msg: Record<string, unknown>): Promise<unknown> {
    switch (msg.type) {
      case "hello": {
        if (msg.bridge !== 1) return fail("bad-bridge", "This Govbot speaks bridge 1");
        const all = await deps.catalogs();
        const catalogs = deps.manifest.catalogs.map(({ id }) => {
          const c = all.find((x) => x.id === id);
          if (hidden(id)) return { id, installed: false, updated: null, fetched_at: null, coverage: NO_COVERAGE };
          return { id, installed: !!c?.installed, updated: c?.updated ?? null, fetched_at: c?.fetched_at ?? null, coverage: c?.coverage ?? NO_COVERAGE };
        });
        return { dashboard: deps.manifest.id, catalogs, theme: deps.theme(), listens: [...listens].filter((l) => l === "location" || l === "issues") };
      }
      case "query":
        return query(msg);
      case "settings":
        return settingsFor();
      case "show":
        return show(msg);
      case "open-sources": {
        if (!shortText(msg.ref, LIMITS.ref)) return fail("bad-request", `ref is 1 to ${LIMITS.ref} characters`);
        if (!ledger.shown.has(msg.ref)) return fail("unknown-ref", "Nothing was shown with that ref");
        if (!deps.openSources(msg.ref)) return fail("not-now", "Sources open from a click in the dashboard");
        return {};
      }
      case "resize": {
        const h = msg.height;
        if (typeof h !== "number" || !Number.isFinite(h) || h < 0) return fail("bad-request", "height is a number of pixels");
        deps.resize(Math.min(Math.round(h), LIMITS.maxHeight));
        return {};
      }
    }
    return fail("bad-request", "unknown type");
  }

  return {
    ledger,
    /** The reply for one message from this dashboard's frame, or null to drop it. */
    async handle(data: unknown): Promise<Reply | null> {
      const id = requestId(data);
      if (id === null) return null;
      const msg = data as Record<string, unknown>;
      if (typeof msg.type !== "string" || !TYPES.has(msg.type)) {
        return { govbot: 1, id, ok: false, error: { code: "bad-request", message: "unknown type" } };
      }
      try {
        return { govbot: 1, id, ok: true, result: await run(msg) };
      } catch (e) {
        // Only our own errors go back word for word; anything else (a catalog layer failure)
        // is summed up, so no path or key in an internal message reaches the dashboard.
        if (e instanceof BridgeError) return { govbot: 1, id, ok: false, error: { code: e.code, message: e.message } };
        return { govbot: 1, id, ok: false, error: { code: "failed", message: "Govbot couldn't answer that" } };
      }
    },
    /** The `settings` event, or null when the dashboard listens to neither setting. */
    settingsEvent(): { govbot: 1; event: "settings"; data: Settings } | null {
      if (!listens.has("location") && !listens.has("issues")) return null;
      return { govbot: 1, event: "settings", data: settingsFor() };
    },
    themeEvent(): { govbot: 1; event: "theme"; data: Theme } {
      return { govbot: 1, event: "theme", data: deps.theme() };
    },
    /** "Check sources" on or off: govbot.js outlines every point it showed. */
    checkEvent(on: boolean): { govbot: 1; event: "check"; data: { on: boolean } } {
      return { govbot: 1, event: "check", data: { on } };
    },
  };
}

/** The frame's `event.origin`: a sandboxed frame without allow-same-origin is an opaque origin. */
export const FRAME_ORIGIN = "null";
