<script module lang="ts">
  // One FEC fetch at a time for the whole Home: the demo key allows about 10 calls an hour,
  // and each member costs 4, so cards wait their turn instead of all failing together.
  let queue: Promise<unknown> = Promise.resolve();
  function inTurn<T>(f: () => Promise<T>): Promise<T> {
    const next = queue.then(f, f);
    queue = next.catch(() => {});
    return next;
  }
</script>

<script lang="ts">
  // The Money row on a member of Congress's scorecard: what their campaign raised this cycle,
  // the share from PACs and the top PAC. Live data from the FEC, saved on this computer for a
  // week (donors.rs). "(sources)" lists every number with its FEC page; "Open on OpenSecrets"
  // is their own site, for the person to read there (its terms don't allow us to copy it).
  import { invoke } from "@tauri-apps/api/core";
  import { openUrl } from "@tauri-apps/plugin-opener";
  import type { Politician } from "../politicians/audit.ts";
  import Sources from "./Sources.svelte";
  import { fecKey, readFecKey } from "./fecKey.svelte.ts";
  import { cycleNote, dollars, hasFec, isUnavailable, moneySections, openSecretsUrl, pacShare, topPacLine, type Donors, type Unavailable } from "./money.ts";

  let { politician }: { politician: Politician } = $props();

  let answer = $state<Donors | Unavailable | null>(null);
  // Never an error box: a calm sentence (the command only fails on a bad id).
  let failed = $state(false);
  const donors = $derived(answer && !isUnavailable(answer) ? answer : null);
  const note = $derived(failed ? "Couldn't get FEC data right now." : answer && isUnavailable(answer) ? answer.unavailable : "");
  let busy = $state(false);
  // Nothing saved for this member and no fetch asked for yet: the row offers one.
  let waiting = $state(false);

  /** The saved copy only: no FEC call, so a page load never spends the demo key. */
  async function loadSaved() {
    if (!hasFec(politician)) return;
    const p = politician;
    const got = await invoke<Donors | null>("donors", { bioguide: p.bioguide, chamber: p.office, state: p.state, refresh: false, savedOnly: true }).catch(() => null);
    if (p.bioguide !== politician.bioguide) return;
    if (got) answer = got;
    else {
      waiting = true;
      await readFecKey();
      // With a key of one's own (1,000 calls an hour) the row fills itself in.
      if (fecKey.saved && p.bioguide === politician.bioguide && !answer) void load(false);
    }
  }

  async function load(refresh: boolean) {
    if (!hasFec(politician)) return;
    const p = politician;
    busy = true;
    waiting = false;
    failed = false;
    try {
      const got = await inTurn(() => invoke<Donors | Unavailable>("donors", { bioguide: p.bioguide, chamber: p.office, state: p.state, refresh }));
      // The card may show someone else by now (it waited its turn): drop the old answer.
      if (p.bioguide !== politician.bioguide) return;
      // A refresh that gets nothing keeps what is on screen.
      if (!(isUnavailable(got) && answer && !isUnavailable(answer))) answer = got;
    } catch {
      if (p.bioguide === politician.bioguide) failed = true;
    } finally {
      if (p.bioguide === politician.bioguide) busy = false;
    }
  }

  $effect(() => {
    void politician.bioguide;
    answer = null;
    waiting = false;
    void loadSaved();
  });

  // A key saved in Settings later: rows still waiting fetch now.
  $effect(() => {
    if (fecKey.saved && waiting && !busy) void load(false);
  });

  const DEMO = "Uses the FEC's shared demo key: 10 requests an hour, about 2 members. A free key in Settings allows 1,000.";

  const share = $derived(donors ? pacShare(donors) : null);
  const go = (url: string) => void openUrl(url);
</script>

{#if hasFec(politician)}
  <section class="money-row" aria-label={`Money: ${politician.name}`}>
    <span class="label">Money</span>
    <div class="body">
      {#if donors}
        <p class="line">
          Raised <strong>{dollars(donors.totals.receipts)}</strong> in {donors.cycle - 1}-{donors.cycle}{#if share !== null}, {share}% from PACs{/if}.
          {topPacLine(donors)}
        </p>
        {#if cycleNote(donors)}<p class="meta">{cycleNote(donors)}</p>{/if}
        <p class="meta">
          {donors.stale ? `Saved copy from ${donors.fetched}; couldn't refresh.` : `Live data from the FEC, fetched ${donors.fetched}.`}
          <button class="link" type="button" disabled={busy} onclick={() => load(true)}>{busy ? "Refreshing…" : "Refresh"}</button>
        </p>
        {#if fecKey.saved === false}<p class="meta">{DEMO}</p>{/if}
      {:else if waiting}
        <p class="line"><button class="link" type="button" onclick={() => load(false)}>Show campaign money from the FEC</button></p>
        {#if fecKey.saved === false}<p class="meta">{DEMO}</p>{/if}
      {:else if note}
        <p class="line meta">{note} <button class="link" type="button" disabled={busy} onclick={() => load(false)}>Try again</button></p>
        {#if fecKey.saved === false}<p class="meta">{DEMO}</p>{/if}
      {:else if busy}
        <p class="line meta">Getting FEC data…</p>
      {/if}
    </div>
    <div class="actions">
      {#if donors}
        <Sources title={`${politician.name}'s campaign money`} sections={moneySections(donors)} />
      {/if}
      <button class="link" type="button" onclick={() => go(openSecretsUrl(answer, politician.name))}>Open on OpenSecrets ↗</button>
    </div>
  </section>
{/if}

<style>
  .money-row {
    display: grid;
    grid-template-columns: auto 1fr auto;
    gap: 10px;
    align-items: start;
    padding: 6px 0 0;
    border-top: 1px solid var(--gb-border);
    font-size: 14px;
  }
  .label {
    font-weight: 600;
  }
  .body p {
    margin: 0 0 2px;
  }
  .meta {
    font-size: 12px;
    color: var(--gb-text-2);
  }
  .actions {
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    gap: 4px;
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
</style>
