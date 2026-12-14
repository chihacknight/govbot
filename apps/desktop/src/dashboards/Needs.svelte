<script lang="ts">
  // "Needs: ...": the required catalogs a built-in tab (For You, Explore) is missing, each with
  // Install, and "Request a catalog". Their manifests are apps/desktop/dashboards/builtin/; the
  // list comes from `dashboard_needs` (src-tauri/src/catalogs.rs). With nothing missing it shows
  // the tab (`children`); with something missing, `blocks` decides: Explore has nothing to show
  // without a state, For You still asks where you live.
  import { tick, type Snippet } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { getVersion } from "@tauri-apps/api/app";
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { jobs } from "../jobs.svelte";
  import { live } from "../jobs.ts";
  import { MINE_KEY, readMine } from "../politicians/mine.ts";
  import { installKey, needsLine, requestCatalogUrl, type Need } from "./needs.ts";

  type Props = {
    /** A dashboard id: "for-you", "explore" or an installed dashboard's folder. */
    dashboard: string;
    /** The tab's name, for the request ("For You"). */
    tab: string;
    /** Whether the tab is on screen: it is read again each time it comes back. */
    shown: boolean;
    blocks: boolean;
    /** Say nothing until the person has said where they live (For You asks that first, and its
     *  setup gets the data it then needs). */
    afterPlace?: boolean;
    /** Settings > Data, for "Choose a state". */
    goToData: () => void;
    children: Snippet;
  };
  let { dashboard, tab, shown, blocks, afterPlace = false, goToData, children }: Props = $props();

  let needs = $state<Need[] | null>(null);
  let section = $state<HTMLElement | null>(null);
  let after = $state<HTMLElement | null>(null);
  let error = $state("");
  let version = $state<string | null>(null);
  getVersion().then((v) => (version = v)).catch(() => {});

  // The list changes under the person's finger: the Install they pressed becomes "Installing…" and
  // then goes when the catalog is in, and the whole list goes when the last one is. If focus was in
  // the list, it goes to the next Install still there, else to the tab's own heading, instead of to
  // the page body.
  async function apply(got: Need[]) {
    const had = !!section && section.contains(document.activeElement);
    needs = got;
    if (!had) return;
    await tick();
    const a = document.activeElement;
    if (a && a !== document.body) return;
    const next = section?.querySelector<HTMLElement>("button:not([aria-disabled='true'])");
    const heading = after?.querySelector<HTMLElement>("h1, h2");
    const to = next ?? heading;
    if (to && !to.hasAttribute("tabindex") && !(to instanceof HTMLButtonElement)) to.setAttribute("tabindex", "-1");
    to?.focus({ preventScroll: true });
  }

  // Only the newest read lands.
  let reads = 0;
  async function read() {
    const mine = ++reads;
    // Where the person lives, as For You saved it: only its state, and only to name the catalog.
    const state = readMine(localStorage.getItem(MINE_KEY))?.state ?? null;
    if (afterPlace && !state) {
      void apply([]);
      return;
    }
    try {
      const got = await invoke<Need[]>("dashboard_needs", { dashboard, state });
      if (mine === reads) await apply(got);
    } catch (e) {
      // The tab still works without the list: log it, don't block the tab.
      if (mine === reads) await apply([]);
      console.warn("dashboard_needs", e);
    }
  }

  const running = $derived(Object.values(jobs.byId).filter(live));
  const ended = $derived(
    Object.values(jobs.byId)
      .filter((j) => !live(j))
      .map((j) => `${j.id}:${j.ended}`)
      .join(","),
  );
  // Read when the tab comes on screen and whenever a job ends (an install, a removal).
  $effect(() => {
    void ended;
    said = "";
    if (shown) void read();
  });

  const installing = (n: Need) => !!n.install && running.some((j) => installKey(n.install!)(j.key));

  // Said the moment Install is pressed, before the job shows in the list.
  let said = $state("");
  async function install(n: Need) {
    if (!n.install) return;
    error = "";
    said = `Installing ${n.title}. Progress is in the jobs list at the top.`;
    try {
      await invoke("catalog_install", { id: n.install });
    } catch (e) {
      error = `${n.title}: ${e}`;
      said = "";
    }
    await read();
  }

  function explain(n: Need[]): string {
    if (n.some((x) => !x.install)) return `${tab} shows the data saved on this computer. Download a state in Settings to start.`;
    return `${tab} reads ${n.length === 1 ? "this catalog" : "these catalogs"} from this computer. ${blocks ? "Install to see it." : "Install to see all of it."}`;
  }

  const requestUrl = $derived(requestCatalogUrl({ tab, version }));
  function request(e: MouseEvent) {
    e.preventDefault();
    void openUrl(requestUrl);
  }
</script>

{#snippet requestLink()}
  <a class="request" href={requestUrl} onclick={request}>Request a catalog<span aria-hidden="true"> ↗</span><span class="sr"> (opens GitHub in your browser)</span></a>
{/snippet}

{#if needs?.length}
  <section class="needs" aria-labelledby={`needs-${dashboard}`} bind:this={section}>
    <h2 id={`needs-${dashboard}`}>{needsLine(needs)}</h2>
    <p class="small">{explain(needs)}</p>
    <ul>
      {#each needs as n (n.id)}
        <li>
          <span class="name">{n.title}</span>
          {#if n.install}
            <!-- One button for both states, so the node (and focus) stays put when Install is pressed. -->
            <button
              class="primary sm"
              aria-disabled={installing(n) ? "true" : undefined}
              aria-label={installing(n) ? `Installing ${n.title}` : `Install ${n.title}`}
              onclick={() => !installing(n) && install(n)}>{installing(n) ? "Installing…" : "Install"}</button>
          {:else}
            <button class="ghost sm" onclick={() => goToData()}>Choose a state in Settings</button>
          {/if}
        </li>
      {/each}
    </ul>
    {#if error}<p class="note error" role="alert">{error}</p>{/if}
    <p class="small" role="status">{said && (running.some((j) => needs?.some((n) => n.install && installKey(n.install)(j.key))) || !error) ? said : ""}</p>
    <p class="small">Looking for data Govbot doesn't have? {@render requestLink()}</p>
  </section>
{/if}
<!-- A blocking tab waits for the list instead of flashing and then going away. -->
{#if needs !== null || !blocks}
  {#if !needs?.length || !blocks}
    <div class="after" bind:this={after}>{@render children()}</div>
  {/if}
{/if}

<style>
  .after {
    display: contents;
  }
  .needs {
    margin: 0 0 20px;
    padding: 16px 18px;
    border: 1px solid var(--app-pane-border, var(--gb-border));
    border-radius: var(--gb-radius);
    background: var(--app-inset, transparent);
  }
  .needs h2 {
    margin: 0 0 4px;
    font-size: 20px;
  }
  .needs ul {
    list-style: none;
    margin: 12px 0;
    padding: 0;
    display: grid;
    gap: 8px;
  }
  .needs li {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 8px 16px;
  }
  .name {
    font-weight: 600;
  }
  .small {
    margin: 0;
    font-size: 14px;
  }
</style>
