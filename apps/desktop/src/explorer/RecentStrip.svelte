<script lang="ts">
  // "Recent": the newest movement across every downloaded state, in three short lists
  // (became law, passed a chamber, new bills). Read from the same cached catalogs the table
  // uses (the explorer_catalog command, one call for all states), a moment after the
  // Explorer opens so the table comes first. Each bill opens the bill panel.
  import { invoke } from "@tauri-apps/api/core";
  import { untrack } from "svelte";
  import { formatDay, thousands } from "./explorer.ts";
  import type { BillRef, Catalog, Place, Row } from "./explorer.ts";
  import { KINDS, recent, type Recent } from "./recent.ts";

  type Props = { places: Place[]; folder: string; onopen: (b: BillRef, from: HTMLElement | null) => void };
  let { places, folder, onopen }: Props = $props();

  const HIDE_KEY = "govbot-explorer-recent-hidden";
  const SHOWN = 5;
  const MORE = 25;
  const RANGES = [7, 30, 90];

  let hidden = $state(localStorage.getItem(HIDE_KEY) === "1");
  let days = $state(7);
  let rows = $state.raw<Row[] | null>(null);
  let error = $state("");
  let expanded = $state<Record<string, boolean>>({});
  // Read lists, by folder + jurisdiction + stamp, so a download reads only what changed.
  const cache = new Map<string, Row[]>();
  let call = 0;

  $effect(() => {
    const list = places.map((p) => ({ ...p }));
    const dir = folder;
    const off = hidden;
    if (off) return;
    const t = setTimeout(() => untrack(() => load(list, dir)), 300);
    return () => clearTimeout(t);
  });

  async function load(list: Place[], dir: string) {
    const mine = ++call;
    error = "";
    try {
      const key = (p: Place) => `${dir}|${p.code}|${p.stamp}`;
      const missing = list.filter((p) => !cache.has(key(p)));
      if (missing.length) {
        const all = JSON.parse(await invoke<string>("explorer_catalog", { codes: missing.map((p) => p.code) })) as Catalog;
        for (const p of missing) cache.set(key(p), all.bills.filter((r) => r.state === p.code));
      }
      if (mine === call) rows = list.flatMap((p) => cache.get(key(p)) ?? []);
    } catch (e) {
      if (mine === call) error = String(e);
    }
  }

  function toggle() {
    hidden = !hidden;
    localStorage.setItem(HIDE_KEY, hidden ? "1" : "0");
  }

  // UTC, like the dates in the data.
  const today = new Date().toISOString().slice(0, 10);
  const result = $derived<Recent | null>(rows ? recent(rows, today, days, MORE) : null);
  const names = $derived(new Map(places.map((p) => [p.code, p.name])));
  const open = (r: Row, from: HTMLElement) => {
    const { state, session, bill, id, latest_action, latest_action_desc } = r;
    onopen({ state, session, bill, id, latest_action, latest_action_desc }, from);
  };
</script>

<section class="recent" aria-labelledby="recent-h">
  <div class="head">
    <h2 id="recent-h">Recent</h2>
    {#if !hidden}
      <label class="range">
        <span class="sr">Time window</span>
        <select bind:value={days}>
          {#each RANGES as d (d)}<option value={d}>Last {d} days</option>{/each}
        </select>
      </label>
    {/if}
    <button class="ghost sm" onclick={toggle} aria-expanded={!hidden}>{hidden ? "Show" : "Hide"}</button>
  </div>

  {#if !hidden}
    {#if error}
      <p class="note error" role="alert">{error}</p>
    {:else if !result}
      <p class="note" role="status">Reading recent activity…</p>
    {:else if result.total === 0}
      <p class="note" role="status">Nothing moved in the last {days} days in the states you downloaded. Try a longer time, or update your data.</p>
    {:else}
      <div class="cols">
        {#each result.groups as g (g.kind)}
          {@const meta = KINDS.find((k) => k.kind === g.kind)!}
          {@const open_ = expanded[g.kind]}
          <section class="col" aria-labelledby={`recent-${g.kind}`}>
            <h3 id={`recent-${g.kind}`}>{meta.title} <span class="n">{thousands(g.total)}</span></h3>
            {#if g.total === 0}
              <p class="muted small">{meta.empty}</p>
            {:else}
              <ul>
                {#each g.rows.slice(0, open_ ? MORE : SHOWN) as r (`${r.state}/${r.session}/${r.bill}`)}
                  <li>
                    <button
                      class="bill-id"
                      aria-label={`Open ${r.id}, ${names.get(r.state) ?? r.state}, ${r.session}`}
                      onclick={(e) => open(r, e.currentTarget)}>{r.id}</button
                    >
                    <span class="what">
                      <span class="title">{r.title}</span>
                      <span class="sub">{r.state.toUpperCase()} · {formatDay(g.kind === "new" ? r.introduced : r.latest_action)}</span>
                    </span>
                  </li>
                {/each}
              </ul>
              {#if g.total > SHOWN}
                <button class="link more" onclick={() => (expanded[g.kind] = !open_)} aria-expanded={!!open_}>
                  {open_ ? "Show fewer" : `Show ${Math.min(g.total, MORE) - SHOWN} more`}
                </button>
              {/if}
            {/if}
          </section>
        {/each}
      </div>
    {/if}
  {/if}
</section>

<style>
  .recent {
    padding: 14px 18px 16px;
    margin-bottom: 14px;
    border-radius: var(--gb-radius, 12px);
    background: var(--app-pane);
    box-shadow: var(--app-lift, none);
  }
  .head {
    display: flex;
    align-items: center;
    gap: 12px;
  }
  h2 {
    margin: 0;
    font-size: 16px;
    margin-right: auto;
  }
  h3 {
    margin: 0 0 6px;
    font-size: 13px;
  }
  .n {
    font-weight: 400;
    margin-left: 4px;
    color: var(--gb-text-muted, var(--gb-text));
  }
  .range select {
    font: inherit;
    font-size: 13px;
    padding: 4px 10px;
    border-radius: var(--gb-radius-pill);
    border: 1px solid var(--gb-border-strong);
    background: var(--app-inset);
    color: var(--gb-text);
  }
  .cols {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(230px, 1fr));
    gap: 18px;
    margin-top: 12px;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  li {
    display: flex;
    gap: 10px;
    padding: 6px 0;
    border-top: 1px solid var(--gb-border);
  }
  .bill-id {
    flex: none;
    min-width: 64px;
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
    gap: 1px;
    min-width: 0;
  }
  .title {
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
    font-size: 13.5px;
  }
  .sub,
  .small {
    font-size: 12.5px;
    color: var(--gb-text-muted, var(--gb-text));
  }
  .note {
    margin: 10px 0 0;
  }
  .error {
    color: var(--gb-red);
  }
  .more {
    margin-top: 4px;
    font-size: 12.5px;
  }
  :where(button, select):focus-visible {
    outline: 2px solid var(--gb-primary);
    outline-offset: 2px;
  }
</style>
