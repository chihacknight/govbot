<script lang="ts">
  // The people list: who holds each seat in a downloaded state (from the roster on disk),
  // with party, seat and the bills each person sponsors in the downloaded data. A bill
  // opens in the bill panel (`onopen`). The roster is downloaded with the state's data; if
  // that didn't happen (offline at the time) the list says so and offers to try again.
  import Credit from "../credits/Credit.svelte";
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { invoke } from "@tauri-apps/api/core";
  import { tick, untrack } from "svelte";
  import { chamberLabel, formatDay, thousands } from "./explorer.ts";
  import type { BillRef, Catalog, Place, Row } from "./explorer.ts";
  import {
    filterPeople,
    parties,
    partyShort,
    personSource,
    rosterCode,
    seatLabel,
    sponsoredBills,
    NO_PEOPLE_FILTERS,
    type Person,
    type PeopleFilters,
  } from "./people.ts";
  import { loadRoster, downloadRoster, type Loaded, type RosterState } from "./rosterStore.ts";

  // `from` is the button that was used, so Esc in the bill panel can put focus back on it.
  type Props = { places: Place[]; onopen: (b: BillRef, from: HTMLElement | null) => void };
  let { places, onopen }: Props = $props();

  // Jurisdictions with a roster file: states by their code, Congress (`usa`) by `us`.
  const eligible = $derived(places.filter((p) => rosterCode(p.code)));
  let code = $state("");
  let rosterState = $state.raw<RosterState | null>(null);
  let bills = $state.raw<Map<string, Row[]>>(new Map());
  let loading = $state(false);
  let busy = $state(false);
  let error = $state("");
  let filters = $state<PeopleFilters>({ ...NO_PEOPLE_FILTERS });
  let open = $state<string | null>(null);
  let shownBills = $state(15);
  // As in the Bills table: "Show more" focuses the first new bill.
  let billList = $state<HTMLElement | null>(null);
  async function showMoreBills() {
    const first = shownBills;
    shownBills += 25;
    await tick();
    billList?.querySelectorAll<HTMLElement>(".bill-id")[first]?.focus();
  }
  // Bill counts are still being read (the catalog), so a count of 0 isn't final yet.
  let billsLoading = $state(false);
  let searchBox = $state<HTMLInputElement | null>(null);
  let call = 0;
  const catalogs = new Map<string, Row[]>();

  $effect(() => {
    if (!eligible.some((p) => p.code === code)) code = eligible[0]?.code ?? "";
  });
  $effect(() => {
    const place = eligible.find((p) => p.code === code);
    const key = place ? `${place.code}|${place.stamp}` : "";
    untrack(() => load(place, key));
  });

  async function load(place: Place | undefined, key: string) {
    const mine = ++call;
    error = "";
    open = null;
    filters = { ...NO_PEOPLE_FILTERS };
    if (!place) {
      rosterState = null;
      return;
    }
    loading = true;
    try {
      const state = await loadRoster(rosterCode(place.code)!);
      if (mine !== call) return;
      rosterState = state;
      bills = new Map();
      if (state.kind === "ok") await loadBills(place, key, state.loaded, mine);
    } finally {
      if (mine === call) loading = false;
    }
  }

  async function loadBills(place: Place, key: string, roster: Loaded, mine: number) {
    billsLoading = true;
    try {
      let rows = catalogs.get(key);
      if (!rows) {
        const all = JSON.parse(await invoke<string>("explorer_catalog", { codes: [place.code] })) as Catalog;
        rows = all.bills;
        catalogs.set(key, rows);
      }
      if (mine === call) bills = sponsoredBills(rows, roster.index);
    } catch (e) {
      // The list still works without bill counts.
      if (mine === call) error = `Bills couldn't be read: ${String(e)}`;
    } finally {
      if (mine === call) billsLoading = false;
    }
  }

  // "Download the roster" / "Try again". The jurisdiction can't change meanwhile (the picker
  // is disabled while busy), and a result that arrives for an older pick is dropped anyway.
  async function retry() {
    const mine = ++call;
    const place = eligible.find((p) => p.code === code);
    if (!place) return;
    busy = true;
    error = "";
    try {
      const state = await downloadRoster(rosterCode(place.code)!);
      if (mine !== call) return;
      rosterState = state;
      bills = new Map();
      if (state.kind === "ok") {
        // The button that was pressed is gone now: put focus on the search box.
        await tick();
        searchBox?.focus();
        await loadBills(place, `${place.code}|${place.stamp}`, state.loaded, mine);
      }
    } catch (e) {
      if (mine !== call) return;
      error = `The roster couldn't be downloaded: ${String(e)}`;
      // The state's own file can be written even when the federal one failed: show it if so.
      const state = await loadRoster(rosterCode(place.code)!).catch(() => null);
      if (mine === call && state?.kind === "ok") {
        rosterState = state;
        await loadBills(place, `${place.code}|${place.stamp}`, state.loaded, mine);
      }
    } finally {
      busy = false;
    }
  }

  const people = $derived(rosterState?.kind === "ok" ? rosterState.loaded.roster.people : []);
  const shown = $derived(filterPeople(people, filters));
  const partyNames = $derived(parties(people));
  const chambers = $derived([...new Set(people.map((p) => p.chamber))].sort());
  const countFor = (p: Person) => bills.get(p.ocd_person)?.length ?? 0;
  const place = $derived(eligible.find((p) => p.code === code));
  const toggle = (p: Person) => {
    open = open === p.ocd_person ? null : p.ocd_person;
    shownBills = 15;
  };
  const openBill = (r: Row, from: HTMLElement) => {
    const { state, session, bill, id, latest_action, latest_action_desc } = r;
    onopen({ state, session, bill, id, latest_action, latest_action_desc }, from);
  };
