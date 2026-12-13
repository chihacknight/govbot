<script lang="ts">
  // Settings > Data, below the states: Chicago's City Council, federal executive orders and
  // campaign money. What is on this computer comes from `data_sources` (no network, no FEC call).
  // Refresh and Remove run as jobs, so they show in the jobs list like a state's download.
  import { invoke } from "@tauri-apps/api/core";
  import { jobs } from "./jobs.svelte";
  import { live } from "./jobs.ts";
  import { size, when } from "./format.ts";

  type Source = { here: boolean; updated?: number | null };
  type Sources = {
    chicago: Source & { size_bytes?: number; files?: number };
    exec_orders: Source & { orders?: number };
    fec: Source & { members?: number };
  };

  let have = $state<Sources | null>(null);
  let failed = $state("");
  let error = $state("");
  let confirming = $state(false);

  async function read() {
    try {
      have = await invoke<Sources>("data_sources");
      failed = "";
    } catch (e) {
      failed = String(e);
    }
  }

  const running = (key: string) => Object.values(jobs.byId).some((j) => j.key === key && live(j));
  const refreshing = $derived(running("exec_orders"));
  const removing = $derived(running("remove:chi:current"));
  const downloading = $derived(running("download:chi:current"));

  // Read again whenever a job ends (a refresh or a removal, or a download that changes the
  // money copy), not on a timer.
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

  async function refresh() {
    error = "";
    try {
      // No issues: only the saved copy is renewed; Home sorts it for the person's issues.
      await invoke("exec_orders", { issues: [], refresh: true });
    } catch (e) {
      error = String(e);
    }
    await read();
  }

  // One zip from the repo's release: downloaded, unpacked, checked, then swapped in (a job).
  async function getChicago() {
    error = "";
    try {
      await invoke("download", { code: "chi", part: "current", journeyId: null });
    } catch (e) {
      error = String(e);
    }
    await read();
  }

  async function remove() {
    confirming = false;
    error = "";
    try {
      await invoke("remove_chicago");
    } catch (e) {
      error = String(e);
    }
    await read();
  }
</script>

<section class="other-sources" aria-labelledby="other-sources-h">
  <h3 id="other-sources-h">Cities, executive orders and money</h3>
  <p class="small">What Home uses besides state legislatures. Each shows what is on this computer and where it came from.</p>

  {#if failed}
    <p class="note error" role="alert">Couldn't read these: {failed} <button class="ghost sm" onclick={read}>Retry</button></p>
  {/if}
  {#if error}
    <p class="note error" role="alert">{error}</p>
  {/if}

  {#if have}
    <ul class="srcs">
      <li class="src" class:have={have.chicago.here}>
        <div class="src-body">
          <div class="src-name">Chicago City Council</div>
          <div class="src-meta">
            {#if removing}
              Removing…
            {:else if downloading}
              Downloading… (see the jobs list)
            {:else if have.chicago.here}
              This term's bills and votes · {size(have.chicago.size_bytes ?? 0)}{#if have.chicago.updated}{" · updated "}{when(have.chicago.updated)}{/if}
            {:else}
              Not on this computer.
            {/if}
          </div>
          <div class="src-credit">
            From the City Clerk's eLMS, gathered by <a href="https://github.com/datamade/chicago-council-scrapers" target="_blank" rel="noopener">DataMade</a>.
          </div>
        </div>
        <div class="src-actions">
          {#if removing || downloading}
            <span class="spin" aria-label="Working"></span>
          {:else if confirming}
            <button class="ghost sm danger" onclick={remove}>Remove</button>
            <button class="ghost sm" onclick={() => (confirming = false)}>Keep</button>
          {:else if have.chicago.here}
            <button class="ghost sm" onclick={getChicago}>Update</button>
            <button class="ghost sm danger" onclick={() => (confirming = true)}>Remove</button>
          {:else}
            <button class="ghost sm" onclick={getChicago}>Download</button>
          {/if}
        </div>
      </li>

      <li class="src" class:have={have.exec_orders.here}>
        <div class="src-body">
          <div class="src-name">Federal executive orders</div>
          <div class="src-meta">
            {#if refreshing}
              Asking the Federal Register…
            {:else if have.exec_orders.here}
              {have.exec_orders.orders} recent orders{#if have.exec_orders.updated}{" · fetched "}{when(have.exec_orders.updated)}{/if}
            {:else}
              Not fetched yet.
            {/if}
          </div>
          <div class="src-credit">From the <a href="https://www.federalregister.gov" target="_blank" rel="noopener">Federal Register</a>, public domain.</div>
        </div>
        <div class="src-actions">
          {#if refreshing}
            <span class="spin" aria-label="Working"></span>
          {:else}
            <button class="ghost sm" onclick={refresh}>{have.exec_orders.here ? "Refresh" : "Fetch"}</button>
          {/if}
        </div>
      </li>

      <li class="src" class:have={have.fec.here}>
        <div class="src-body">
          <div class="src-name">Campaign money (FEC)</div>
          <div class="src-meta">
            {#if have.fec.here}
              Saved for {have.fec.members} {have.fec.members === 1 ? "member of Congress" : "members of Congress"}{#if have.fec.updated}{" · last fetched "}{when(have.fec.updated)}{/if}
            {:else}
              Nothing saved yet. It is fetched when you open a politician's Money.
            {/if}
          </div>
          <div class="src-credit">From the <a href="https://www.fec.gov/data/" target="_blank" rel="noopener">FEC</a>'s public data. Each answer is kept a week.</div>
        </div>
      </li>
    </ul>
  {:else if !failed}
    <p class="small">Reading what's on this computer…</p>
  {/if}
</section>

<style>
  .other-sources {
    margin-top: 22px;
  }
  .other-sources h3 {
    margin: 0 0 2px;
  }
  .srcs {
    list-style: none;
    padding: 0;
    margin: 10px 0 0;
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(330px, 1fr));
    gap: 10px;
    align-items: start;
  }
  .src {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 12px 14px;
    border: 1px solid var(--app-pane-border);
    border-radius: var(--gb-radius);
    background: var(--app-inset);
  }
  .src.have {
    border-color: var(--gb-primary);
  }
  .src-body {
    flex: 1;
    min-width: 0;
  }
  .src-name {
    font-weight: 600;
  }
  .src-meta {
    font-size: 13px;
    overflow-wrap: anywhere;
  }
  .src-credit {
    font-size: 12px;
    color: var(--gb-text-muted, inherit);
    margin-top: 2px;
  }
  .src-actions {
    display: flex;
    gap: 6px;
    align-items: center;
  }
</style>
