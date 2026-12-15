<script lang="ts" module>
  import Credit from "../credits/Credit.svelte";
  import type { Overview } from "./map.ts";
  // Overviews already read, by folder + every place's stamp, so switching tabs doesn't ask
  // the CLI again until a download changes something.
  const cache = new Map<string, Overview>();
</script>

<script lang="ts">
  import ExploreSources from "./ExploreSources.svelte";
  // The Explorer's map: every state, coloured by how many bills you downloaded for it, with
  // Congress and the territories as chips beside it, or (`view` "list", the Explorer's List
  // tab) a table of the same thing. The
  // rules are the website's old Explore Legislation map (src/explorer/map.ts); counts come
  // from the explorer_overview command (src-tauri/src/overview.rs). The Explorer's one
  // Recent list is RecentStrip, on the Bills tab.
  import { invoke } from "@tauri-apps/api/core";
  import { untrack } from "svelte";
  import { thousands } from "./explorer.ts";
  import type { Place } from "./explorer.ts";
  import { FILL, HATCH, legendSteps, levels, listOrder, offMap, stateLabel, type Jurisdiction, type Level } from "./map.ts";

  type Geo = { viewBox: string; states: { id: string; name: string; d: string }[] };
  type Props = {
    places: Place[];
    /** Everything Govbot can download (the Data list), so what isn't here can be offered. */
    jurisdictions: Jurisdiction[];
    folder: string;
    onexplore: (code: string) => void;
    ondownload: (j: Jurisdiction) => void;
    view: "map" | "list";
  };
  let { places, jurisdictions, folder, onexplore, ondownload, view }: Props = $props();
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

  // The outlines are 160 KB: a chunk of their own, read the first time the map is shown.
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
  const steps = $derived(legendSteps(counts));
  // The map's hatch for the chips' and legend's swatches.
  const hatch = `repeating-linear-gradient(45deg, ${HATCH.back} 0 3px, ${HATCH.line} 3px 5px)`;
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

{#if overview}
  <p class="total"><b>{thousands(total)}</b> {total === 1 ? "bill" : "bills"} on this computer <ExploreSources places={places.filter((p) => here(p.code) && !unreadable.has(p.code))} {folder} what="counts" title="the bill counts" /></p>
{/if}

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
          <rect width="8" height="8" fill={HATCH.back} />
          <line x1="2" y1="0" x2="2" y2="8" stroke={HATCH.line} stroke-width="2.6" />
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
        />
      {/each}
      {#if focusedPath}
        <!-- The focus ring, last so nothing paints over it: a dark halo, then white. -->
        <path d={focusedPath} class="ring halo" aria-hidden="true" />
        <path d={focusedPath} class="ring" aria-hidden="true" />
      {/if}
    </svg>
  </div>
  <p class="hint" aria-hidden="true">{hoverLine}</p>
  <Credit kind="census" />
  {#if chips.length}
    <!-- Too small (or not on the map at all) to click there, so each is a full button with
         what it does on it: Explore when it's here, Download when it isn't. -->
    <div class="more">
      <h2 class="over">Also: Congress, DC and territories</h2>
      <p class="sub">Not on the map. Choose one to explore its bills or download it.</p>
      <div class="chips">
        {#each chips as j (j.code)}
          {@const l = lv(j.code)}
          {@const name = j.code === "usa" ? "Congress" : j.name}
          <!-- Named by its visible words ("Guam Download"), so a voice user can say what they see. -->
          <button class="chip" class:here={l !== -1} onclick={() => choose(j.code)}>
            <span class="sw" style:background={l === -1 ? hatch : FILL[l]} aria-hidden="true"></span>
            <span class="nm">{name}</span>
            {#if unreadable.has(j.code)}<span class="n">couldn't be read</span>{:else if counts.has(j.code)}<span class="n">{thousands(counts.get(j.code) ?? 0)} bills</span>{/if}
            <span class="go">{here(j.code) ? "Explore" : "Download"}<span aria-hidden="true">{here(j.code) ? " →" : " ↓"}</span></span>
          </button>
        {/each}
      </div>
    </div>
  {/if}
  <!-- Hidden from screen readers: each state's name already says its count. -->
  <div class="legend" aria-hidden="true">
    <span>Bills</span>
    {#each steps as s (s.level)}<span class="step"><span class="sw" style:background={FILL[s.level]}></span>{s.text}</span>{/each}
    <span class="step"><span class="sw" style:background={hatch}></span>Not downloaded</span>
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
  .total {
    margin: 0 0 14px;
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
    color: var(--gb-red);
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
  .more {
    margin-top: 14px;
    padding: 14px 16px 16px;
    border: 1px solid var(--gb-border);
    border-radius: 12px;
    background: var(--app-inset);
  }
  .over {
    margin: 0;
    font-size: 15px;
    font-weight: 700;
  }
  .sub {
    margin: 2px 0 10px;
    font-size: 13px;
  }
  .chips {
    display: flex;
    gap: 10px;
    flex-wrap: wrap;
  }
  /* The chips sit on the page, not the dark map: page colours, with the map's fill as a
     swatch. Each is a clear button: solid border, its action written on it, a lift on hover. */
  .chip {
    font: inherit;
    font-size: 14px;
    display: inline-flex;
    gap: 8px;
    align-items: center;
    min-height: 40px;
    padding: 6px 14px;
    border-radius: 10px;
    border: 2px solid var(--gb-border-strong);
    background: var(--app-pane);
    color: var(--gb-text);
    cursor: pointer;
    box-shadow: var(--app-lift);
    transition: transform 0.12s ease, border-color 0.12s ease;
  }
  .chip.here {
    border-color: var(--gb-primary);
  }
  .chip:hover {
    transform: translateY(-1px);
    border-color: var(--gb-text);
  }
  .chip:focus-visible {
    outline: 3px solid var(--gb-link);
    outline-offset: 2px;
  }
  .chip .sw {
    width: 14px;
    height: 10px;
  }
  .chip .nm {
    font-weight: 600;
  }
  .chip .n {
    font-variant-numeric: tabular-nums;
  }
  .chip .go {
    font-weight: 700;
    color: var(--gb-link);
  }
  @media (prefers-reduced-motion: reduce) {
    .chip {
      transition: none;
    }
    .chip:hover {
      transform: none;
    }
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
  .step {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-variant-numeric: tabular-nums;
  }
  .step + .step {
    margin-left: 6px;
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
