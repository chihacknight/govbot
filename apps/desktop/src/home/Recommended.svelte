<script lang="ts">
  // Recommended bill updates on Home: up to five bills on the person's issues with the newest
  // action by their politicians (recommended.ts). Each says what happened, who acted, and has
  // its own (sources).
  import type { Audit } from "../politicians/audit.ts";
  import { billRef, day } from "../politicians/audit.ts";
  import type { BillRef } from "../explorer/explorer.ts";
  import Sources from "./Sources.svelte";
  import { evidenceOf, recommend, RULE } from "./recommended.ts";
  import { issueLabel } from "./scorecard.ts";

  let {
    audit,
    issues,
    open,
  }: {
    audit: Audit;
    issues: string[];
    /** Opens a bill in the bill panel, when Home has one. */
    open?: (b: BillRef) => void;
  } = $props();

  const recs = $derived(recommend(audit, issues));
</script>

<section class="recs" aria-labelledby="recs-h">
  <h2 id="recs-h">Recommended bill updates</h2>
  {#if recs.length}
    <ol>
      {#each recs as r (r.key)}
        <li>
          <div class="chips">
            {#each r.issues as t (t)}<span class="chip">{issueLabel(t)}</span>{/each}
            <span class="date">{day(r.latest.date)}</span>
          </div>
          <p class="bill">
            {#if open}
              <button class="id" type="button" onclick={() => open?.(billRef(r.latest.bill))}>{r.latest.bill.identifier}</button>
            {:else}
              <span class="id">{r.latest.bill.identifier}</span>
            {/if}
            <span class="title" title={r.latest.bill.title}>{r.latest.bill.title}</span>
          </p>
          <p class="what">{r.latest.text}</p>
          <div class="foot">
            <span class="who">{r.who.length === 1 ? "Your politician" : "Your politicians"}: {r.who.join(", ")}</span>
            <Sources
              title={`${r.latest.bill.identifier}, recommended`}
              sections={[{ heading: "Why it's here", formula: RULE, evidence: evidenceOf(r) }]}
            />
          </div>
        </li>
      {/each}
    </ol>
  {:else}
    <p class="empty">None of your politicians has acted on a bill on your issues in the downloaded data yet.</p>
  {/if}
</section>

<style>
  h2 {
    font-family: var(--gb-font-display);
    font-weight: 400;
    font-size: 24px;
    margin: 0 0 10px;
  }
  ol {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  li {
    background: var(--gb-surface);
    border: 1px solid var(--gb-border);
    border-radius: var(--gb-radius-lg);
    padding: 12px 16px;
  }
  .chips {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
  }
  .chip {
    font-size: 12px;
    font-weight: 600;
    padding: 2px 10px;
    border-radius: var(--gb-radius-pill);
    background: var(--gb-surface-2);
    border: 1px solid var(--gb-border);
  }
  .date {
    margin-left: auto;
    font-size: 12px;
    color: var(--gb-text-2);
  }
  .bill {
    margin: 8px 0 2px;
    display: flex;
    gap: 8px;
    align-items: baseline;
  }
  .id {
    font: inherit;
    font-weight: 700;
    color: var(--gb-link);
    background: none;
    border: 0;
    padding: 0;
    white-space: nowrap;
  }
  button.id {
    text-decoration: underline;
    cursor: pointer;
  }
  .title,
  .what {
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    overflow: hidden;
  }
  .title {
    font-size: 14px;
  }
  .what,
  .who,
  .empty {
    font-size: 13px;
    color: var(--gb-text-2);
    margin: 0;
  }
  .foot {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 8px;
    margin-top: 6px;
  }
</style>
