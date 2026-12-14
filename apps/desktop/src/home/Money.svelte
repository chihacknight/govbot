<script lang="ts">
  // The Money row on a member of Congress's scorecard: what their campaign raised, the share
  // from PACs and from individuals, the top five PACs, and the top five
  // employers of individual donors, each with its FEC sources. Home fetches it once in the
  // background (fec.svelte.ts); the row shows the saved copy (catalogs/donors.rs), so a look costs no
  // FEC call. Donors' names stay on the FEC's site; "Open on OpenSecrets" is theirs to read.
  import Credit from "../credits/Credit.svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { openUrl } from "@tauri-apps/plugin-opener";
  import type { Politician } from "../politicians/audit.ts";
  import Sources from "./Sources.svelte";
  import head from "../../assets/govbot-head-32.png";
  import { clock, fecKey, fecRun, readFecKey } from "./fec.svelte.ts";
  import { SECTION, cycleName, cycleNote, dollars, employersRead, hasFec, individualShare, isUnavailable, moneySections, openSecretsUrl, pacShare, tieNote, type Donors, type Unavailable } from "./money.ts";

  let { politician }: { politician: Politician } = $props();

  let answer = $state<Donors | Unavailable | null>(null);
  let busy = $state(false);
  let drawer: { showAt: (id: string) => void } | null = $state(null);
  const donors = $derived(answer && !isUnavailable(answer) ? answer : null);
  const args = (refresh: boolean, savedOnly: boolean) => ({ bioguide: politician.bioguide, chamber: politician.office, state: politician.state, refresh, savedOnly });

  /** The saved copy only: no FEC call. */
  async function loadSaved() {
    if (!hasFec(politician)) return;
    const b = politician.bioguide;
    const got = await invoke<Donors | null>("donors", args(false, true)).catch(() => null);
    if (b === politician.bioguide && got) answer = got;
  }

  /** Ask the FEC for this member now (Refresh, Try again). */
  async function load(refresh: boolean) {
    const b = politician.bioguide;
    busy = true;
    try {
      const got = await invoke<Donors | Unavailable>("donors", args(refresh, false));
      if (b !== politician.bioguide) return;
      if (isUnavailable(got) && got.retry_at) fecRun.limitedUntil = got.retry_at;
      // A refresh that gets nothing keeps what is on screen.
      if (!(isUnavailable(got) && donors)) answer = got;
    } catch {
      // Only a bad id fails; the row stays as it is.
    } finally {
      if (b === politician.bioguide) busy = false;
    }
  }

  $effect(() => {
    void politician.bioguide;
    answer = null;
    void readFecKey();
  });
  // Again each time Home's background fetch ends.
  $effect(() => {
    void fecRun.gen;
    void politician.bioguide;
    void loadSaved();
  });

  const pacs = $derived(donors ? pacShare(donors) : null);
  const people = $derived(donors ? individualShare(donors) : null);
  const limitLine = $derived(fecRun.limitedUntil && fecRun.limitedUntil * 1000 > Date.now() ? `FEC limit reached; Govbot tries again at ${clock(fecRun.limitedUntil)}.` : "");
  const DEMO = "Uses the FEC's shared demo key: sometimes only 10 requests, then a wait of hours. A free key in Settings allows 1,000 an hour.";
  const go = (url: string) => void openUrl(url);
</script>

