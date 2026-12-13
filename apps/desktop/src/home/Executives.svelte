<script lang="ts">
  // Home, "Executive branch": the elected executives of the person's address, below the
  // legislators' scorecards. The same card, without letter grades (they don't vote on bills):
  // per issue, what the records show they did, with every item in the (sources) drawer. Offices
  // the downloaded data can't see into get one compact line each, never an empty card.
  import { openUrl } from "@tauri-apps/plugin-opener";
  import Sources from "./Sources.svelte";
  import head from "../../assets/govbot-head-32.png";
  import { initials } from "../politicians/audit.ts";
  import { issueLabel } from "./scorecard.ts";
  import { day, loadOrders, type ExecOrders } from "./execOrders.ts";
  import { NOT_COVERED_LINE, NO_GRADE_LINE, countLine, sections, sourceLine, split, title, type Executives } from "./executives.ts";

  let { executives, issues, stateName }: { executives: Executives | undefined; issues: string[]; stateName: string } = $props();

  const parts = $derived(split(executives));
  const hasPresident = $derived(parts.cards.some((e) => e.official.office === "president"));

  // The President's card counts executive orders too (the same answer the Executive orders
  // section shows; one call between them).
  let orders = $state<ExecOrders | null>(null);
  let latest = 0;
  $effect(() => {
    const mine = ++latest;
    const want = [...issues];
    if (!hasPresident || !want.length) return;
    loadOrders(want).then(
      (a) => { if (mine === latest) orders = a; },
      () => { if (mine === latest) orders = null; },
    );
  });

  let drawers: Record<string, { showAt: (id: string) => void } | null> = $state({});
  const placeOf = (level: string) => (level === "federal" ? "Congress" : level === "city" ? "Chicago City Council" : stateName);
  const key = (o: { office: string; place: string }) => `${o.place}:${o.office}`;
</script>

