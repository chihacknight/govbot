<script lang="ts">
  // Search across every downloaded jurisdiction: one box, results grouped by state, the
  // site's search.html rule (every word must appear in the id, title, sponsors, topics or
  // state). It loads each catalog through the same explorer_catalog command as the table.
    import { untrack } from "svelte";
  import { loadRows, notIncluded } from "./catalogStore.ts";
  import { chamberLabel, formatDay, thousands } from "./explorer.ts";
  import type { BillRef, Place, Row } from "./explorer.ts";
  import ExportButton from "./ExportButton.svelte";
  import { flagFor } from "./flags.ts";
  import { indexAll, searchAll, type Found, type Searchable } from "./search.ts";

  // `from` is the button that was used, so Esc in the bill panel can put focus back on it.
  type Props = { places: Place[]; folder: string; onopen: (b: BillRef, from: HTMLElement | null) => void };
  let { places, folder, onopen }: Props = $props();

  let q = $state("");
  let term = $state("");
  let ix = $state.raw<Searchable | null>(null);
  let loading = $state(false);
  let error = $state("");
  // States that failed to read; the others are still searched.
  let skipped = $state("");
  let slow = $state(false);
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
      const got = await loadRows(dir, list);
      if (mine === call) {
        ix = indexAll(list.filter((p) => got.byCode.has(p.code)).map((p) => ({ name: p.name, rows: got.byCode.get(p.code)! })));
        skipped = notIncluded(got.failed);
      }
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

  // States opened past the newest few: how many of their matches are showing (100 more a time).
  let more = $state<Record<string, number>>({});
  $effect(() => {
    void term;
    more = {};
  });
  const STEP = 100;
  // Every match, built only once a state is opened past the newest few.
  const everything = $derived(ix && term.trim() && Object.keys(more).length ? searchAll(ix, term, Infinity).rows : null);
  const rowsOf = (g: { code: string; rows: Row[] }): Row[] =>
    more[g.code] !== undefined && everything ? everything.filter((r) => r.state === g.code).slice(0, more[g.code]) : g.rows;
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
      return `Showing ${groups.reduce((n, g) => n + rowsOf(g).length, 0)} of ${thousands(found.total)} bills in ${states}, the newest of each. Open a state for more, or add a word to narrow it.`;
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
  {#if skipped}<p class="note error" role="alert">{skipped}</p>{/if}
  <p class="note" role="status">{status}</p>
  {#if !error && !(loading && !ix) && places.length && found}
    {#if found.total > 0 && ix}
      {@const all = ix}
      <!-- Every match, not just the newest 60 shown. -->
      <ExportButton rows={() => searchAll(all, term, Infinity).rows} count={found.total} name={["search", term]} />
    {/if}
    {#each groups as g (g.code)}
      <section aria-labelledby={`sa-${g.code}`}>
        <h2 id={`sa-${g.code}`}>
          {#if flagFor(g.code)}<img class="flag" src={flagFor(g.code)} alt="" />{/if}{names.get(g.code) ?? g.code.toUpperCase()} <span class="n">{thousands(found.byState[g.code] ?? 0)}<span class="sr"> {found.byState[g.code] === 1 ? "bill" : "bills"}</span></span></h2>
        <ul>
          {#each rowsOf(g) as r (`${r.session}/${r.bill}`)}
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
        {#if (found.byState[g.code] ?? 0) > rowsOf(g).length}
          {@const have = rowsOf(g).length}
          {@const left = (found.byState[g.code] ?? 0) - have}
          <button class="link more" onclick={() => (more[g.code] = have + STEP)}>
            Show {thousands(Math.min(STEP, left))} more in {names.get(g.code) ?? g.code.toUpperCase()} ({thousands(left)} not showing)
          </button>
        {/if}
      </section>
    {/each}
  {/if}
</div>

<style>
  .more {
    margin: 6px 0 0;
  }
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
    display: flex;
    align-items: center;
    gap: 8px;
  }
  /* The site's search results show the same flag (search.html .sc-flag). */
  .flag {
    width: 24px;
    height: 16px;
    object-fit: cover;
    border-radius: 2px;
    border: 1px solid var(--gb-border);
    flex: none;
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
