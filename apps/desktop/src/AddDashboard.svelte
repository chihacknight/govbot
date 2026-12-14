<script lang="ts">
  // The + tab: make a dashboard with Claude, or browse the ready-made ones in the repo's
  // dashboards/registry.json and add one: it downloads the dashboard and the catalogs it needs
  // (jobs, shown here and in the jobs list), then opens its tab.
  import { invoke } from "@tauri-apps/api/core";
  import { onMount, tick, untrack } from "svelte";
  import type { Problem } from "./dashboards";
  import CreateWithClaude from "./dashboards/CreateWithClaude.svelte";
  import { repoMb } from "./repoSize.ts";
  import { addLine, adding, buttonLabel, confirmLine, missing, percent, readItems, seesLine, stateOf, whyNot, type Item } from "./dashboards/browse.ts";
  import { jobs } from "./jobs.svelte";
  import { jobLine, live } from "./jobs.ts";

  let { problems = [], taken = [], first = false, onadded, onopen }: { problems?: Problem[]; taken?: string[]; first?: boolean; onadded: (id: string) => void | Promise<void>; onopen: (id: string) => void } = $props();

  let items = $state<Item[] | null>(null);
  let loadError = $state("");
  let failed = $state<Record<string, string>>({});
  const running = $derived(Object.values(jobs.byId).filter(live));

  async function load() {
    loadError = "";
    try {
      items = readItems(await invoke("dash_browse"));
    } catch (e) {
      items = null;
      loadError = String(e);
    }
  }
  onMount(() => void load());
  // A finished job (a dashboard or a catalog) changes what is installed: read the list again.
  const ended = $derived(
    Object.values(jobs.byId)
      .filter((j) => !live(j))
      .map((j) => `${j.id}:${j.ended}`)
      .join(","),
  );
  $effect(() => {
    void ended;
    // Not tracked: load() writes `items`, and reading it here would run this again and again.
    if (untrack(() => items)) void load();
  });

  // What GitHub says each missing git catalog weighs, by catalog id (a card says "about 85 MB" once
  // known). Asked once per catalog; offline or rate-limited, the card keeps "can be a large download".
  let mb = $state<Record<string, number | null>>({});
  const asked = new Set<string>();
  $effect(() => {
    for (const i of items ?? []) {
      for (const c of missing(i)) {
        if (c.live || !c.repos.length || asked.has(c.id)) continue;
        asked.add(c.id);
        void repoMb(c.repos).then((n) => (mb = { ...mb, [c.id]: n }));
      }
    }
  });

  // Dashboards whose Add this window has started and not yet seen end: a quick second press does
  // nothing (the job list would attach it to the first anyway, but this window would then open the tab twice).
  let starting = $state<Record<string, boolean>>({});

  // Cards that are asking "download this catalog?" before Add starts.
  let confirming = $state<Record<string, boolean>>({});
  async function ask(i: Item) {
    if (stateOf(i) === "added" || !confirmLine(i, mb)) return void act(i);
    confirming = { ...confirming, [i.id]: true };
    await tick();
    // Cancel first: a big download is not started by a stray Enter.
    document.getElementById(`cancel-${i.id}`)?.focus();
  }
  async function cancel(i: Item) {
    confirming = { ...confirming, [i.id]: false };
    await tick();
    document.getElementById(`add-${i.id}`)?.focus();
  }

  async function act(i: Item) {
    confirming = { ...confirming, [i.id]: false };
    const state = stateOf(i);
    if (state === "added") return onopen(i.id);
    if (starting[i.id]) return;
    starting = { ...starting, [i.id]: true };
    failed = { ...failed, [i.id]: "" };
    try {
      await invoke("dash_add", { id: i.id });
      await load();
      await onadded(i.id);
      // The new tab opened: focus its heading rather than leaving focus on a button that is gone.
      await tick();
      document.getElementById("dash-h")?.focus();
    } catch (e) {
      failed = { ...failed, [i.id]: String(e) };
      // The dashboard may be in place even though a catalog was not: show its tab either way.
      await load();
      await onadded("");
      await tick();
    } finally {
      starting = { ...starting, [i.id]: false };
    }
  }
</script>