{#if executives && (executives.officials.length || executives.notes.length)}
  <section class="exec" aria-labelledby="exec-h">
    <h2 id="exec-h">Executive branch</h2>
    <p class="sub">{NO_GRADE_LINE}</p>
    {#each executives.notes as n (n)}<p class="note-line">{n}</p>{/each}

    {#if parts.cards.length}
      <div class="cards">
        {#each parts.cards as e (key(e.official))}
          {@const o = e.official}
          {@const k = key(o)}
          {@const eo = o.office === "president" ? orders : null}
          <article class="card" aria-labelledby={`ex-${k}`}>
            <header>
              <span class="avatar" aria-hidden="true">{initials(o.name)}</span>
              <div class="who">
                <h3 id={`ex-${k}`}>{o.name}</h3>
                <p>{[title(o, stateName), o.party].filter(Boolean).join(" · ")}</p>
              </div>
              <div class="nograde">
                <span class="dash" aria-hidden="true">–</span>
                <span class="cap">No grade</span>
              </div>
            </header>
            <p class="what">What they did on your issues</p>
            <ul class="areas">
              {#each issues as issue (issue)}
                {@const line = countLine(e, issue, eo?.orders)}
                <li>
                  <span class="label">{issueLabel(issue)}</span>
                  <span class="raw" class:none={!line}>{line || "None found"}</span>
                  <button class="row-src" type="button" onclick={() => drawers[k]?.showAt(`issue:${issue}`)} aria-label={`Sources for what ${o.name} did on ${issueLabel(issue)}`} title="Sources">
                    <img src={head} alt="" width="16" height="16" />
                  </button>
                </li>
              {/each}
            </ul>
            {#if e.did.length}
              <p class="latest" title={e.did[0].text}>Latest ({day(e.did[0].date)}): {e.did[0].text}</p>
            {/if}
            {#each e.notes as n (n)}<p class="note-line">{n}</p>{/each}
            <footer>
              <Sources bind:this={drawers[k]} title={`${o.name}, ${title(o, stateName)}`} sections={sections(e, issues, placeOf(o.level), eo)} version="executives.v1" />
              <button class="link src" type="button" onclick={() => openUrl(o.source_url)}>Source: {sourceLine(o)} ↗</button>
            </footer>
          </article>
        {/each}
      </div>
    {/if}

    {#if parts.rest.length}
      <h3 class="rest-h">Also in office</h3>
      <p class="sub">{NOT_COVERED_LINE}</p>
      <ul class="rest">
        {#each parts.rest as e (key(e.official))}
          {@const o = e.official}
          <li>
            <span class="name">{o.name}</span>
            <span class="office">{[title(o, stateName), o.party].filter(Boolean).join(" · ")}</span>
            <button class="link src" type="button" onclick={() => openUrl(o.source_url)}>Source: {sourceLine(o)} ↗</button>
          </li>
        {/each}
      </ul>
    {/if}
  </section>
{/if}

<style>
  .exec {
    margin: 1.5rem 0;
  }
  h2 {
    margin: 0;
    font-size: 1.15rem;
  }
  .sub,
  .note-line,
  .latest {
    color: var(--gb-text-2);
    font-size: 13px;
    margin: 2px 0 10px;
  }
  .cards {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(380px, 1fr));
    gap: 16px;
    margin: 12px 0 20px;
  }
  .card {
    background: var(--gb-surface);
    border: 1px solid var(--gb-border);
    border-radius: var(--gb-radius-lg);
    box-shadow: var(--gb-shadow);
    padding: 16px 18px 12px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  header {
    display: flex;
    align-items: center;
    gap: 12px;
  }
  .avatar {
    flex: none;
    width: 40px;
    height: 40px;
    border-radius: 50%;
    display: grid;
    place-items: center;
    font-weight: 700;
    font-size: 14px;
    background: var(--gb-surface-2);
    border: 1px solid var(--gb-border);
  }
  .who {
    flex: 1;
    min-width: 0;
  }
  h3 {
    margin: 0;
    font-family: var(--gb-font-display);
    font-weight: 400;
    font-size: 20px;
  }
  .who p {
    margin: 2px 0 0;
    font-size: 13px;
    color: var(--gb-text-2);
  }
  .nograde {
    display: flex;
    flex-direction: column;
    align-items: center;
    min-width: 76px;
  }
  .dash {
    font-size: 40px;
    line-height: 1;
    font-weight: 800;
    color: var(--gb-text-muted);
  }
  .cap {
    font-size: 11px;
    color: var(--gb-text-2);
  }
  .what {
    margin: 4px 0 0;
    font-size: 12px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--gb-text-2);
  }
  .areas {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .areas li {
    display: grid;
    grid-template-columns: 1fr auto 24px;
    align-items: center;
    gap: 10px;
    padding: 6px 0;
    border-top: 1px solid var(--gb-border);
    font-size: 14px;
  }
  .label {
    font-weight: 600;
  }
  .raw {
    color: var(--gb-text);
    font-size: 13px;
    font-variant-numeric: tabular-nums;
  }
  .raw.none {
    color: var(--gb-text-muted);
  }
  .row-src {
    background: none;
    border: 0;
    padding: 2px;
    cursor: pointer;
    border-radius: 6px;
    display: grid;
    place-items: center;
    opacity: 0.75;
  }
  .row-src:hover,
  .row-src:focus-visible {
    opacity: 1;
    background: var(--gb-hover);
  }
  .latest {
    margin: 0;
    font-size: 12px;
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    overflow: hidden;
  }
  footer {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }
  .src {
    font-size: 12px;
    text-align: left;
  }
  .rest-h {
    margin: 8px 0 0;
    font-size: 16px;
  }
  .rest {
    list-style: none;
    margin: 0;
    padding: 0;
    border: 1px solid var(--gb-border);
    border-radius: var(--gb-radius-lg);
  }
  .rest li {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 12px;
    padding: 8px 14px;
    font-size: 14px;
  }
  .rest li + li {
    border-top: 1px solid var(--gb-border);
  }
  .name {
    font-weight: 600;
  }
  .office {
    color: var(--gb-text-2);
    font-size: 13px;
  }
  .rest .src {
    margin-left: auto;
  }
</style>