</script>

<div class="people">
  {#if !eligible.length}
    <p class="note">Nothing downloaded in this folder yet.</p>
  {:else}
    <div class="bar">
      <label>
        <span class="lbl">Jurisdiction</span>
        <select bind:value={code} disabled={busy}>
          {#each eligible as p (p.code)}<option value={p.code}>{p.name}</option>{/each}
        </select>
      </label>
      {#if rosterState?.kind === "ok"}
        <label class="grow">
          <span class="lbl">Search</span>
          <input type="search" bind:value={filters.q} bind:this={searchBox} placeholder="Name or district" />
        </label>
        <label>
          <span class="lbl">Party</span>
          <select bind:value={filters.party}>
            <option value="">All parties</option>
            {#each partyNames as n (n)}<option value={n}>{n}</option>{/each}
          </select>
        </label>
        <label>
          <span class="lbl">Chamber</span>
          <select bind:value={filters.chamber}>
            <option value="">Both chambers</option>
            {#each chambers as c (c)}<option value={c}>{chamberLabel(c)}</option>{/each}
          </select>
        </label>
      {/if}
    </div>

    {#if loading}
      <p class="note" role="status">Reading {place?.name ?? ""}'s roster…</p>
    {:else if rosterState?.kind === "missing"}
      <div class="note">
        <p role="status">The roster for {place?.name} hasn't been downloaded. It lists who holds each seat; downloading it needs the internet once.</p>
        <button class="primary sm" onclick={retry} disabled={busy}>{busy ? "Downloading…" : "Download the roster"}</button>
        {#if error}<p class="error" role="alert">{error}</p>{/if}
      </div>
    {:else if rosterState?.kind === "error"}
      <div class="note">
        <p role="alert" class="error">{rosterState.message}</p>
        <button class="ghost sm" onclick={retry} disabled={busy}>{busy ? "Downloading…" : "Try again"}</button>
        {#if error}<p class="error" role="alert">{error}</p>{/if}
      </div>
    {:else if rosterState?.kind === "ok"}
      <p class="count" role="status">
        {thousands(shown.length)}{shown.length === people.length ? "" : ` of ${thousands(people.length)}`}
        {people.length === 1 ? "person" : "people"}
      </p>
      <div class="scroll">
      <table>
        <caption class="sr">Legislators of {place?.name}</caption>
        <thead>
          <tr><th scope="col">Name</th><th scope="col">Party</th><th scope="col">Seat</th><th scope="col" class="num">Bills</th><th scope="col">Source</th></tr>
        </thead>
        <tbody>
          {#each shown as p (p.ocd_person)}
            {@const mine = bills.get(p.ocd_person) ?? []}
            <tr>
              <th scope="row">
                {#if mine.length}
                  <button
                    class="name"
                    aria-expanded={open === p.ocd_person}
                    aria-controls={`bills-${p.ocd_person}`}
                    onclick={() => toggle(p)}>{p.name}</button
                  >
                {:else}
                  <span class="name plain">{p.name}</span>
                {/if}
              </th>
              <td>{p.party || "—"} {#if partyShort(p.party)}<span class="party" aria-hidden="true">{partyShort(p.party)}</span>{/if}</td>
              <td>{seatLabel(p)}</td>
              <td class="num">{#if billsLoading}<span aria-hidden="true">…</span><span class="sr">Counting</span>{:else}{#if countFor(p) === 0}<span title="No bill was matched to this name. A sponsor written differently in the bills is not counted.">0<span class="sr"> (none matched by name)</span></span>{:else}{thousands(countFor(p))}{/if}{/if}</td>
              <td>
                {#if personSource(p, code)}
                  {@const src = personSource(p, code)!}
                  <a href={src.url} target="_blank" rel="noopener noreferrer" aria-label={code === "usa" ? `${p.name} on Congress.gov (opens in your browser)` : `${src.label} legislators for ${place?.name ?? code.toUpperCase()} (opens in your browser)`} onclick={(e) => { e.preventDefault(); openUrl(src.url).catch(() => {}); }}>{src.label}</a>
                {/if}
              </td>
            </tr>
            {#if open === p.ocd_person}
              <tr class="bills" id={`bills-${p.ocd_person}`}>
                <td colspan="5">
                  <ul bind:this={billList}>
                    {#each mine.slice(0, shownBills) as r (`${r.session}/${r.bill}`)}
                      <li>
                        <button class="bill-id" aria-label={`Open ${r.id}, ${r.session}`} onclick={(e) => openBill(r, e.currentTarget)}>{r.id}</button>
                        <span class="title">{r.title}</span>
                        <span class="sub">{r.session}{r.latest_action ? ` · ${formatDay(r.latest_action)}` : ""}</span>
                      </li>
                    {/each}
                  </ul>
                  {#if mine.length > shownBills}
                    <button class="link" onclick={showMoreBills}>Show {thousands(Math.min(25, mine.length - shownBills))} more</button>
                  {/if}
                </td>
              </tr>
            {/if}
          {/each}
        </tbody>
      </table>
      </div>
      {#if error}<p class="note error" role="alert">{error}</p>{/if}
      <p class="small">
        Seat holders from the Open States roster (as of {rosterState.loaded.roster.generated_at.slice(0, 10)}). Bills are matched to people by sponsor name: a name
        shared by two legislators, or one whose first name or initial disagrees, is left unmatched, so counts can be low; a
        sponsor listed by surname alone in an earlier session can be counted for today's namesake. A 0 can mean no bill matched this name, not that they sponsored none. The roster file is roster/{rosterCode(code)}.json in your data folder.
      </p>
      <Credit kind="states" />
    {/if}
  {/if}
</div>

<style>
  .bar {
    display: flex;
    flex-wrap: wrap;
    gap: 12px;
    align-items: end;
  }
  .grow {
    flex: 1;
    min-width: 200px;
  }
  .lbl {
    display: block;
    font-size: 12.5px;
    font-weight: 600;
    margin-bottom: 4px;
  }
  /* Same controls as the table's filters (Explorer.svelte). */
  select,
  input[type="search"] {
    font: inherit;
    font-size: 15px;
    color: var(--gb-text);
    background-color: var(--app-inset);
    border: 1px solid var(--gb-border-strong);
    border-radius: var(--gb-radius);
    padding: 0 10px;
    height: 42px;
    box-sizing: border-box;
  }
  input[type="search"] {
    width: 100%;
  }
  .count,
  .small {
    margin: 12px 0 6px;
  }
  .small {
    font-size: 12.5px;
    opacity: 0.8;
  }
  .error {
    color: var(--gb-red);
  }
  table {
    width: 100%;
    border-collapse: collapse;
  }
  th,
  td {
    text-align: left;
    padding: 8px 10px;
    border-top: 1px solid var(--gb-border);
    vertical-align: top;
  }
  thead th {
    font-size: 12.5px;
  }
  tbody th {
    font-weight: 400;
  }
  .scroll {
    overflow-x: auto;
  }
  .num {
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  .name,
  .bill-id {
    font: inherit;
    font-weight: 600;
    background: none;
    border: 0;
    padding: 0;
    color: var(--gb-link, var(--gb-primary));
    text-decoration: underline;
    cursor: pointer;
    text-align: left;
  }
  .name.plain {
    color: inherit;
    text-decoration: none;
    cursor: default;
  }
  .party {
    display: inline-block;
    margin-left: 3px;
    padding: 0 5px;
    font-size: 11px;
    font-weight: 700;
    line-height: 16px;
    border-radius: var(--gb-radius-pill);
    border: 1px solid var(--gb-border-strong);
  }
  .bills ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .bills li {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 12px;
    padding: 4px 0;
  }
  .bills .bill-id {
    flex: none;
    min-width: 70px;
  }
  .sub {
    margin-left: auto;
    font-size: 12.5px;
    color: var(--gb-text-muted, var(--gb-text));
    white-space: nowrap;
  }
  .sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
  }
  :where(button, input, select):focus-visible {
    outline: 2px solid var(--gb-primary);
    outline-offset: 2px;
  }
</style>
