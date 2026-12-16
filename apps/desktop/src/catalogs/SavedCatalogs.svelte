<script lang="ts">
  // Settings > Data: "Saved data catalogs". Every catalog of the registry that is on this
  // computer (size, freshness, which dashboards use it), then the ones that can be added here.
  // State legislation is downloaded from the list of states below. Install, Update and Remove run
  // as jobs, so they show in the jobs list; Remove says first which dashboards would lose it.
  import { invoke } from "../transport.ts";
  import { tick } from "svelte";
  import { getVersion } from "@tauri-apps/api/app";
  import { openUrl } from "../transport.ts";
  import { requestCatalogUrl } from "../dashboards/needs.ts";
  import Credit from "../credits/Credit.svelte";
  import { jobs } from "../jobs.svelte";
  import { live } from "../jobs.ts";
  import { busy, creditFor, keepSizes, keyNote, metaLine, removeWarning, sections, usedByLine, type Catalog } from "./catalogs.ts";

  let list = $state<Catalog[] | null>(null);
  let failed = $state("");
  let error = $state("");
  let confirming = $state<string | null>(null);

  // Only the newest read lands: an older, slower answer never replaces a newer one.
  let reads = 0;

  // "Request a catalog": a GitHub issue, opened in the person's browser.
  let version = $state<string | null>(null);
  getVersion().then((v) => (version = v)).catch(() => {});
  const requestUrl = $derived(requestCatalogUrl({ tab: "Settings", version }));
  function request(e: MouseEvent) {
    e.preventDefault();
    void openUrl(requestUrl);
  }
  // The row whose action just ended: focus returns to it once the list that shows the result
  // is drawn (it may have moved between "Saved" and "More catalogs").
  let refocus: string | null = null;
  async function read() {
    const mine = ++reads;
    try {
      const quick = await invoke<Catalog[]>("catalogs_list", { sizes: false });
      if (mine !== reads) return;
      list = keepSizes(quick, list);
      failed = "";
      if (refocus) {
        const id = refocus;
        refocus = null;
        void focusAfter(id);
      }
      // Repo sizes take a walk over every file: ask for them after the list is up.
      const sized = await invoke<Catalog[]>("catalogs_list", { sizes: true });
      if (mine === reads) list = sized;
    } catch (e) {
      if (mine === reads && !list) failed = String(e);
    }
  }

  /** Keyboard focus to one of a row's buttons (`what`), or its first one, once it is drawn: the
   *  button that had it may just have been swapped out. */
  async function focusIn(id: string, what?: string) {
    await tick();
    const row = document.getElementById(`cat-${id}`);
    const b = what === "row" ? null : (what && row?.querySelector<HTMLElement>(`[data-act="${what}"]`)) || row?.querySelector<HTMLElement>("button");
    (b ?? row)?.focus();
  }

  /** After an action: focus back to its row, or to the heading when the row left the page
   *  (a removed state's legislation). Only when focus is still where the action left it (in the
   *  row, or lost with it): a job can take minutes, and the person may be typing elsewhere by then. */
  async function focusAfter(id: string) {
    const was = document.activeElement;
    const stayed = !was || was === document.body || !!(was instanceof HTMLElement && was.closest(`#cat-${CSS.escape(id)}`));
    if (!stayed) return;
    await tick();
    const row = document.getElementById(`cat-${id}`);
    (row?.querySelector<HTMLElement>("button") ?? row ?? document.getElementById("saved-catalogs-h"))?.focus();
  }

  async function ask(c: Catalog) {
    confirming = c.id;
    await focusIn(c.id, "keep");
  }

  async function keep(c: Catalog) {
    confirming = null;
    await focusIn(c.id, "remove");
  }

  const running = $derived(Object.values(jobs.byId).filter(live));
  // Read again whenever a job ends, not on a timer.
  const ended = $derived(
    Object.values(jobs.byId)
      .filter((j) => !live(j))
      .map((j) => `${j.id}:${j.ended}`)
      .join(","),
  );
  $effect(() => {
    void ended;
    void read();
  });

  const parts = $derived(list ? sections(list) : { saved: [], offered: [] });

  // An action asked for but whose job hasn't shown yet: the row is busy already, so a second
  // click can't start another.
  let pending = $state<Record<string, "removing" | "fetching">>({});
  // What the last action came to, said once for screen readers ("Removed Federal executive orders").
  let said = $state("");

  async function act(c: Catalog, what: "install" | "update" | "remove") {
    if (pending[c.id] || busy(c, running)) return;
    confirming = null;
    error = "";
    said = "";
    pending = { ...pending, [c.id]: what === "remove" ? "removing" : "fetching" };
    // While it works the buttons give way to the spinner: the row keeps focus meanwhile.
    void focusIn(c.id, "row");
    let ok = true;
    try {
      await invoke(`catalog_${what}`, { id: c.id });
    } catch (e) {
      ok = false;
      error = `${c.title}: ${e}`;
    } finally {
      const { [c.id]: _, ...rest } = pending;
      pending = rest;
    }
    said = ok ? `${{ install: "Added", update: "Updated", remove: "Removed" }[what]} ${c.title}.` : `Couldn't ${what === "install" ? "add" : what} ${c.title}.`;
    refocus = c.id;
    await read();
  }
</script>

