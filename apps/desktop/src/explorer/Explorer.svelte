<script lang="ts">
  // The Explorer: browse and search the bills downloaded into the chosen folder. Rows come
  // from the bundled CLI (`govbot query catalog`, via the explorer_catalog command); the
  // filters and matching are the website's Explore Legislation page's (src/explorer/explorer.ts).
  import { invoke } from "@tauri-apps/api/core";
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { tick, untrack } from "svelte";
  import BillPanel from "./BillPanel.svelte";
  import SearchAll from "./SearchAll.svelte";
  import PeopleView from "./PeopleView.svelte";
  import MapView from "./MapView.svelte";
  import TopicsView from "./TopicsView.svelte";
  import { topicSort } from "./topicSort.svelte.ts";
  import type { Jurisdiction } from "./map.ts";
  import { resetRosters } from "./rosterStore.ts";
  import RecentStrip from "./RecentStrip.svelte";
  import ExploreSources from "./ExploreSources.svelte";
  import ExportButton from "./ExportButton.svelte";
  import {
    index,
    filter,
    sort,
    exactFirst,
    parseQuery,
    nextSort,
    anyFilter,
    topicCoverage,
    notChecked,
    chamberLabel,
    formatDay,
    isWebUrl,
    thousands,
    localToday,
    RANGES,
    NO_FILTERS,
    DEFAULT_SORT,
    type BillRef,
    type Catalog,
    type Filters,
    type Indexed,
    type Sort,
    type SortKey,
  } from "./explorer";
  import type { Place } from "./explorer";

  type Props = {
    places: Place[];
    /** The page is still listing what's in the folder (a big download takes a while to size). */
    reading: boolean;
    folder: string;
    /** Open this jurisdiction (from a tile's Explore button); `n` makes a repeat click count. */
    request: { code: string; n: number } | null;
    /** Home's Data list; with a jurisdiction, filtered to it so its Download is in view. */
    goToData: (j?: Jurisdiction) => void;
    /** Everything Govbot can download, for the map's "not downloaded" states. */
    jurisdictions: Jurisdiction[];
  };
  let { places, reading, folder, request, goToData, jurisdictions }: Props = $props();

  const LAST_KEY = "govbot-explorer-last";
  const PAGE = 100;
  const ALL_COLUMNS: { key: SortKey | null; label: string }[] = [
    { key: "id", label: "Bill" },
    { key: "session", label: "Session" },
    { key: "title", label: "Title & latest action" },
    { key: null, label: "Topics" },
    { key: "latest_action", label: "Last action" },
  ];

  /** The picker's "All downloaded" choice: one search box over every jurisdiction. */
  const ALL = "*";
  /** Map (every state, shaded by its bills), List (the same as a table), Bills (the table and
   *  search), Topics (the bills by topic) or People (legislators from the roster, and their
   *  bills). The last one used is remembered. */
  const TABS = [
    ["map", "Map"],
    ["list", "List"],
    ["bills", "Bills"],
    ["topics", "Topics"],
    ["people", "People"],
  ] as const;
  type Tab = (typeof TABS)[number][0];
  const TAB_KEY = "govbot-explorer-tab";
  const savedTab = localStorage.getItem(TAB_KEY);
  let tab = $state<Tab>(TABS.some(([t]) => t === savedTab) ? (savedTab as Tab) : "map");
  $effect(() => localStorage.setItem(TAB_KEY, tab));
  /** A state chosen on the map: its bills. */
  function explore(c: string) {
    code = c;
    tab = "bills";
    void toHeading();
  }
  /** A place's bills on one topic (from the Topics tab). Applied once its catalog is read,
   *  since opening another place starts its filters fresh. */
  let wantTopic: string | null = null;
  function exploreTopic(c: string, topic: string) {
    wantTopic = topic;
    explore(c);
  }
  // After the Topics tab sorts bills by topic (`topicSort.round`), the catalogs read before
  // lack the new topics.
  $effect(() => {
    void topicSort.round;
    untrack(() => cache.clear());
  });
  // When the screen changes under the focused button (a state chosen on the map or on Home),
  // focus goes to the heading, so a screen reader says where it is and Tab carries on from
  // the top rather than from nowhere.
  let heading: HTMLElement | null = null;
  async function toHeading() {
    window.scrollTo(0, 0);
    await tick();
    heading?.focus();
  }
  let code = $state("");
  type Loaded = { code: string; catalog: Catalog; ix: Indexed };
  // Read lists, by folder + jurisdiction + stamp. Not reactive: only `loaded` is shown.
  const cache = new Map<string, Loaded>();
  let loaded = $state.raw<Loaded | null>(null);
  let loading = $state(false);
  let slow = $state(false);
  let error = $state("");
  let call = 0;

  let q = $state("");
  let filters = $state<Filters>({ ...NO_FILTERS });
  let sortBy = $state<Sort>(DEFAULT_SORT);
  let shown = $state(PAGE);
  // "Show more" focuses the first new row: the button sits below the rows it adds (and goes
  // when there are no more), so focus would otherwise stay past them or be lost.
  let tbody = $state<HTMLElement | null>(null);
  async function showMore() {
    const first = shown;
    shown += PAGE;
    await tick();
    tbody?.querySelectorAll<HTMLElement>(".bill-id")[first]?.focus();
  }
  // The bill open in the panel, and the row button that opened it (focus goes back there).
  let selected = $state<BillRef | null>(null);
  let opener: HTMLElement | null = null;
  function openBill(r: BillRef, from: HTMLElement | null) {
    opener = from;
    const { state, session, bill, id, latest_action, latest_action_desc } = r;
    selected = { state, session, bill, id, latest_action, latest_action_desc };
  }
  async function closeBill() {
    selected = null;
    await tick();
    opener?.focus();
  }
  // Rosters read for another folder, or before a download or update, are read again.
  // `.pre`: before the people list's own effect reads a roster, so a download that just
  // rewrote the file is read again rather than served from the old cache.
  $effect.pre(() => resetRosters(`${folder}|${places.map((p) => `${p.code}:${p.stamp}`).join(",")}`));

  $effect(() => {
    if (request) {
      code = request.code;
      tab = "bills";
      void toHeading();
    }
  });
  // Keep `code` on a downloaded jurisdiction: the last one looked at, else the first.
  $effect(() => {
    const ok = (c: string | null) => (c === ALL ? places.length > 1 : places.some((p) => p.code === c));
    if (ok(code)) return;
    const saved = localStorage.getItem(LAST_KEY);
    code = ok(saved) ? saved! : (places[0]?.code ?? "");
  });
  // The table's catalog, read only when Bills is showing: behind the map it would read a
  // big state's every row for nothing (the map's counts come from explorer_overview).
  $effect(() => {
    if (tab === "map" || tab === "list" || tab === "topics") return;
    const place = places.find((p) => p.code === code);
    const key = place ? `${folder}|${place.code}|${place.stamp}|${topicSort.round}` : "";
    untrack(() => load(place, key));
  });

  async function load(place: Place | undefined, key: string) {
    const mine = ++call;
    error = "";
    // A read still running for another jurisdiction no longer owns the spinner.
    loading = false;
    slow = false;
    if (code === ALL) localStorage.setItem(LAST_KEY, ALL);
    if (!place) {
      loaded = null;
      wantTopic = null;
      return;
    }
    localStorage.setItem(LAST_KEY, place.code);
    if (loaded?.code !== place.code) resetFilters();
    const hit = cache.get(key);
    if (hit) {
      loaded = hit;
      takeTopic();
      return;
    }
    loading = true;
    slow = false;
    const timer = setTimeout(() => {
      if (mine === call) slow = true;
    }, 1200);
    try {
      const catalog = JSON.parse(await invoke<string>("explorer_catalog", { codes: [place.code] })) as Catalog;
      const entry = { code: place.code, catalog, ix: index(catalog.bills) };
      cache.set(key, entry);
      if (mine === call) {
        loaded = entry;
        takeTopic();
      }
    } catch (e) {
      if (mine === call) {
        loaded = null;
        wantTopic = null;
        error = String(e);
      }
    } finally {
      clearTimeout(timer);
      if (mine === call) loading = false;
    }
  }

  function takeTopic() {
    if (!wantTopic) return;
    filters.topics = [wantTopic];
    wantTopic = null;
  }

  function resetFilters() {
    q = "";
    filters = { ...NO_FILTERS };
    sortBy = DEFAULT_SORT;
  }

  // Typing filters after a short pause, so a big state isn't re-filtered on every key.
  $effect(() => {
    const value = q;
    const t = setTimeout(() => (filters.q = value), 120);
    return () => clearTimeout(t);
  });

  const today = localToday();
  const place = $derived(places.find((p) => p.code === code));
  const juris = $derived(loaded?.catalog.jurisdictions[0]);
  const matched = $derived(loaded ? filter(loaded.ix, filters, today) : []);
  const ordered = $derived(
    loaded ? exactFirst(loaded.ix, sort(loaded.ix.rows, matched, sortBy), parseQuery(filters.q)) : [],
  );
  const visible = $derived(loaded ? ordered.slice(0, shown).map((i) => loaded!.ix.rows[i]) : []);
  // Newest session first.
  const sessions = $derived([...(juris?.sessions ?? [])].reverse());
  const chambers = $derived(
    loaded ? [...new Set(loaded.catalog.bills.map((r) => r.chamber).filter((c): c is string => !!c))].sort() : [],
  );
  const topicNames = $derived((juris?.topics ?? []).map((t) => t.topic));
  // The Topics column only when `govbot tag` has scored this jurisdiction.
  const columns = $derived(ALL_COLUMNS.filter((c) => c.key || topicNames.length));
  const coverage = $derived(topicCoverage(juris?.topics ?? [], filters.topics, filters.session));
  // The bills the note counts as "not checked", listed on request (never for tag files that did not record what was checked).
  let showUnchecked = $state(false);
  const unchecked = $derived(loaded && coverage && !coverage.unknown ? notChecked(loaded.ix.rows, filters.topics, filters.session) : []);
  $effect(() => {
    void filters.topics;
    showUnchecked = false;
  });

  // A new filter or sort starts again at the top.
  $effect(() => {
    void matched;
    void sortBy;
    untrack(() => (shown = PAGE));
  });

  function toggleTopic(topic: string, on: boolean) {
    filters.topics = on ? [...filters.topics, topic] : filters.topics.filter((t) => t !== topic);
  }

  function ariaSort(key: SortKey | null): "ascending" | "descending" | "none" | undefined {
    if (!key) return undefined;
    if (sortBy.key !== key) return "none";
    return sortBy.dir === 1 ? "ascending" : "descending";
  }
