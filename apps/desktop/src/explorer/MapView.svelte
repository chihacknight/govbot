<script lang="ts" module>
  import type { Overview } from "./map.ts";
  // Overviews already read, by folder + every place's stamp, so switching tabs doesn't ask
  // the CLI again until a download changes something.
  const cache = new Map<string, Overview>();
</script>

<script lang="ts">
  // The Explorer's map: every state, coloured by how many bills you downloaded for it, with
  // Congress and the territories as chips beside it, and a list view of the same thing. The
  // rules are the website's old Explore Legislation map (src/explorer/map.ts); counts come
  // from the explorer_overview command (src-tauri/src/overview.rs). The Explorer's one
  // Recent list is RecentStrip, on the Bills tab.
  import { invoke } from "@tauri-apps/api/core";
  import { untrack } from "svelte";
  import { thousands } from "./explorer.ts";
  import type { Place } from "./explorer.ts";
  import { FILL, LEVEL_LABEL, levels, listOrder, offMap, stateLabel, type Jurisdiction, type Level } from "./map.ts";

  type Geo = { viewBox: string; states: { id: string; name: string; d: string }[] };
  type Props = {
    places: Place[];
    /** Everything Govbot can download (the Data list), so what isn't here can be offered. */
    jurisdictions: Jurisdiction[];
    folder: string;
    onexplore: (code: string) => void;
    ondownload: (j: Jurisdiction) => void;
  };
  let { places, jurisdictions, folder, onexplore, ondownload }: Props = $props();

  let view = $state<"map" | "list">("map");
  let geo = $state.raw<Geo | null>(null);
  let overview = $state.raw<Overview | null>(null);
  let error = $state("");
  // The outlines failing to load is its own error: a later count must not hide it.
  let geoError = $state("");
  let slow = $state(false);
  // The state under the pointer or keyboard focus, named under the map.
  let hover = $state<string | null>(null);
  // The state with keyboard focus: its ring is drawn again on top, so neighbours drawn
  // after it can't cover half of it.
  let focused = $state<string | null>(null);
  let call = 0;

  // The outlines are 140 KB: a chunk of their own, read the first time the map is shown.
  import("./us-states.json").then((m) => (geo = m.default as Geo)).catch((e) => (geoError = String(e)));

  $effect(() => {
    const key = `${folder}|${places.map((p) => `${p.code}:${p.stamp}`).join(",")}`;
    const codes = places.map((p) => p.code);
    untrack(() => load(key, codes));
  });

  async function load(key: string, codes: string[]) {
    const mine = ++call;
    error = "";
    const hit = cache.get(key);
    if (hit) {
      overview = hit;
      return;
    }
    overview = null;
    slow = false;
    const timer = setTimeout(() => mine === call && (slow = true), 1200);
    try {
      const o = await invoke<Overview>("explorer_overview", { codes });
      cache.set(key, o);
      if (mine === call) overview = o;
    } catch (e) {
      if (mine === call) error = String(e);
    } finally {
      clearTimeout(timer);
    }
  }

  const counts = $derived(new Map((overview?.states ?? []).map((s) => [s.code, s.bills])));
  // Downloaded but unreadable (one bad folder): shown as here, never offered for download.
  const unreadable = $derived(new Set((overview?.failed ?? []).map((f) => f.code)));
  const total = $derived([...counts.values()].reduce((a, b) => a + b, 0));
  // Names from the Data list; a downloaded place it doesn't know keeps its own.
  const all = $derived.by(() => {
    const out = new Map(jurisdictions.map((j) => [j.code, j]));
    for (const p of places) if (!out.has(p.code)) out.set(p.code, { code: p.code, name: p.name });
    return [...out.values()];
  });
  const mapCodes = $derived(new Set((geo?.states ?? []).map((s) => s.id.toLowerCase())));
  const chips = $derived(offMap(all, mapCodes));
  const level = $derived(levels([...mapCodes, ...all.map((j) => j.code)], counts));
  const named = $derived(new Map(all.map((j) => [j.code, j.name])));
  const nameOf = (code: string) => named.get(code) ?? geo?.states.find((s) => s.id.toLowerCase() === code)?.name ?? code.toUpperCase();
  const lv = (code: string): Level => (unreadable.has(code) ? 0 : (level.get(code) ?? -1));
  const here = (code: string) => counts.has(code) || unreadable.has(code);
  const label = (code: string, name = nameOf(code)) => stateLabel(name, counts.get(code), unreadable.has(code));
  const notShown = $derived(
    (overview?.failed ?? []).map((f) => `${nameOf(f.code)} (${f.error})`).join("; "),
  );
  const focusedPath = $derived(focused ? geo?.states.find((s) => s.id.toLowerCase() === focused)?.d : undefined);

  function choose(code: string) {
    if (here(code)) onexplore(code);
    else ondownload({ code, name: nameOf(code) });
  }
  function key(e: KeyboardEvent, code: string) {
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      choose(code);
    }
  }
  const hoverLine = $derived.by(() => {
    if (!hover) return "Choose a state to see its bills, or one that isn't here to download it.";
    if (unreadable.has(hover)) return `${nameOf(hover)}: downloaded, but its bills couldn't be read. Open it to see why.`;
    const n = counts.get(hover);
    return n === undefined
      ? `${nameOf(hover)}: not downloaded. Choose it to download.`
      : `${nameOf(hover)}: ${thousands(n)} ${n === 1 ? "bill" : "bills"}. Choose it to explore.`;
  });