{#snippet row(c: Catalog)}
  {@const doing = busy(c, running) ?? pending[c.id] ?? null}
  {@const credit = creditFor(c)}
  {@const note = keyNote(c)}
  <li class="cat" class:have={c.status.installed} id={`cat-${c.id}`} tabindex="-1" aria-label={c.title}>
    <div class="cat-body">
      <div class="cat-name">{c.title}</div>
      <div class="cat-meta">
        {#if doing === "removing"}
          Removing…
        {:else if doing === "fetching"}
          Getting the newest copy… (see the jobs list)
        {:else}
          {metaLine(c)}
        {/if}
      </div>
      {#if c.status.installed}
        <div class="cat-used">{usedByLine(c)}</div>
      {/if}
      {#if note}
        <div class="cat-used">{note}</div>
      {/if}
      {#if credit}
        <Credit kind={credit} badge logo />
      {:else if c.publisher}
        <div class="cat-used">From {c.publisher}</div>
      {/if}
      {#if confirming === c.id}
        <p class="note warn" role="alert" id={`warn-${c.id}`}>{removeWarning(c)}</p>
      {/if}
    </div>
    <div class="cat-actions">
      {#if doing}
        <span class="spin" role="status" aria-label={doing === "removing" ? `Removing ${c.title}` : `Getting ${c.title}`}></span>
      {:else if !c.status.supported}
        <!-- Nothing to do here until the app is updated. -->
      {:else if confirming === c.id}
        <button class="ghost sm danger" data-act="confirm" onclick={() => act(c, "remove")} aria-label={`Remove ${c.title} now`} aria-describedby={`warn-${c.id}`}>Remove</button>
        <button class="ghost sm" data-act="keep" onclick={() => keep(c)} aria-label={`Keep ${c.title}`} aria-describedby={`warn-${c.id}`}>Keep</button>
      {:else if c.status.installed}
        <button class="ghost sm" onclick={() => act(c, "update")} aria-label={`Update ${c.title}`}>Update</button>
        <button class="ghost sm danger" data-act="remove" onclick={() => ask(c)} aria-label={`Remove ${c.title}`}>Remove</button>
      {:else}
        <button class="ghost sm" onclick={() => act(c, "install")} aria-label={`Add ${c.title}`}>Add</button>
      {/if}
    </div>
  </li>
{/snippet}

<section class="saved-catalogs" aria-labelledby="saved-catalogs-h">
  <h3 id="saved-catalogs-h" tabindex="-1">Saved data catalogs</h3>
  <p class="sr" role="status">{said}</p>
  <p class="small">The data your dashboards read, saved on this computer: how big each copy is, how fresh, and which dashboards use it.</p>

  {#if failed}
    <p class="note error" role="alert">Couldn't read the catalogs: {failed} <button class="ghost sm" onclick={read}>Retry</button></p>
  {/if}
  {#if error}
    <p class="note error" role="alert">{error}</p>
  {/if}

  {#if list}
    {#if parts.saved.length}
      <ul class="cats">
        {#each parts.saved as c (c.id)}{@render row(c)}{/each}
      </ul>
    {:else}
      <p class="small">Nothing saved yet. Add a catalog below, or download a state.</p>
    {/if}
    {#if parts.offered.length}
      <h4>More catalogs</h4>
      <ul class="cats">
        {#each parts.offered as c (c.id)}{@render row(c)}{/each}
      </ul>
    {/if}
  {:else if !failed}
    <p class="small">Reading what's on this computer…</p>
  {/if}
  <p class="small">Looking for data Govbot doesn't have? <a href={requestUrl} onclick={request}>Request a catalog<span aria-hidden="true"> ↗</span><span class="sr"> (opens GitHub in your browser)</span></a></p>
</section>

<style>
  .saved-catalogs {
    margin: 10px 0 22px;
  }
  .saved-catalogs h3 {
    margin: 0 0 2px;
  }
  .saved-catalogs h4 {
    margin: 16px 0 0;
    font-size: 14px;
  }
  .cats {
    list-style: none;
    padding: 0;
    margin: 10px 0 0;
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(330px, 100%), 1fr));
    gap: 10px;
    align-items: start;
  }
  .cat {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 12px 14px;
    border: 1px solid var(--app-pane-border);
    border-radius: var(--gb-radius);
    background: var(--app-inset);
  }
  .cat:focus-visible {
    outline: 2px solid var(--gb-primary);
    outline-offset: 2px;
  }
  .cat.have {
    border-color: var(--gb-primary);
  }
  .cat-body {
    flex: 1;
    min-width: 0;
  }
  .cat-name {
    font-weight: 600;
  }
  .cat-meta {
    font-size: 13px;
    overflow-wrap: anywhere;
  }
  .cat-used {
    font-size: 12px;
    color: var(--gb-text-muted, inherit);
    margin-top: 2px;
  }
  .cat-actions {
    display: flex;
    gap: 6px;
    align-items: center;
  }
  .note.warn {
    margin: 8px 0 0;
    font-size: 13px;
  }
  @media (max-width: 600px) {
    .cat {
      flex-wrap: wrap;
      align-items: flex-start;
    }
    .cat-body {
      flex: 1 1 100%;
    }
    .cat-actions {
      flex: 1 1 100%;
      flex-wrap: wrap;
    }
    .cat-actions :global(button) {
      flex: 1 1 auto;
    }
  }
</style>
