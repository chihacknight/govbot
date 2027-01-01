<script lang="ts">
  // One politician's scorecard on Home: a row for attendance and each of the person's issues,
  // with exact counts ("Involved in 5 of 7 bills: 5 votes, 2 sponsored") and the voting share
  // with both numbers ("Voted on 90% of roll calls on this issue (18 of 20)"). No stars, dots or levels. Ranks ("1st of 80")
  // stay in the sources drawer. Involvement only, never merit or a stance.
  import type { Snippet } from "svelte";
  import type { Politician } from "../politicians/audit.ts";
  import { initials } from "../politicians/audit.ts";
  import Sources from "./Sources.svelte";
  import head from "../../assets/govbot-head-32.png";
  import { RULES, countsLine, rowText, sections, type Grades } from "./scorecard.ts";

  let {
    politician,
    grades,
    money,
    ranking = false,
    rankError = "",
    improve,
  }: {
    politician: Politician;
    /** From `grade(audit, issues)`; a politician missing from it has no activity data yet. */
    grades: Grades;
    /** The Money row (Money.svelte), when Home has it. */
    money?: Snippet;
    /** The chamber-wide ranking is still being worked out: letters may change. */
    ranking?: boolean;
    /** Why the chamber-wide ranking failed: letters stay on the fixed cutoffs, and it says so. */
    rankError?: string;
    /** Hands an issue's tagging over to Claude for this card's bills (Home's improveIssue);
     *  each issue's sources offers it. Gives the line to show after. */
    improve?: (slug: string) => Promise<string>;
  } = $props();

  const g = $derived(grades[politician.id]);
  // What "Improve tagging" said after it ran, by issue.
  let said: Record<string, string> = $state({});
  let drawer: { showAt: (id: string) => void } | null = $state(null);
  const where = $derived(
    [politician.party, politician.office_label + (politician.district ? `, district ${politician.district}` : "")].filter(Boolean).join(" · "),
  );
</script>

<article class="score" aria-labelledby={`sc-${politician.id}`}>
  <header>
    <span class="avatar" aria-hidden="true">{initials(politician.name)}</span>
    <div class="who">
      <h3 id={`sc-${politician.id}`}>{politician.name}</h3>
      <p>{where}</p>
    </div>
  </header>

  {#if g?.why}
    <p class="why">
      {g.why}
      <button class="row-src" type="button" onclick={() => drawer?.showAt("area:attendance")} aria-label={`Sources for why ${politician.name} has no rating`} title="Sources">
        <img src={head} alt="" width="16" height="16" />
      </button>
    </p>
  {:else if g}
    <ul class="areas">
      {#each g.areas as a, i (a.key)}
        {#if !(a.key === "attendance" && a.billsOnly)}
        <li>
          <span class="label">{a.label}</span>
          <span class="raw">{rowText(a)}{#if a.share}<span class="share">{a.share}</span>{/if}{#if improve && a.key !== "attendance"}<button class="improve" type="button" aria-label={`Improve tagging for ${a.label}: the counts depend on which bills are tagged`} title="If this issue misses bills or counts unrelated ones, Claude can check a sample and suggest better keywords. Nothing changes unless you say yes." onclick={async () => (said = { ...said, [a.key]: await improve(a.key) })}>Improve tagging</button>{#if said[a.key]}<span class="said" role="status">{said[a.key]}</span>{/if}{/if}</span>
          <button class="row-src" type="button" onclick={() => drawer?.showAt(`area:${a.key}`)} aria-label={`Sources for ${politician.name}'s ${a.label} involvement`} title="Sources">
            <img src={head} alt="" width="16" height="16" />
          </button>
        </li>
        {/if}
      {/each}
    </ul>
  {:else}
    <p class="empty">No activity for them in the downloaded data yet.</p>
  {/if}

  {#if money}<div class="money">{@render money()}</div>{/if}

  <footer>
    {#if g}
      <Sources bind:this={drawer} credit={politician.office === "alderperson" ? "chicago" : "states"} title={`${politician.name}'s scorecard`} sections={sections(g, (a) => (improve && a.key !== "attendance" ? { label: "Improve tagging quality", aria: `Improve tagging quality for ${a.label}`, hint: `If ${a.label} misses bills or counts unrelated ones, Claude can check a sample, suggest better keywords and show what would change. Nothing changes unless you say yes.`, run: () => improve(a.key) } : undefined))} version={RULES.version} />
      {#if !g.why}<p class="rules">{#if g.billsOnly}Issues rated on the bills they sponsored only (no roll-call votes in the data). {/if}
        {countsLine()}
        <button class="row-src" type="button" onclick={() => drawer?.showAt("impact")} aria-label={`How ${politician.name}'s counts are worked out`} title="Sources">
          <img src={head} alt="" width="16" height="16" />
        </button>
      </p>{/if}
    {/if}
  </footer>
</article>

<style>
  .score {
    background: var(--gb-surface);
    border: 1px solid var(--gb-border);
    border-radius: var(--gb-radius-lg);
    box-shadow: var(--gb-shadow);
    padding: 16px 18px 12px;
    display: flex;
    flex-direction: column;
    gap: 10px;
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
  .areas {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .areas li {
    display: grid;
    grid-template-columns: minmax(6rem, 1fr) minmax(0, 2.4fr) 24px;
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
    color: var(--gb-text-2);
    font-size: 13px;
    line-height: 1.4;
  }
  .improve {
    display: inline;
    margin-top: 2px;
    padding: 0;
    background: none;
    border: 0;
    font: inherit;
    font-size: 12px;
    color: var(--gb-link, var(--gb-primary));
    text-decoration: underline;
    cursor: pointer;
  }
  .said {
    display: block;
    margin-top: 2px;
    font-size: 12px;
  }
  .share {
    display: block;
    color: var(--gb-text);
    font-weight: 600;
  }
  .row-src {
    background: none;
    border: 0;
    padding: 4px; /* a 24 px target around the 16 px icon */
    min-width: 24px;
    min-height: 24px;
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
  .empty {
    color: var(--gb-text-2);
    font-size: 12px;
  }
  .why {
    margin: 12px 0 4px;
    padding: 10px 12px;
    border-radius: 10px;
    background: var(--gb-surface-2, var(--gb-hover));
    font-size: 14px;
    line-height: 1.45;
  }
  .why .row-src,
  .rules .row-src {
    display: inline-grid;
    vertical-align: middle;
  }
  .rules {
    font-size: 12px;
    color: var(--gb-text-2);
    margin: 0;
  }
  footer {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }
</style>