</script>

<div class="head">
  <div class="tabs" role="group" aria-label="Show as">
    <button aria-pressed={view === "map"} onclick={() => (view = "map")}>Map</button>
    <button aria-pressed={view === "list"} onclick={() => (view = "list")}>List</button>
  </div>
  {#if overview}
    <p class="total"><b>{thousands(total)}</b> {total === 1 ? "bill" : "bills"} on this computer</p>
  {/if}
</div>

{#if error || geoError}
  <p class="error" role="alert">{geoError ? `Couldn't load the map: ${geoError}` : `Couldn't read what's downloaded: ${error}`}</p>
{:else if !overview || !geo}
  <div class="waiting" aria-busy="true">
    <span class="spin" aria-hidden="true"></span>
    <p role="status">
      Counting your bills…
      {#if slow}<br /><span class="small">The first time for a state, Govbot builds an index of its bills. That takes a few seconds.</span>{/if}
    </p>
  </div>
{:else}
  {#if notShown}<p class="error" role="alert">Couldn't read some downloads: {notShown}. The other states are shown.</p>{/if}
  {#if view === "map"}
  <div class="map">
    <svg viewBox={geo.viewBox} role="group" aria-label="Map of the states. Each state is a button; the list view has the same information.">
      <defs>
        <pattern id="map-hatch" width="8" height="8" patternUnits="userSpaceOnUse" patternTransform="rotate(45)">
          <rect width="8" height="8" fill="#161C28" />
          <line x1="2" y1="0" x2="2" y2="8" stroke="#5A6680" stroke-width="2.6" />
        </pattern>
      </defs>
      {#each geo.states as s (s.id)}
        {@const code = s.id.toLowerCase()}
        <!-- svelte-ignore a11y_no_noninteractive_element_to_interactive_role -->
        <path
          d={s.d}
          fill={FILL[lv(code)]}
          class="st"
          role="button"
          tabindex="0"
          aria-label={label(code, s.name)}
          onclick={() => choose(code)}
          onkeydown={(e) => key(e, code)}
          onpointerenter={() => (hover = code)}
          onpointerleave={() => (hover = null)}
          onfocus={() => (hover = focused = code)}
          onblur={() => (hover = focused = null)}
        ><title>{label(code, s.name)}</title></path>
      {/each}
      {#if focusedPath}
        <!-- The focus ring, last so nothing paints over it: a dark halo, then white. -->
        <path d={focusedPath} class="ring halo" aria-hidden="true" />
        <path d={focusedPath} class="ring" aria-hidden="true" />
      {/if}
    </svg>
  </div>
  <p class="hint" aria-hidden="true">{hoverLine}</p>
  {#if chips.length}
    <div class="chips">
      <span class="over">Congress and territories</span>
      {#each chips as j (j.code)}
        {@const l = lv(j.code)}
        {@const name = j.code === "usa" ? "Congress" : j.name}
        <button class="chip" class:here={l !== -1} aria-label={label(j.code, name)} onclick={() => choose(j.code)}>
          <span class="sw" class:hatch={l === -1} style:background={l === -1 ? undefined : FILL[l]} aria-hidden="true"></span>
          {name}{#if counts.has(j.code)}<span class="n">{thousands(counts.get(j.code) ?? 0)}</span>{/if}
        </button>
      {/each}
    </div>
  {/if}
  <div class="legend" aria-hidden="true">
    <span>Fewer bills</span>
    {#each [0, 1, 2, 3] as const as l (l)}<span class="sw" style:background={FILL[l]} title={LEVEL_LABEL[l]}></span>{/each}
    <span>More</span>
    <span class="sw hatch"></span><span>Not downloaded</span>
  </div>
  {:else}
  <div class="scroll">
    <table>
      <caption class="sr">Every jurisdiction, downloaded first, busiest first.</caption>
      <thead><tr><th scope="col">Jurisdiction</th><th scope="col" class="num">Bills</th><th scope="col"><span class="sr">Action</span></th></tr></thead>
      <tbody>
        {#each listOrder(all, counts) as j (j.code)}
          {@const n = counts.get(j.code)}
          <tr>
            <th scope="row">{j.name}</th>
            <td class="num">{unreadable.has(j.code) ? "Couldn't be read" : n === undefined ? "Not downloaded" : thousands(n)}</td>
            <td class="act">
              {#if !here(j.code)}
                <button class="link" onclick={() => ondownload(j)} aria-label={`Download ${j.name}`}>Download</button>
              {:else}
                <button class="link" onclick={() => onexplore(j.code)} aria-label={`Explore ${j.name}'s bills`}>Explore</button>
              {/if}
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
  {/if}
{/if}

<style>
  .head {
    display: flex;
    align-items: center;
    gap: 16px;
    flex-wrap: wrap;
    margin-bottom: 14px;
  }
  .tabs {
    display: flex;
    gap: 2px;
    padding: 3px;
    border-radius: var(--gb-radius-pill);
    background: var(--app-inset);
    border: 1px solid var(--gb-border);
  }
  .tabs button {
    font: inherit;
    font-size: 14px;
    font-weight: 600;
    color: var(--gb-text-muted);
    background: none;
    border: none;
    border-radius: var(--gb-radius-pill);
    padding: 6px 16px;
    cursor: pointer;
  }
  .tabs button[aria-pressed="true"] {
    color: var(--gb-text);
    background: var(--app-pane);
    box-shadow: var(--app-lift);
  }
  .total {
    margin: 0;
  }
  .total b {
    font-size: 20px;
    font-variant-numeric: tabular-nums;
  }
  .waiting {
    display: flex;
    gap: 12px;
    align-items: center;
  }
  .waiting p {
    margin: 0;
  }
  .error {
    color: var(--gb-danger, #c0392b);
  }
  /* The map keeps the site's fixed dark background in both themes: the heat steps were
     chosen for contrast against it (#353). */
  .map {
    background: #0a0e16;
    border: 1px solid #1c2434;
    border-radius: 12px;
    padding: 8px;
  }
  .map svg {
    display: block;
    width: 100%;
    height: auto;
    max-height: min(62vh, 640px);
  }
  .st {
    stroke: #0a0e16;
    stroke-width: 1.2;
    cursor: pointer;
    outline: none;
  }
  .st:hover {
    filter: brightness(1.16);
  }
  /* Keyboard focus: the ring paths drawn last (see the markup), so it's whole. */
  .ring {
    fill: none;
    stroke: #fff;
    stroke-width: 2.6;
    pointer-events: none;
  }
  .ring.halo {
    stroke: #0a0e16;
    stroke-width: 7;
  }
  .hint {
    margin: 8px 0 0;
    min-height: 1.4em;
    color: var(--gb-text-muted);
    font-size: 13px;
  }
  .chips {
    display: flex;
    gap: 8px;
    align-items: center;
    flex-wrap: wrap;
    margin-top: 10px;
  }
  .over {
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.11em;
    text-transform: uppercase;
    color: var(--gb-text-muted);
  }
  /* The chips sit on the page, not the dark map: page colours, with the map's fill as a
     swatch. One that isn't here is dashed and muted. */
  .chip {
    font: inherit;
    font-size: 13px;
    display: inline-flex;
    gap: 8px;
    align-items: center;
    padding: 5px 12px;
    border-radius: var(--gb-radius-pill);
    border: 1px dashed var(--gb-border-strong);
    background: none;
    color: var(--gb-text-muted);
    cursor: pointer;
  }
  .chip.here {
    border-style: solid;
    color: var(--gb-text);
    background: var(--app-inset);
  }
  .chip:hover {
    border-color: var(--gb-text-muted);
  }
  .chip .sw {
    width: 14px;
    height: 10px;
  }
  .chip .n {
    font-weight: 700;
    font-variant-numeric: tabular-nums;
  }
  .hatch {
    background: repeating-linear-gradient(45deg, #161c28 0, #161c28 3px, #5a6680 3px, #5a6680 5px);
  }
  .legend {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    margin-top: 12px;
    padding-top: 10px;
    border-top: 1px solid var(--gb-border);
    font-size: 12px;
    color: var(--gb-text-muted);
  }
  .sw {
    width: 22px;
    height: 14px;
    border-radius: 4px;
    display: inline-block;
    box-shadow: inset 0 0 0 1px var(--gb-border-strong);
  }
  .sw.hatch {
    margin-left: 14px;
  }
  .scroll {
    overflow-x: auto;
  }
  table {
    width: 100%;
    border-collapse: collapse;
  }
  th,
  td {
    text-align: left;
    padding: 8px 10px;
    border-bottom: 1px solid var(--gb-border);
  }
  thead th {
    font-size: 13px;
  }
  tbody th {
    font-weight: 600;
  }
  .num {
    text-align: right;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .act {
    text-align: right;
    width: 1%;
    white-space: nowrap;
  }
</style>
