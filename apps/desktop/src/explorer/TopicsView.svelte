<script lang="ts">
  // The Explorer's Topics tab: the downloaded bills by topic (housing, schools, taxes…), with
  // each topic's places; choosing a place opens its bills filtered to that topic. Counts come
  // from the same catalog rows as the Bills tab (catalogStore). A place whose bills were never
  // sorted by topic can be, here, on this computer: `my_tag` with the built-in issues,
  // the same scoring My Politicians runs (a few minutes for a big state; the first time also
  // downloads the matching model, about 90 MB).
  import { untrack } from "svelte";
  import ExploreSources from "./ExploreSources.svelte";
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { loadRows, notIncluded } from "./catalogStore.ts";
  import { thousands } from "./explorer.ts";
  import type { Place } from "./explorer.ts";
  import { topicCounts, type TopicCount } from "./topics.ts";
  import { issueLabel } from "../politicians/mine.ts";
  import { sortPlaces, topicSort, sortState, wasSorted } from "./topicSort.svelte.ts";

  type Props = {
    places: Place[];
    folder: string;
    /** A place's bills on one topic, in the Bills tab. */
    onopen: (code: string, topic: string) => void;
  };
  let { places, folder, onopen }: Props = $props();

  const TOPICS_DOC = "https://github.com/chihacknight/govbot/blob/main/actions/govbot/README.md#built-in-issue-topics-govbot-issues";
  let topics = $state.raw<TopicCount[] | null>(null);
  let untagged = $state<string[]>([]);
  let error = $state("");
  let skipped = $state("");
  let call = 0;

  $effect(() => {
    const list = places.map((p) => ({ ...p }));
    const dir = folder;
    void topicSort.round;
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
      untagged = c.unsorted;
      skipped = notIncluded(got.failed);
    } catch (e) {
      if (mine === call) error = String(e);
    }
  }

  // No bill under any topic, and never sorted here: offered. One sorted with no match isn't.
  const unsorted = $derived(places.filter((p) => untagged.includes(p.code) && !wasSorted(folder, p)));
  // Sorted here before a topic was added to the built-in list: its bills lack the newer topics.
  const outdated = $derived(places.filter((p) => !untagged.includes(p.code) && sortState(folder, p) === "older"));
  const offered = $derived([...unsorted, ...outdated]);
  const names = $derived(new Map(places.map((p) => [p.code, p.name])));
  const nameOf = (code: string) => names.get(code) ?? code.toUpperCase();
  const title = (t: string) => issueLabel(t) !== t ? issueLabel(t) : t.charAt(0).toUpperCase() + t.slice(1).replace(/-/g, " ");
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
  {#if offered.length}
    <div class="unsorted">
      <p>
        {#if unsorted.length}<b>Not sorted by topic yet:</b> {unsorted.map((p) => p.name).join(", ")}.{/if}
        {#if outdated.length}<b>New topics to add:</b> {outdated.map((p) => p.name).join(", ")} were sorted before the newest topics (LGBTQ, Government operations, Technology and AI) were added.{/if}
        Govbot can sort their bills into topics on this computer. It takes a few minutes for a big state; the first time it also
        downloads the matching model (about 90 MB).
      </p>
      {#if topicSort.running}
        <p>Sorting {topicSort.running.name} ({topicSort.running.done + 1} of {topicSort.running.of}): {topicSort.running.line}…</p>
        <!-- Announced once per place, not on every progress line. -->
        <p class="sr" role="status">Sorting {topicSort.running.name}, {topicSort.running.done + 1} of {topicSort.running.of}.</p>
      {:else}
        <button class="primary" onclick={() => sortPlaces(folder, offered)}>Sort {offered.length === 1 ? "its" : "their"} bills by topic</button>
      {/if}
      {#if topicSort.error}<p class="error" role="alert">Sorting stopped. {topicSort.error}</p>{/if}
    </div>
  {/if}
  {#if topics.length}
    <p class="how">
      How topics are decided: Govbot checks each bill's title, subjects and summary against the topic's keywords and a short description, on this computer, and keeps the bills that score high enough. It can miss bills and include a wrong one.
      <a href={TOPICS_DOC} target="_blank" rel="noopener noreferrer" onclick={(e) => { e.preventDefault(); openUrl(TOPICS_DOC).catch(() => {}); }}>How topics work<span class="sr"> (opens in your browser)</span></a>
      <ExploreSources {places} {folder} what="topics" title="the topic counts" />
    </p>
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
  {:else if !offered.length && !topicSort.running}
    <p>None of your downloaded bills is under a topic.</p>
  {/if}
{/if}

<style>
  .how {
    margin: 0 0 12px;
    font-size: 14px;
    line-height: 1.5;
    max-width: 70ch;
  }
  .how a {
    color: var(--gb-link, var(--gb-primary));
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
