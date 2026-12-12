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
  // the share from PACs, and the money from givers linked by name to the person's issues.
  // Live data from the FEC, saved on this computer for a week (donors.rs). "(sources)" lists
  // every number with its FEC page; "Open on OpenSecrets" is their own site, for the person to
  // read there (its terms don't allow us to copy it).
  import { invoke } from "@tauri-apps/api/core";
  import { openUrl } from "@tauri-apps/plugin-opener";
  import type { Politician } from "../politicians/audit.ts";
  import Sources from "./Sources.svelte";
  import { issueLabel } from "./scorecard.ts";
  import { dollars, hasFec, isUnavailable, linkIssues, moneySections, openSecretsUrl, topPacLine, type Donors, type Unavailable } from "./money.ts";

  let { politician, issues }: { politician: Politician; issues: string[] } = $props();

  let answer = $state<Donors | Unavailable | null>(null);
  // Never an error box: a calm sentence (the command only fails on a bad id).
  let failed = $state(false);
  const donors = $derived(answer && !isUnavailable(answer) ? answer : null);
  const note = $derived(failed ? "Couldn't get FEC data right now." : answer && isUnavailable(answer) ? answer.unavailable : "");
  let busy = $state(false);

  async function load(refresh: boolean) {
    if (!hasFec(politician)) return;
    busy = true;
    failed = false;
    try {
      const p = politician;
      const got = await inTurn(() => invoke<Donors | Unavailable>("donors", { bioguide: p.bioguide, chamber: p.office, state: p.state, key: null, refresh }));
      // A refresh that gets nothing keeps what is on screen.
      if (!(isUnavailable(got) && answer && !isUnavailable(answer))) answer = got;
    } catch {
      failed = true;
    } finally {
      busy = false;
    }
  }

  $effect(() => {
    void politician.bioguide;
    answer = null;
    void load(false);
  });

  const linked = $derived(donors ? linkIssues(donors, issues) : []);
  function share(d: Donors | null): number | null {
    const t = d?.totals;
    return t?.receipts && t.pacs !== null ? Math.round((t.pacs / t.receipts) * 100) : null;
  }
  const pacShare = $derived(share(donors));
  const go = (url: string | null | undefined) => url && void openUrl(url);
</script>

{#if hasFec(politician)}
  <section class="money-row" aria-label={`Money: ${politician.name}`}>
    <span class="label">Money</span>
    <div class="body">
      {#if donors}
        <p class="line">
          Raised <strong>{dollars(donors.totals.receipts)}</strong> in {donors.cycle - 1}-{donors.cycle}{#if pacShare !== null}, {pacShare}% from PACs{/if}.
          {topPacLine(donors)}
        </p>
        {#each linked as l (l.issue)}
          <p class="line linked">{dollars(l.total)} from donors linked to {issueLabel(l.issue)} <span class="by-name">(linked by name)</span></p>
        {/each}
        <p class="meta">
          {donors.stale ? `Saved copy from ${donors.fetched}; couldn't refresh.` : `Live data from the FEC, fetched ${donors.fetched}.`}
          <button class="link" type="button" disabled={busy} onclick={() => load(true)}>{busy ? "Refreshing…" : "Refresh"}</button>
        </p>
      {:else if note}
        <p class="line meta">{note} <button class="link" type="button" disabled={busy} onclick={() => load(false)}>Try again</button></p>
      {:else}
        <p class="line meta">Getting FEC data…</p>
      {/if}
    </div>
    <div class="actions">
      {#if donors}
        <Sources title={`${politician.name}'s campaign money`} sections={moneySections(donors, issues, issueLabel)} />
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
  .linked {
    color: var(--gb-text);
  }
  .by-name,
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
