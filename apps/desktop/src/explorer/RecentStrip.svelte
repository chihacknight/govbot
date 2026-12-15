<script lang="ts">
  // "Recent": the newest movement across every downloaded state, in three short lists
  // (became law, passed a chamber, new bills). Read from the catalogs through the shared
  // catalogStore (the same read SearchAll uses, kept while the window is open), a moment
  // after the Explorer opens so the table comes first. Each bill opens the bill panel.
  import { untrack } from "svelte";
  import { loadRows, notIncluded } from "./catalogStore.ts";
  import { formatDay, localToday, thousands } from "./explorer.ts";
  import type { BillRef, Place, Row } from "./explorer.ts";
  import { KINDS, recent, type Recent } from "./recent.ts";

  // `quiet`: the all-states search is on screen and already says which states could not be read.
  type Props = { places: Place[]; folder: string; onopen: (b: BillRef, from: HTMLElement | null) => void; quiet?: boolean };
  let { places, folder, onopen, quiet = false }: Props = $props();

  const HIDE_KEY = "govbot-explorer-recent-hidden";
  const SHOWN = 3;
  const MORE = 25;
  const PAGE = 100;
  const RANGES = [7, 30, 90];
  const DAYS_KEY = "govbot-explorer-recent-days";

  let hidden = $state(localStorage.getItem(HIDE_KEY) === "1");
  const saved = Number(localStorage.getItem(DAYS_KEY));
  let days = $state(RANGES.includes(saved) ? saved : 7);
  let rows = $state.raw<Row[] | null>(null);
  let error = $state("");
  // How many of each list are showing: 3, then 25, then 100 more at a time until all of them are.
  let count = $state<Record<string, number>>({});
  // States that could not be read (the others are still listed).
  let skipped = $state("");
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
    skipped = "";
    try {
      const got = await loadRows(dir, list);
      if (mine !== call) return;
      rows = got.rows;
      skipped = notIncluded(got.failed);
    } catch (e) {
      if (mine === call) error = String(e);
    }
  }

  function toggle() {
    hidden = !hidden;
    localStorage.setItem(HIDE_KEY, hidden ? "1" : "0");
  }

  // The user's day, as in the table and the bill panel.
  const today = localToday();
  $effect(() => localStorage.setItem(DAYS_KEY, String(days)));
  const result = $derived<Recent | null>(rows ? recent(rows, today, days, Infinity) : null);
  const names = $derived(new Map(places.map((p) => [p.code, p.name])));
  // One line that stays in the page, so a change of window or data is announced.
  const status = $derived.by(() => {
    if (error) return "";
    if (!result) return "Reading recent activity…";
    const n = (k: string) => thousands(result.groups.find((g) => g.kind === k)?.total ?? 0);
    return `Last ${days} days: ${n("law")} became law, ${n("passed")} passed a chamber, ${n("new")} new bills.`;
  });
  const open = (r: Row, from: HTMLElement) => {
    const { state, session, bill, id, latest_action, latest_action_desc } = r;
    onopen({ state, session, bill, id, latest_action, latest_action_desc }, from);
  };
</script>

<section class="recent" aria-labelledby="recent-h">
  <div class="head">
    <h2 id="recent-h">
      <button class="toggle" onclick={toggle} aria-expanded={!hidden}>
        <span class="chev" aria-hidden="true">{hidden ? "▸" : "▾"}</span> Recent
      </button>
    </h2>
    {#if !hidden}
      <label class="range">
        <span class="sr">Time window</span>
        <select bind:value={days}>
          {#each RANGES as d (d)}<option value={d}>Last {d} days</option>{/each}
        </select>
      </label>
    {/if}
  </div>

  {#if !hidden}
    <p class="sr" role="status">{status}</p>
    {#if error}
      <p class="note error" role="alert">{error}</p>
    {:else}
      {#if skipped && !quiet}<p class="note error" role="alert">{skipped}</p>{/if}
      <!-- The height is held while reading, so the controls below don't jump when it arrives. -->
      <div class="body">
        {#if !result}
          <p class="note" aria-hidden="true">Reading recent activity…</p>
        {:else if result.total === 0}
          <p class="note">Nothing moved in the last {days} days in the states you downloaded. Try a longer time, or update your data.</p>
        {:else}
          <div class="cols">
            {#each result.groups as g (g.kind)}
              {@const meta = KINDS.find((k) => k.kind === g.kind)!}
              {@const n = Math.min(count[g.kind] ?? SHOWN, g.total)}
              <section class="col" aria-labelledby={`recent-${g.kind}`}>
                <h3 id={`recent-${g.kind}`}>{meta.title} <span class="n">({thousands(g.total)})</span></h3>
                {#if g.total === 0}
                  <p class="muted small">{meta.empty}</p>
                {:else}
                  <!-- Past the first few the list scrolls inside its column, so the page does not grow by hundreds of rows. -->
                  <!-- A scrolling region must take the keyboard to be reachable without a mouse. -->
                  <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
                  <div class:scroll={n > SHOWN} tabindex={n > SHOWN ? 0 : undefined} role={n > SHOWN ? "region" : undefined} aria-label={n > SHOWN ? `${meta.title}, ${thousands(n)} showing` : undefined}>
                  <ul>
                    {#each g.rows.slice(0, n) as r (`${r.state}/${r.session}/${r.bill}`)}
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
                  </div>
                  {#if n < g.total}
                    {@const next = Math.min(g.total, n < MORE ? MORE : n + PAGE)}
                    <button class="link more" onclick={() => (count[g.kind] = next)}>
                      Show {thousands(next - n)} more {meta.title.toLowerCase()}{n >= MORE ? ` (${thousands(g.total - n)} not showing)` : ""}
                    </button>
                  {/if}
                  {#if n > SHOWN}
                    <button class="link more" onclick={() => (count[g.kind] = SHOWN)}>Show fewer {meta.title.toLowerCase()}</button>
                  {/if}
                {/if}
              </section>
            {/each}
          </div>
          <p class="muted small rule">"Became law" and "Passed a chamber" are judged from each bill's latest action only, by its wording, which differs by state. A bill whose latest action says something else is not counted here. "New bills" go by the date a bill was introduced.</p>
        {/if}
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
  .toggle {
    font: inherit;
    font-weight: 600;
    background: none;
    border: 0;
    padding: 2px 4px;
    color: inherit;
    cursor: pointer;
  }
  /* Held for the whole life of the strip (reading, lists, or the empty note), so the controls
     below never move; only where the three lists sit side by side. */
  @media (min-width: 720px) {
    .body {
      min-height: 264px;
    }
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
    background-color: var(--app-inset);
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
  div.scroll {
    max-height: 26rem;
    overflow-y: auto;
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