</script>

<!-- While a bill is open, the page behind the panel can't take focus or clicks. -->
<div class="explorer" inert={selected !== null}>
  <div class="intro">
    <div class="title-row">
      <!-- Names the state, so focus landing here after one is chosen says which. -->
      <h1 bind:this={heading} tabindex="-1">
        {tab === "people" ? "Explore people" : tab === "topics" ? "Explore topics" : tab === "bills" && place ? `Explore bills: ${place.name}` : "Explore bills"}
      </h1>
      {#if places.length}
        <div class="tabs" role="group" aria-label="What to explore">
          {#each TABS as [t, label] (t)}
            <button aria-pressed={tab === t} onclick={() => (tab = t)}>{label}</button>
          {/each}
        </div>
      {/if}
    </div>
    <p class="lede">
      {tab === "map"
        ? "Every state, shaded by how many bills you downloaded for it. Click one to see its bills. Read from this computer."
        : tab === "list"
        ? "Every place Govbot has, with how many bills you downloaded for each. Read from this computer."
        : tab === "topics"
        ? "Your downloaded bills by topic. Choose a place under a topic to see those bills. Read from this computer."
        : tab === "people"
        ? "Legislators in the places you downloaded, with their party, district and bills. Read from this computer; each roster is downloaded once."
        : "Search and browse the legislation in your folder. Everything here is read from this computer."}
    </p>
  </div>

  {#if !places.length && reading}
    <section class="pane waiting" aria-busy="true">
      <span class="spin" aria-hidden="true"></span>
      <p role="status">Reading what's in the folder…</p>
    </section>
  {:else if !places.length}
    <section class="pane empty">
      <h2>Download a state to explore its bills</h2>
      <p>
        The Explorer searches the states you download: every bill, its sponsors, votes and status,
        read from this computer. Nothing is downloaded in this folder yet.
      </p>
      <button class="primary" onclick={() => goToData()}>Download a state</button>
    </section>
  {:else if tab === "map" || tab === "list"}
    <section class="pane" aria-label={tab === "map" ? "Map" : "List"}>
      <MapView {places} {jurisdictions} {folder} view={tab} onexplore={explore} ondownload={goToData} />
    </section>
  {:else if tab === "topics"}
    <section class="pane" aria-label="Topics">
      <TopicsView {places} {folder} onopen={exploreTopic} />
    </section>
  {:else if tab === "people"}
    <section class="pane" aria-label="People">
      <PeopleView {places} onopen={openBill} />
    </section>
  {:else}
    <RecentStrip {places} {folder} onopen={openBill} quiet={code === ALL} />
    <section class="pane controls" aria-label="Find bills">
      <div class="row">
        <label class="field place">
          <span>Jurisdiction</span>
          <select bind:value={code}>
            {#if places.length > 1}<option value={ALL}>All downloaded ({places.length})</option>{/if}
            {#each places as p (p.code)}
              <option value={p.code}>{p.name}</option>
            {/each}
          </select>
        </label>
        {#if code !== ALL}
          <label class="field grow">
            <span>Search</span>
            <input type="search" bind:value={q} placeholder="Bill number, title or sponsor" disabled={!loaded} />
          </label>
        {/if}
      </div>
      {#if code !== ALL}
        <div class="row">
          <label class="field">
            <span>Session</span>
            <select bind:value={filters.session} disabled={!loaded}>
              <option value="">All sessions</option>
              {#each sessions as s (s)}<option value={s}>{s}</option>{/each}
            </select>
          </label>
          <label class="field">
            <span>Chamber</span>
            <select bind:value={filters.chamber} disabled={!loaded}>
              <option value="">All chambers</option>
              {#each chambers as c (c)}<option value={c}>{chamberLabel(c)}</option>{/each}
            </select>
          </label>
          <label class="field">
            <span>Last action</span>
            <select bind:value={filters.range} disabled={!loaded}>
              {#each RANGES as r (r.value)}<option value={r.value}>{r.label}</option>{/each}
            </select>
          </label>
          {#if filters.range === "custom"}
            <label class="field">
              <span>From</span>
              <input type="date" bind:value={filters.from} />
            </label>
            <label class="field">
              <span>To</span>
              <input type="date" bind:value={filters.to} />
            </label>
          {/if}
          {#if topicNames.length}
            <details class="topics">
              <summary>Topics{filters.topics.length ? ` (${filters.topics.length})` : ""}</summary>
              <fieldset>
                <legend class="sr">Show bills on any of these topics</legend>
                {#each topicNames as t (t)}
                  <label class="check">
                    <input
                      type="checkbox"
                      checked={filters.topics.includes(t)}
                      onchange={(e) => toggleTopic(t, (e.currentTarget as HTMLInputElement).checked)}
                    />
                    {t}
                  </label>
                {/each}
              </fieldset>
            </details>
          {/if}
        </div>
        <div class="row status">
          <p class="count" role="status">
            {#if loading}
              Reading {place?.name ?? ""}'s bills…
            {:else if loaded}
              {thousands(matched.length)}{anyFilter(filters) ? ` of ${thousands(loaded.catalog.total)}` : ""}
              {loaded.catalog.total === 1 ? "bill" : "bills"}
            {/if}
          </p>
          <ExploreSources places={code === ALL ? places : place ? [place] : []} {folder} what="counts" title={code === ALL ? "the bill counts" : `${place?.name ?? ""}'s bill count`} />
          {#if loaded && (anyFilter(filters) || q)}
            <button class="link" onclick={resetFilters}>Clear filters</button>
          {/if}
          {#if loaded}
            <ExportButton rows={() => ordered.map((i) => loaded!.ix.rows[i])} count={ordered.length} name={[place?.code ?? "", filters.q]} />
          {/if}
        </div>
        {#if coverage}
          <p class="note">
            {#if coverage.unknown}
              These topics were tagged before Govbot recorded which bills it checked, so bills without a topic here may never have been checked.
            {:else}
              Only {thousands(coverage.checked)} of {thousands(coverage.bills)} bills were checked for
              {filters.topics.length === 1 ? "this topic" : "these topics"}. The rest are unknown, not "no".
            {/if}
          </p>
          {#if !coverage.unknown && unchecked.length}
            <button class="link" aria-expanded={showUnchecked} onclick={() => (showUnchecked = !showUnchecked)}>
              {showUnchecked ? "Hide" : "Show"} the {thousands(unchecked.length)} not checked
            </button>
          {/if}
          {#if showUnchecked && !coverage.unknown && unchecked.length}
            <ul class="unchecked">
              {#each unchecked.slice(0, 100) as r (`${r.session}/${r.bill}`)}
                <li>
                  <button class="bill-id" aria-label={`Open ${r.id}, ${r.session}`} onclick={(e) => openBill({ state: r.state, session: r.session, bill: r.bill, id: r.id, latest_action: r.latest_action, latest_action_desc: r.latest_action_desc }, e.currentTarget)}>{r.id}</button>
                  <span>{r.title}</span>
                </li>
              {/each}
            </ul>
            {#if unchecked.length > 100}<p class="muted small">The first 100 of {thousands(unchecked.length)}.</p>{/if}
          {/if}
        {/if}
      {/if}
    </section>

    {#if code === ALL}
      <section class="pane all" aria-label="Search every downloaded jurisdiction">
        <SearchAll {places} {folder} onopen={openBill} />
      </section>
    {:else if error}
      <p class="note error" role="alert">
        Couldn't read {place?.name ?? "this jurisdiction"}'s bills: {error}
      </p>
    {:else if loading}
      <section class="pane waiting" aria-busy="true">
        <span class="spin" aria-hidden="true"></span>
        <p>
          Reading {place?.name ?? ""}'s bills…
          {#if slow}<br /><span class="small">The first time for a state, Govbot builds an index of its bills. That takes a few seconds; after that it opens at once.</span>{/if}
        </p>
      </section>
    {:else if loaded}
      {#if !loaded.catalog.total}
        <section class="pane empty">
          <p>No bills in this download yet. A session that hasn't started has none.</p>
        </section>
      {:else if !matched.length}
        <section class="pane empty">
          <p>No bills match.</p>
          <button class="ghost sm" onclick={resetFilters}>Clear filters</button>
        </section>
      {:else}
        <section class="pane table-pane" aria-label="Bills">
          <div class="scroll">
            <table>
              <caption class="sr">
                {place?.name ?? ""} bills, sorted by {ALL_COLUMNS.find((c) => c.key === sortBy.key)?.label ?? ""},
                {sortBy.key === "latest_action" ? (sortBy.dir === -1 ? "newest first" : "oldest first") : sortBy.dir === 1 ? "A to Z" : "Z to A"}.
                Showing {thousands(Math.min(shown, ordered.length))} of {thousands(ordered.length)}.
              </caption>
              <thead>
                <tr>
                  {#each columns as col (col.label)}
                    <th scope="col" class="col-{col.key ?? 'topics'}" aria-sort={ariaSort(col.key)}>
                      {#if col.key}
                        {@const key = col.key}
                        <button class="sort" onclick={() => (sortBy = nextSort(sortBy, key))}>
                          {col.label}
                          <span class="arrow" class:on={sortBy.key === key} aria-hidden="true">
                            {sortBy.key === key ? (sortBy.dir === 1 ? "▲" : "▼") : "⇅"}
                          </span>
                        </button>
                      {:else}
                        {col.label}
                      {/if}
                    </th>
                  {/each}
                </tr>
              </thead>
              <tbody bind:this={tbody}>
                {#each visible as r (`${r.session}/${r.bill}`)}
                  <tr>
                    <td class="col-id">
                      <button
                        class="bill-id"
                        aria-label={`Open ${r.id}, ${r.session}`}
                        onclick={(e) => openBill(r, e.currentTarget)}>{r.id}</button
                      >
                      {#if isWebUrl(r.url)}
                        {@const url = r.url}
                        <button
                          class="link ext"
                          onclick={() => openUrl(url)}
                          aria-label={`Open ${r.id} on the legislature's website`}
                          title="Open on the legislature's website">↗</button
                        >
                      {/if}
                      {#if r.chamber}<span class="sub">{chamberLabel(r.chamber)}</span>{/if}
                    </td>
                    <td class="col-session">{r.session}</td>
                    <td class="col-title">
                      <span class="title">{r.title}</span>
                      {#if r.latest_action_desc}<span class="sub">{r.latest_action_desc}</span>{/if}
                    </td>
                    {#if topicNames.length}
                      <td class="col-topics">
                        {#each r.tags ?? [] as t (t)}<span class="chip">{t}</span>{/each}
                      </td>
                    {/if}
                    <td class="col-latest_action">{formatDay(r.latest_action)}</td>
                  </tr>
                {/each}
              </tbody>
            </table>
          </div>
          {#if ordered.length > shown}
            <div class="more">
              <button class="ghost sm" onclick={showMore}>
                Show {thousands(Math.min(PAGE, ordered.length - shown))} more
              </button>
              <span class="small">Showing {thousands(shown)} of {thousands(ordered.length)}</span>
            </div>
          {/if}
        </section>
      {/if}
    {/if}
  {/if}
</div>

{#if selected}
  {#key `${selected.state}/${selected.session}/${selected.bill}`}
    <BillPanel bill={selected} onclose={closeBill} />
  {/key}
{/if}

<style>
  .explorer {
    padding-bottom: 40px;
  }
  .intro {
    margin: 8px 0 18px;
  }
  .intro h1 {
    margin: 0 0 6px;
  }
  /* Focused only by script, to move the reading point; it isn't a control. */
  .intro h1:focus {
    outline: none;
  }
  .lede {
    margin: 0;
    color: var(--gb-text-muted);
  }
  .title-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    flex-wrap: wrap;
  }
  .pane {
    background: var(--app-pane);
    border: 1px solid var(--app-pane-border);
    border-radius: var(--gb-radius-lg, 16px);
    box-shadow: var(--app-lift);
    padding: 18px 20px;
    margin: 0 0 16px;
  }
  .empty h2 {
    margin: 0 0 6px;
  }
  .empty p {
    margin: 0 0 14px;
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    gap: 12px 16px;
    align-items: flex-end;
  }
  .row + .row {
    margin-top: 12px;
  }
  .field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 13px;
    font-weight: 600;
    color: var(--gb-text-muted);
  }
  .field.grow {
    flex: 1 1 260px;
  }
  .field.place {
    flex: 0 1 220px;
  }
  .field select,
  .field input,
  .topics summary {
    font: inherit;
    font-size: 15px;
    font-weight: 400;
    color: var(--gb-text);
    background-color: var(--app-inset);
    border: 1px solid var(--gb-border-strong);
    border-radius: var(--gb-radius);
    padding: 0 10px;
    height: 42px;
    box-sizing: border-box;
  }
  .topics {
    position: relative;
  }
  .topics summary {
    cursor: pointer;
    list-style: none;
    display: flex;
    align-items: center;
  }
  .topics fieldset {
    position: absolute;
    z-index: 2;
    margin: 6px 0 0;
    min-width: 220px;
    padding: 10px 12px;
    border: 1px solid var(--app-glass-border);
    border-radius: var(--gb-radius);
    background: var(--app-glass);
    backdrop-filter: var(--app-glass-blur);
    -webkit-backdrop-filter: var(--app-glass-blur);
    box-shadow: var(--app-lift-hover);
  }
  .check {
    display: flex;
    gap: 8px;
    align-items: center;
    padding: 4px 0;
  }
  .status {
    align-items: center;
  }
  .count {
    margin: 0;
    font-weight: 600;
  }
  .waiting {
    display: flex;
    gap: 14px;
    align-items: flex-start;
  }
  .waiting p {
    margin: 0;
  }
  .table-pane {
    padding: 0;
    overflow: hidden;
  }
  .scroll {
    overflow-x: auto;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 15px;
  }
  th {
    text-align: left;
    font-size: 13px;
    color: var(--gb-text-muted);
    border-bottom: 1px solid var(--gb-border-strong);
    padding: 10px 12px;
    white-space: nowrap;
  }
  th .sort {
    font: inherit;
    font-weight: 600;
    color: inherit;
    background: none;
    border: none;
    padding: 0;
    cursor: pointer;
  }
  .arrow {
    opacity: 0.5;
    font-size: 11px;
  }
  .arrow.on {
    opacity: 1;
    color: var(--gb-text);
  }
  td {
    padding: 10px 12px;
    vertical-align: top;
    border-bottom: 1px solid var(--gb-border);
  }
  tbody tr:last-child td {
    border-bottom: none;
  }
  .col-id {
    white-space: nowrap;
  }
  .bill-id {
    font: inherit;
    font-weight: 700;
    color: var(--gb-link);
    background: none;
    border: none;
    padding: 0;
    cursor: pointer;
    text-decoration: underline;
    text-underline-offset: 2px;
  }
  .ext {
    padding: 0 2px;
    text-decoration: none;
  }
  .sub {
    display: block;
    font-size: 13px;
    color: var(--gb-text-muted);
    margin-top: 2px;
  }
  .col-title {
    min-width: 260px;
  }
  .col-session,
  .col-latest_action {
    white-space: nowrap;
  }
  .chip {
    display: inline-block;
    font-size: 12px;
    padding: 2px 8px;
    margin: 0 4px 4px 0;
    border-radius: var(--gb-radius-pill);
    border: 1px solid var(--gb-border-strong);
    white-space: nowrap;
  }
  .more {
    display: flex;
    gap: 12px;
    align-items: center;
    padding: 12px;
    border-top: 1px solid var(--gb-border);
  }
  .note {
    margin: 12px 0 0;
  }
  .unchecked {
    list-style: none;
    margin: 8px 0 0;
    padding: 0;
    display: grid;
    gap: 4px;
  }
  .unchecked li {
    display: flex;
    gap: 10px;
  }
</style>