{#snippet src(id: string, what: string)}
  <button class="row-src" type="button" onclick={() => drawer?.showAt(id)} aria-label={`Sources for ${politician.name}'s ${what}`} title="Sources">
    <img src={head} alt="" width="16" height="16" />
  </button>
{/snippet}

{#if hasFec(politician)}
  <section class="money-row" aria-label={`Money: ${politician.name}`}>
    <div class="top">
      <span class="label">Money</span>
      <div class="actions">
        {#if donors}<Sources bind:this={drawer} title={`${politician.name}'s campaign money`} sections={moneySections(donors)} credit="money" />{/if}
        <button class="link" type="button" onclick={() => go(openSecretsUrl(answer, politician.name))}>Open on OpenSecrets ↗</button>
      </div>
    </div>
    {#if donors}
      <p class="line">
        Raised <strong>{dollars(donors.totals.receipts)}</strong> in {cycleName(donors.cycle)}{#if pacs !== null}: {people ?? "?"}% from individuals, {pacs}% from PACs{/if}.
        {@render src(SECTION.raised, "money raised")}
      </p>
      {#if cycleNote(donors)}<p class="meta">{cycleNote(donors)}</p>{/if}

      <h4>Top PACs {@render src(SECTION.pacs, "top PACs")}</h4>
      {#if tieNote(donors)}<p class="meta">{tieNote(donors)}</p>{/if}
      {#if donors.top_pacs.length}
        <ol>
          {#each donors.top_pacs.slice(0, 5) as g (g.committee_id ?? g.name)}
            <li>
              <span class="name">{g.name}</span>
              <span class="num">{dollars(g.total)} · {g.count} {g.count === 1 ? "gift" : "gifts"}</span>
              {#if g.filings?.[0]}<button class="link" type="button" onclick={() => go(g.filings![0])} aria-label={`FEC filings: ${g.name}`}>filings ↗</button>{/if}
            </li>
          {/each}
        </ol>
      {:else}
        <p class="meta">No committee gave in {cycleName(donors.cycle)}.</p>
      {/if}

      <h4>Top employers of individual donors {@render src(SECTION.employers, "top employers")}</h4>
      {#if donors.top_employers.length}
        <ol>
          {#each donors.top_employers.slice(0, 5) as g (g.name)}
            <li class:none={g.no_employer}>
              <span class="name">{g.name}</span>
              <span class="num">{dollars(g.total)} · {g.count} {g.count === 1 ? "gift" : "gifts"}</span>
            </li>
          {/each}
        </ol>
      {:else}
        <p class="meta">No employers reported in {cycleName(donors.cycle)}.</p>
      {/if}
      <p class="meta">
        From itemized gifts over $200{#if donors.employers_read}; {employersRead(donors.employers_read)}{/if}.
        Donors' names: <button class="link" type="button" onclick={() => go(donors.links.fec_individuals ?? donors.links.fec_employers)}>the FEC's list ↗</button>
      </p>

      <p class="meta">
        {donors.stale ? `Saved copy from ${donors.fetched}; couldn't refresh.` : `Live data from the FEC, fetched ${donors.fetched}.`}
        <button class="link" type="button" disabled={busy || !!limitLine} onclick={() => load(true)}>{busy ? "Refreshing…" : "Refresh"}</button>
      </p>
      <Credit kind="money" />
      {#if limitLine}<p class="meta">{limitLine}</p>{/if}
    {:else if busy || fecRun.busy}
      <p class="line meta">Getting FEC data…</p>
    {:else if limitLine}
      <p class="line meta">{limitLine}</p>
    {:else}
      <p class="line meta">
        {answer && isUnavailable(answer) ? answer.unavailable : "No FEC data saved yet."}
        <button class="link" type="button" onclick={() => load(false)}>Get it now</button>
      </p>
    {/if}
    {#if fecKey.saved === false}<p class="meta">{DEMO}</p>{/if}
  </section>
{/if}

<style>
  .money-row {
    padding: 6px 0 0;
    border-top: 1px solid var(--gb-border);
    font-size: 14px;
  }
  .top {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 10px;
  }
  .label {
    font-weight: 600;
  }
  .actions {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  p {
    margin: 4px 0 2px;
  }
  h4 {
    margin: 10px 0 2px;
    font-size: 13px;
    font-weight: 600;
    display: flex;
    align-items: center;
    gap: 4px;
  }
  ol {
    margin: 0;
    padding: 0 0 0 20px;
    font-size: 13px;
  }
  li {
    padding: 2px 0;
  }
  li .num {
    color: var(--gb-text-2);
    white-space: nowrap;
  }
  li .num::before {
    content: " · ";
  }
  li.none .name {
    font-style: italic;
  }
  .meta {
    font-size: 12px;
    color: var(--gb-text-2);
  }
  .link {
    background: none;
    border: 0;
    padding: 0;
    font: inherit;
    font-size: 12px;
    color: var(--gb-link);
    cursor: pointer;
    text-decoration: underline;
  }
  .link:disabled {
    cursor: default;
    opacity: 0.6;
  }
  .row-src {
    background: none;
    border: 0;
    padding: 2px;
    cursor: pointer;
    border-radius: 6px;
    display: inline-grid;
    place-items: center;
    vertical-align: middle;
    opacity: 0.75;
  }
  .row-src:hover,
  .row-src:focus-visible {
    opacity: 1;
    background: var(--gb-hover);
  }
</style>
