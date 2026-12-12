<script lang="ts">
  // Home, "Executive orders": the newest federal executive orders that touch the person's issues,
  // from the Federal Register (exec_orders.rs), each with its official page and PDF, and a
  // "(sources)" drawer that shows the query, the matching rule and every order counted.
  import { invoke } from "@tauri-apps/api/core";
  import { openUrl } from "@tauri-apps/plugin-opener";
  import Sources from "./Sources.svelte";
  import { SHOWN, day, orderName, sections, type ExecOrders } from "./execOrders.ts";

  /** The person's issues (issue slugs, as for the scorecards). */
  let { issues }: { issues: string[] } = $props();

  let answer = $state<ExecOrders | null>(null);
  let error = $state("");
  let loading = $state(false);

  async function load(refresh = false) {
    if (!issues.length) {
      answer = null;
      return;
    }
    loading = true;
    error = "";
    try {
      answer = await invoke<ExecOrders>("exec_orders", { issues: [...issues], refresh });
    } catch (e) {
      error = String(e);
    } finally {
      loading = false;
    }
  }

  $effect(() => {
    void issues.join(",");
    void load();
  });

  const shown = $derived(answer?.orders.slice(0, SHOWN) ?? []);
</script>

<section class="eo" aria-labelledby="eo-h">
  <header>
    <h2 id="eo-h">Executive orders</h2>
    {#if answer}
      <Sources title="Executive orders on your issues" sections={sections(answer)} version="exec_orders.v1" />
    {/if}
  </header>
  <p class="sub">The President's newest orders that touch your issues, from the Federal Register.</p>

  {#if !issues.length}
    <p class="note">Choose an issue above to see the orders on it.</p>
  {:else if error}
    <p class="note err">{error} <button class="link" type="button" onclick={() => load(true)}>Try again</button></p>
  {:else if !answer}
    <p class="note">{loading ? "Reading the Federal Register…" : ""}</p>
  {:else}
    {#if answer.stale && answer.error}<p class="note warn">{answer.error}</p>{/if}
    {#if shown.length}
      <ol>
        {#each shown as o (o.document_number)}
          <li>
            <p class="title">{o.title}</p>
            <p class="meta">
              {orderName(o)} · signed {day(o.signed)}{#if o.president}{" · "}{o.president}{/if}
            </p>
            <p class="row">
              {#each o.matches as m (m.issue)}
                <span class="chip" title={`Matched: ${m.keywords.join(", ")}`}>{m.label}</span>
              {/each}
              <span class="links">
                {#if o.html_url}<button class="link" type="button" onclick={() => openUrl(o.html_url!)}>Federal Register ↗</button>{/if}
                {#if o.pdf_url}<button class="link" type="button" onclick={() => openUrl(o.pdf_url!)}>PDF ↗</button>{/if}
              </span>
            </p>
          </li>
        {/each}
      </ol>
      {#if answer.orders.length > SHOWN}
        <p class="note">{answer.orders.length - SHOWN} more in (sources).</p>
      {/if}
    {:else}
      <p class="note">
        None of the {answer.source.read} newest orders (since {day(answer.source.signed_from)}) names your issues in its title.
      </p>
    {/if}
    <p class="fetched">
      Checked {day(answer.source.fetched_at)}.
      <button class="link" type="button" disabled={loading} onclick={() => load(true)}>{loading ? "Checking…" : "Check again"}</button>
    </p>
  {/if}
</section>

<style>
  .eo {
    margin: 1.5rem 0;
  }
  header {
    display: flex;
    align-items: baseline;
    gap: 8px;
  }
  h2 {
    margin: 0;
    font-size: 1.15rem;
  }
  .sub,
  .note,
  .fetched,
  .meta {
    color: var(--gb-text-muted);
    font-size: 13px;
  }
  .sub {
    margin: 2px 0 10px;
  }
  .note {
    margin: 6px 0;
  }
  .err {
    color: var(--gb-red);
  }
  .warn {
    color: var(--gb-amber);
  }
  ol {
    list-style: none;
    margin: 0;
    padding: 0;
    border: 1px solid var(--gb-border);
    border-radius: var(--gb-radius-lg);
  }
  li {
    padding: 10px 14px;
  }
  li + li {
    border-top: 1px solid var(--gb-border);
  }
  .title {
    margin: 0;
    color: var(--gb-text);
    font-weight: 600;
  }
  .meta {
    margin: 2px 0 6px;
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    margin: 0;
  }
  .chip {
    border: 1px solid var(--gb-border-strong);
    border-radius: var(--gb-radius-pill);
    padding: 1px 8px;
    font-size: 12px;
    color: var(--gb-text);
  }
  .links {
    margin-left: auto;
    display: inline-flex;
    gap: 10px;
    font-size: 13px;
  }
  .fetched {
    margin: 8px 0 0;
  }
</style>