<section aria-labelledby="add-h">
  <h1 id="add-h" tabindex="-1">Add a dashboard</h1>

  {#if first}
    <div class="first">
      <p><b>You have no dashboards of your own yet.</b> For You and Explore come with Govbot. A dashboard is a page of numbers from the data on this computer, and every number links to its source.</p>
      <ol>
        <li>Add a ready-made one from Browse, or name your own below and say what you want to see.</li>
        <li>A dashboard of your own is built by Claude. It shows up as a tab next to Explore, marked Draft until it passes the source check.</li>
        <li>Use the tab's <b>…</b> menu to reload, open its folder or remove it.</li>
      </ol>
    </div>
  {/if}

  <section aria-labelledby="browse-h" class="part">
    <h2 id="browse-h">Browse</h2>
    {#if loadError}
      <p class="note warn" role="alert">{loadError}</p>
      <button class="ghost sm" onclick={load}>Try again</button>
    {:else if items === null}
      <p class="small" role="status">Loading the list…</p>
    {:else if !items.length}
      <p class="small">No ready-made dashboards yet.</p>
    {:else}
      <ul class="list cards">
        {#each items as i (i.id)}
          {@const st = stateOf(i)}
          {@const job = adding(i, running)}
          <li class="card" aria-labelledby={`b-${i.id}`}>
            <h3 id={`b-${i.id}`}>{i.name}</h3>
            <p class="small">{i.description}</p>
            <p class="small meta">{i.author ? `By ${i.author} · ` : ""}{i.version ? `version ${i.version}` : ""}{st === "added" ? " · On this computer" : st === "update" ? ` · Installed: version ${i.installed}` : ""}</p>
            <p class="small">{seesLine(i)}</p>
            {#if st === "new" || st === "update"}<p class="small">{addLine(i, mb)}</p>{/if}
            <!-- Always in the page, so a screen reader hears each step as it changes (a status added
                 with its text already in it is not announced). Only the step is in it: the counts
                 and time left below change every second and are not read out. -->
            <div role="status">{#if job || starting[i.id]}<p class="small">{job ? job.line || "Adding…" : "Starting…"}</p>{/if}</div>
            {#if job || starting[i.id]}
              {@const pct = job ? percent(job) : null}
              {#if job}<p class="small" aria-hidden="true">{jobLine(job, jobs.left[job.id] ?? null)}</p>{/if}
              {#if pct !== null}<progress max="100" value={pct} aria-label={`Adding ${i.name}`}></progress>{/if}
              <p class="small">The catalogs it needs show in the jobs list at the top.</p>
            {:else if st === "yours" || st === "changed"}
              <p class="note">{whyNot(st)}</p>
            {:else if confirming[i.id]}
              <div class="confirm" role="group" aria-labelledby={`cq-${i.id}`}>
                <p id={`cq-${i.id}`} class="note">{confirmLine(i, mb)}</p>
                <button class="primary sm" onclick={() => act(i)}>Add and download</button>
                <button class="ghost sm" id={`cancel-${i.id}`} onclick={() => cancel(i)}>Cancel</button>
              </div>
            {:else}
              <button id={`add-${i.id}`} class={st === "added" ? "ghost sm" : "primary sm"} onclick={() => ask(i)} aria-label={buttonLabel(i, st)}>
                {st === "update" ? "Update" : st === "added" ? "Open" : "Add"}
              </button>
            {/if}
            {#if failed[i.id]}<p class="note warn" role="alert">{failed[i.id]}</p>{/if}
          </li>
        {/each}
      </ul>
    {/if}
  </section>

  <section aria-labelledby="create-own-h" class="part">
    <CreateWithClaude {taken} />
  </section>

  {#if problems.length}
    <section aria-labelledby="problems-h" class="part">
      <h2 id="problems-h">Dashboards that can't be used</h2>
      <ul class="list">
        {#each problems as p (p.folder)}<li><b>{p.folder}</b>: {p.message}</li>{/each}
      </ul>
    </section>
  {/if}
</section>

<style>
  .part { margin-top: 24px; max-width: 640px; }
  .first { max-width: 640px; margin-top: 12px; padding: 12px 16px; border: 1px solid var(--gb-border); border-radius: 12px; background: var(--app-pane); }
  .first p { margin: 0 0 6px; }
  .first ol { margin: 0; padding-left: 20px; line-height: 1.6; }
  .list { list-style: none; padding: 0; margin: 0; }
  .cards { display: flex; flex-direction: column; gap: 12px; }
  .card { background: var(--app-pane); border: 1px solid var(--gb-border); border-radius: 12px; padding: 12px 16px; }
  .confirm { display: flex; flex-wrap: wrap; gap: 8px; align-items: center; }
  .confirm p { flex: 1 1 100%; margin: 0; }
  .card h3 { margin: 0 0 4px; font-size: 1.05rem; }
  .card p { margin: 4px 0; }
  .meta { opacity: 0.85; }
  progress { width: 100%; max-width: 360px; display: block; }
  .card button { margin-top: 8px; }
</style>
