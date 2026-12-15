<script lang="ts">
  // One politician's scorecard on Home: Overall involvement as dots and a level word, then a row
  // for attendance and each of the person's issues: its counts and its dots. Ranks ("1st of 80")
  // stay in the sources drawer. Involvement only, never merit or a stance. The words and levels
  // come from scorecard.ts (LEVELS), so a different display is a change there.
  import type { Snippet } from "svelte";
  import type { Politician } from "../politicians/audit.ts";
  import { initials } from "../politicians/audit.ts";
  import Sources from "./Sources.svelte";
  import head from "../../assets/govbot-head-32.png";
  import { CUTOFFS_LINE, DOTS, NO_LEVEL, NO_RATING, OVERALL, RULES, legendLine, levelFor, cityListLine, rowText, sections, termEndedLine, todayLocal, type Grades } from "./scorecard.ts";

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
  let drawer: { showAt: (id: string) => void } | null = $state(null);
  // While the chamber-wide comparison runs or after it failed, say so; else the legend.
  const status = $derived(
    !g ? "" : rankError ? `Couldn't compare with the ${g.basis.chamber}: ${rankError}. ${CUTOFFS_LINE}` : ranking ? `Comparing with every ${g.basis.chamber} member… until then, levels by fixed cutoffs.` : "",
  );
  const overall = $derived(g ? levelFor(g.impact) : null);
  const where = $derived(
    [politician.party, politician.office_label + (politician.district ? `, district ${politician.district}` : "")].filter(Boolean).join(" · "),
  );
</script>

{#snippet dots(level: { dots: number; word: string } | null, label: string, none: string = NO_LEVEL)}
  <!-- The spoken name says what the visible word says, including why there are no dots. -->
  <span class="dots" role="img" aria-label={level ? `${label}: ${level.word}, ${level.dots} of ${DOTS}` : `${label}: ${none.toLowerCase()}`} title={level?.word ?? none}>
    {#each { length: DOTS } as _, i (i)}<span class="dot" class:on={!!level && i < level.dots}></span>{/each}
  </span>
{/snippet}

<article class="score" aria-labelledby={`sc-${politician.id}`}>
  <header>
    <span class="avatar" aria-hidden="true">{initials(politician.name)}</span>
    <div class="who">
      <h3 id={`sc-${politician.id}`}>{politician.name}</h3>
      <p>{where}</p>
      <!-- The roster's term end, when already past, so nobody reads an old alderperson as the current one. -->
      {#if termEndedLine(politician.end, todayLocal())}<p class="ended" role="note">{termEndedLine(politician.end, todayLocal())}</p>{/if}
      {#if cityListLine(politician)}
        <p class="ended" role="note">{cityListLine(politician)}{#if politician.city_list?.source_url} <a href={politician.city_list.source_url} target="_blank" rel="noopener">Source<span class="sr"> (opens the City of Chicago's data page in your browser)</span></a>{/if}</p>
      {/if}
    </div>
    <div class="impact">
      <span class="cap">{OVERALL}</span>
      {@render dots(overall, OVERALL, g?.why ? NO_RATING : NO_LEVEL)}
      <span class="word" class:none={!overall} aria-hidden="true">{overall?.word ?? (g?.why ? NO_RATING : NO_LEVEL)}</span>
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
        {@const level = levelFor(a.letter, a)}
        <li>
          <span class="label">{a.label}</span>
          <span class="raw">{rowText(a)}</span>
          {@render dots(level, a.label)}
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
        {status || legendLine(g.basis.chamber)}
        <button class="row-src" type="button" onclick={() => drawer?.showAt("impact")} aria-label={`How ${politician.name}'s involvement is worked out`} title="Sources">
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
  .impact {
    display: flex;
    flex-direction: column;
    align-items: center;
    min-width: 76px;
  }
  .impact {
    gap: 4px;
  }
  .word {
    font-size: 13px;
    font-weight: 600;
  }
  .dots {
    display: inline-flex;
    gap: 4px;
    justify-self: end;
  }
  .dot {
    width: 10px;
    height: 10px;
    border-radius: 50%;
    background: var(--gb-border);
  }
  .dot.on {
    background: var(--gb-primary);
  }
  .cap {
    font-size: 11px;
    color: var(--gb-text-2);
    text-align: center;
  }
  .areas {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .areas li {
    display: grid;
    grid-template-columns: 1fr auto auto 24px;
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
  .none {
    color: var(--gb-text-muted);
    font-weight: 400;
  }
  .empty {
    color: var(--gb-text-2);
    font-size: 12px;
  }
  .ended {
    margin: 4px 0 0;
    font-size: 13px;
    font-weight: 600;
    color: var(--gb-text);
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
