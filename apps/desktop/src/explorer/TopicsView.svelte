<script lang="ts">
  // The Explorer's Topics tab: the downloaded bills by topic (housing, schools, taxes…), with
  // each topic's places; choosing a place opens its bills filtered to that topic. Counts come
  // from the same catalog rows as the Bills tab (catalogStore). A place whose bills were never
  // sorted by topic can be, here, on this computer: `my_tag` with the twelve built-in issues,
  // the same scoring My Politicians runs (a few minutes for a big state; the first time also
  // downloads the matching model, about 90 MB).
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import { untrack } from "svelte";
  import { loadRows, notIncluded, resetCatalogs } from "./catalogStore.ts";
  import { thousands } from "./explorer.ts";
  import type { Place } from "./explorer.ts";
  import { topicCounts, type TopicCount } from "./topics.ts";
  import { ISSUES, tagProgress } from "../politicians/mine.ts";

  type Props = {
    places: Place[];
    folder: string;
    /** A place's bills on one topic, in the Bills tab. */
    onopen: (code: string, topic: string) => void;
    /** Bills were sorted by topic: the Explorer's own copies of the catalogs are stale. */
    ontagged: () => void;
  };
  let { places, folder, onopen, ontagged }: Props = $props();

  let topics = $state.raw<TopicCount[] | null>(null);
  let unsorted = $state<string[]>([]);
  let error = $state("");
  let skipped = $state("");
  // Sorting by topic: which place, and its latest progress line.
  let sorting = $state<{ code: string; line: string; done: number; of: number } | null>(null);
  let sortError = $state("");
  let call = 0;
  let again = $state(0);

  $effect(() => {
    const list = places.map((p) => ({ ...p }));
    const dir = folder;
    void again;
    untrack(() => load(list, dir));
  });

  async function load(list: Place[], dir: string) {
    const mine = ++call;
    error = "";
    try {
      const got = await loadRows(dir, list);
      if (mine !== call) return;
      const c = topicCounts(got.byCode);
      topics = c.topics;
      unsorted = c.unsorted;
      skipped = notIncluded(got.failed);
    } catch (e) {
      if (mine === call) error = String(e);
    }
  }

  const names = $derived(new Map(places.map((p) => [p.code, p.name])));
  const nameOf = (code: string) => names.get(code) ?? code.toUpperCase();
  const title = (t: string) => t.charAt(0).toUpperCase() + t.slice(1).replace(/-/g, " ");

  async function sortAll() {
    sortError = "";
    const codes = [...unsorted];
    const off = await listen<{ code: string; line: string }>("govbot-progress", (e) => {
      if (!sorting || e.payload.code !== `tag:${sorting.code}`) return;
      const said = tagProgress(e.payload.line.trim());
      if (said) sorting = { ...sorting, line: said };
    });
    try {
      for (const [i, code] of codes.entries()) {
        sorting = { code, line: "starting", done: i, of: codes.length };
        try {
          await invoke<string>("my_tag", { code, tags: [...ISSUES], own: {} });
        } catch (e) {
          sortError = `${nameOf(code)}: ${String(e)}`;
          break;
        }
      }
    } finally {
      off();
      sorting = null;
      resetCatalogs();
      ontagged();
      again++;
    }
  }
</script>

{#if error}
  <p class="error" role="alert">Couldn't read your bills' topics: {error}</p>
{:else if !topics}
  <div class="waiting" aria-busy="true">
    <span class="spin" aria-hidden="true"></span>
    <p role="status">Counting bills by topic…</p>
  </div>
{:else}
  {#if skipped}<p class="error" role="alert">{skipped}</p>{/if}
  {#if unsorted.length}
    <div class="unsorted">
      <p>
        <b>Not sorted by topic yet:</b> {unsorted.map(nameOf).join(", ")}. Govbot can sort their bills into
        twelve topics on this computer. It takes a few minutes for a big state; the first time it also
        downloads the matching model (about 90 MB).
      </p>
      {#if sorting}
        <p role="status">Sorting {nameOf(sorting.code)} ({sorting.done + 1} of {sorting.of}): {sorting.line}…</p>
      {:else}
        <button class="primary" onclick={sortAll}>Sort {unsorted.length === 1 ? "its" : "their"} bills by topic</button>
      {/if}
      {#if sortError}<p class="error" role="alert">Sorting stopped. {sortError}</p>{/if}
    </div>
  {/if}
  {#if topics.length}
    <ul class="grid">
      {#each topics as t (t.topic)}
        <li class="card">
          <h2>{title(t.topic)}</h2>
          <p class="n"><b>{thousands(t.total)}</b> {t.total === 1 ? "bill" : "bills"}</p>
          <ul class="places">
            {#each t.places as p (p.code)}
              <li>
                <button class="place" onclick={() => onopen(p.code, t.topic)} aria-label={`${nameOf(p.code)}: ${thousands(p.bills)} ${title(t.topic)} bills. See them.`}>
                  <span>{nameOf(p.code)}</span><span class="pn">{thousands(p.bills)}</span>
                </button>
              </li>
            {/each}
          </ul>
        </li>
      {/each}
    </ul>
  {:else if !unsorted.length}
    <p>None of your downloaded bills is under a topic.</p>
  {/if}
{/if}

<style>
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
  .unsorted {
    margin-bottom: 16px;
    padding: 14px 16px;
    border: 1px solid var(--gb-border);
    border-radius: 12px;
    background: var(--app-inset);
  }
  .unsorted p {
    margin: 0 0 10px;
  }
  .grid {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
    gap: 12px;
  }
  .card {
    padding: 14px 16px;
    border: 1px solid var(--gb-border-strong);
    border-radius: 12px;
    background: var(--app-pane);
  }
  .card h2 {
    margin: 0;
    font-size: 17px;
  }
  .n {
    margin: 2px 0 10px;
  }
  .n b {
    font-variant-numeric: tabular-nums;
  }
  .places {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 6px;
  }
  .place {
    font: inherit;
    width: 100%;
    display: flex;
    justify-content: space-between;
    gap: 10px;
    padding: 6px 10px;
    border-radius: 8px;
    border: 1px solid var(--gb-border-strong);
    background: var(--app-inset);
    color: var(--gb-text);
    cursor: pointer;
    text-align: left;
  }
  .place:hover {
    border-color: var(--gb-text);
  }
  .place:focus-visible {
    outline: 3px solid var(--gb-link);
    outline-offset: 2px;
  }
  .pn {
    font-weight: 700;
    font-variant-numeric: tabular-nums;
    color: var(--gb-link);
  }
</style>
