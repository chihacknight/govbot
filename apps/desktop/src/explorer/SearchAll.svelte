<script lang="ts">
  // Search across every downloaded jurisdiction: one box, results grouped by state, the
  // site's search.html rule (every word must appear in the id, title, sponsors, topics or
  // state). It loads each catalog through the same explorer_catalog command as the table.
  import { invoke } from "@tauri-apps/api/core";
  import { untrack } from "svelte";
  import { chamberLabel, formatDay, thousands } from "./explorer.ts";
  import type { BillRef, Catalog, Place, Row } from "./explorer.ts";
  import ExportButton from "./ExportButton.svelte";
  import { indexAll, searchAll, type Found, type Searchable } from "./search.ts";

  // `from` is the button that was used, so Esc in the bill panel can put focus back on it.
  type Props = { places: Place[]; folder: string; onopen: (b: BillRef, from: HTMLElement | null) => void };
  let { places, folder, onopen }: Props = $props();

  let q = $state("");
  let term = $state("");
  let ix = $state.raw<Searchable | null>(null);
  let loading = $state(false);
  let error = $state("");
  let slow = $state(false);
  // Catalogs already read, by folder + code + stamp, so a download elsewhere reads only what changed.
  const cache = new Map<string, Row[]>();
  let call = 0;

  $effect(() => {
    const list = places.map((p) => ({ ...p }));
    const dir = folder;
    untrack(() => load(list, dir));
  });

  async function load(list: Place[], dir: string) {
    const mine = ++call;
    error = "";
    loading = true;
    slow = false;
    const timer = setTimeout(() => mine === call && (slow = true), 1200);
    try {
      const catalogs: { name: string; rows: Row[] }[] = [];
      const missing = list.filter((p) => !cache.has(`${dir}|${p.code}|${p.stamp}`));
      // One call for everything not read yet: the CLI answers for several codes at once.
      if (missing.length) {
        const all = JSON.parse(await invoke<string>("explorer_catalog", { codes: missing.map((p) => p.code) })) as Catalog;
        for (const p of missing) cache.set(`${dir}|${p.code}|${p.stamp}`, all.bills.filter((r) => r.state === p.code));
      }
      for (const p of list) catalogs.push({ name: p.name, rows: cache.get(`${dir}|${p.code}|${p.stamp}`) ?? [] });
      if (mine === call) ix = indexAll(catalogs);
    } catch (e) {
      if (mine === call) error = String(e);
    } finally {
      clearTimeout(timer);
      if (mine === call) loading = false;
    }
  }

  // Search a moment after typing stops.
  $effect(() => {
    const v = q;
    const t = setTimeout(() => (term = v), 150);
    return () => clearTimeout(t);
  });

  const found = $derived<Found | null>(ix && term.trim() ? searchAll(ix, term) : null);
  const names = $derived(new Map(places.map((p) => [p.code, p.name])));
  // Results grouped by state, in the order of the (newest first) list.
  const groups = $derived.by(() => {
    const out: { code: string; rows: Row[] }[] = [];
    for (const r of found?.rows ?? []) {
      let g = out.find((x) => x.code === r.state);
      if (!g) out.push((g = { code: r.state, rows: [] }));
      g.rows.push(r);
    }
    return out;
  });
  const summaryLine = $derived.by(() => {
    if (!found) return "";
    const n = Object.keys(found.byState).length;
    const states = `${n} ${n === 1 ? "state" : "states"}`;
    if (found.total === 0) return `No bill matches “${term.trim()}”.`;
    if (found.total > found.rows.length)
      return `Showing ${found.rows.length} of ${thousands(found.total)} bills in ${states}, the newest of each. Add a word to narrow it.`;
    return `${thousands(found.total)} ${found.total === 1 ? "bill" : "bills"} in ${states}.`;
  });
  const open = (r: Row, from: HTMLElement) => {
    const { state, session, bill, id, latest_action, latest_action_desc } = r;
    onopen({ state, session, bill, id, latest_action, latest_action_desc }, from);
  };
  // One status line that stays in the page, so changes to its text are announced.
  const status = $derived.by(() => {
    if (error) return "";
    if (loading && !ix) return slow ? "Reading your downloads for the first time. This can take a few seconds." : "Reading your downloads…";
    if (!places.length) return "Nothing downloaded in this folder yet.";
    if (found) return summaryLine;
    return `Type to search ${places.length} downloaded ${places.length === 1 ? "place" : "places"}.`;
  });
</script>

<div class="search">
  <label class="box">
    <span class="sr">Search bills in every downloaded state</span>
    <input type="search" bind:value={q} placeholder="Search every downloaded state: a bill number, title, sponsor or topic" disabled={!ix && !error} />
  </label>

  {#if error}
    <p class="note error" role="alert">{error}</p>
  {/if}
  <p class="note" role="status">{status}</p>
  {#if !error && !(loading && !ix) && places.length && found}
    {#if found.total > 0 && ix}
      {@const all = ix}
      <!-- Every match, not just the newest 60 shown. -->
      <ExportButton rows={() => searchAll(all, term, Infinity).rows} count={found.total} name={["search", term]} />
    {/if}
    {#each groups as g (g.code)}
      <section aria-labelledby={`sa-${g.code}`}>
        <h2 id={`sa-${g.code}`}>{names.get(g.code) ?? g.code.toUpperCase()} <span class="n">{thousands(found.byState[g.code] ?? 0)}</span></h2>
        <ul>
          {#each g.rows as r (`${r.session}/${r.bill}`)}
            <li>
              <button class="bill-id" aria-label={`Open ${r.id}, ${names.get(r.state) ?? r.state}, ${r.session}`} onclick={(e) => open(r, e.currentTarget)}>{r.id}</button>
              <span class="what">
                <span class="title">{r.title}</span>
                <span class="sub">
                  {r.session}{r.chamber ? ` · ${chamberLabel(r.chamber)}` : ""}{r.latest_action ? ` · ${formatDay(r.latest_action)}` : ""}
                </span>
              </span>
            </li>
          {/each}
        </ul>
      </section>
    {/each}
  {/if}
</div>

<style>
  .search {
    padding-bottom: 40px;
  }
  .box input {
    width: 100%;
    box-sizing: border-box;
    font: inherit;
    padding: 10px 14px;
    border-radius: var(--gb-radius-pill);
    border: 1px solid var(--gb-border-strong);
    background: var(--app-inset);
    color: var(--gb-text);
  }
  .note {
    margin: 12px 0 0;
  }
  .error {
    color: var(--gb-red);
  }
  section {
    margin-top: 18px;
  }
  h2 {
    margin: 0 0 6px;
    font-size: 16px;
  }
  .n {
    font-size: 12px;
    font-weight: 400;
    color: var(--gb-text-muted, var(--gb-text));
    margin-left: 6px;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  li {
    display: flex;
    gap: 12px;
    padding: 8px 0;
    border-top: 1px solid var(--gb-border);
  }
  .bill-id {
    flex: none;
    min-width: 76px;
    text-align: left;
    font: inherit;
    font-weight: 600;
    background: none;
    border: 0;
    padding: 0;
    color: var(--gb-link, var(--gb-primary));
    text-decoration: underline;
    cursor: pointer;
  }
  .what {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .sub {
    font-size: 12.5px;
    color: var(--gb-text-muted, var(--gb-text));
  }
  :where(button, input):focus-visible {
    outline: 2px solid var(--gb-primary);
    outline-offset: 2px;
  }
</style>
