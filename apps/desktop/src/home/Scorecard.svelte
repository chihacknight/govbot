<script lang="ts">
  // One politician's scorecard on Home: Politician Impact large, then a letter for attendance
  // and for each of the person's issues, each with the raw numbers beside it. "(sources)" opens
  // the drawer with every item counted. Involvement only, never a stance.
  import type { Snippet } from "svelte";
  import type { Politician } from "../politicians/audit.ts";
  import { initials } from "../politicians/audit.ts";
  import Sources from "./Sources.svelte";
  import head from "../../assets/govbot-head-32.png";
  import { CUTOFFS_LINE, MIN_LINE, RANK_LINE, RULES, ordinal, placeSectionIndex, rankedAmong, sections, type Grades } from "./scorecard.ts";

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
  let drawer: { showAt: (i: number) => void } | null = $state(null);
  const rule = $derived(
    !g
      ? ""
      : rankError
        ? `Couldn't rank against the ${g.basis.chamber}: ${rankError}. ${CUTOFFS_LINE}`
        : ranking
        ? `Ranking against every ${g.basis.chamber} member… until then, letters by fixed cutoffs.`
        : g.basis.kind === "peers"
          ? RANK_LINE.replace("all members", rankedAmong(g.basis))
          : CUTOFFS_LINE,
  );
  const where = $derived(
    [politician.party, politician.office_label + (politician.district ? `, district ${politician.district}` : "")].filter(Boolean).join(" · "),
  );
  const pct = (v: number | null) => (v === null ? "" : `${Math.round(v * 100)}%`);
</script>

<article class="score" aria-labelledby={`sc-${politician.id}`}>
  <header>
    <span class="avatar" aria-hidden="true">{initials(politician.name)}</span>
    <div class="who">
      <h3 id={`sc-${politician.id}`}>{politician.name}</h3>
      <p>{where}</p>
    </div>
    <div class="impact" aria-label={g?.impact ? `Politician Impact: ${g.impact}` : "Politician Impact: not enough data"}>
      <span class="big" class:none={!g?.impact}>{g?.impact ?? "–"}</span>
      <span class="cap">Politician Impact</span>
    </div>
  </header>

  {#if g?.why}
    <p class="why">
      {g.why}
      <button class="row-src" type="button" onclick={() => drawer?.showAt(1)} aria-label={`Sources for why ${politician.name} has no grade`} title="Sources">
        <img src={head} alt="" width="16" height="16" />
      </button>
    </p>
  {:else if g}
    <ul class="areas">
      {#each g.areas as a, i (a.key)}
        {#if !(a.key === "attendance" && a.billsOnly)}
        <li>
          <span class="label">{a.label}</span>
          <span class="raw" class:wide={a.value === null}>{a.value === null ? (a.instead ?? "Not enough data") : pct(a.value)}{#if a.billsOnly && a.value !== null && !a.rank?.billsOnly}<span class="only">&nbsp;· bills only</span>{/if}</span>
          {#if a.value !== null}
            {#if a.rank}
              <button class="rank" type="button" onclick={() => drawer?.showAt(placeSectionIndex(g, a.key))}>
                <span aria-hidden="true">{ordinal(a.rank.pos)} of {a.rank.of}{a.rank.billsOnly ? " on bills only" : ""}</span>
                <span class="sr">{ordinal(a.rank.pos)} of the {a.rank.of} {g.basis.chamber} members {a.rank.billsOnly ? "graded on bills only" : "with a number"} for {a.label}; show the list</span>
              </button>
            {:else}<span class="rank"></span>{/if}
          {/if}
          <span class="letter" class:none={!a.letter} aria-label={a.letter ? `grade ${a.letter}` : "no grade"}>{a.letter ?? "–"}</span>
          <button class="row-src" type="button" onclick={() => drawer?.showAt(i + (g.basis.kind === "peers" ? 2 : 1))} aria-label={`Sources for ${politician.name}'s ${a.label} grade`} title="Sources">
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
      <Sources bind:this={drawer} title={`${politician.name}'s scorecard`} sections={sections(g, (a) => (improve && a.key !== "attendance" ? { label: "Improve tagging quality", aria: `Improve tagging quality for ${a.label}`, hint: `If ${a.label} misses bills or counts unrelated ones, Claude can check a sample, suggest better keywords and show what would change. Nothing changes unless you say yes.`, run: () => improve(a.key) } : undefined))} version={RULES.version} />
      {#if !g.why}<p class="rules">{#if g.billsOnly}Issues graded on the bills they sponsored only (no roll-call votes in the data). {/if}
        {rule} {MIN_LINE}
        {#if g.basis.kind === "peers"}
          <button class="row-src" type="button" onclick={() => drawer?.showAt(1)} aria-label={`Sources for who ${politician.name} is ranked against`} title="Sources">
            <img src={head} alt="" width="16" height="16" />
          </button>
        {/if}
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
  .big {
    font-size: 40px;
    line-height: 1;
    font-weight: 800;
    color: var(--gb-primary);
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
    grid-template-columns: 1fr auto auto 32px 24px;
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
  .letter {
    justify-self: end;
    width: 28px;
    height: 28px;
    border-radius: 8px;
    display: grid;
    place-items: center;
    font-weight: 800;
    background: var(--gb-surface-2);
    border: 1px solid var(--gb-border-strong);
  }
  .raw.wide {
    grid-column: span 2;
  }
  button.rank {
    background: none;
    border: 0;
    padding: 2px 4px;
    border-radius: 6px;
    cursor: pointer;
    color: var(--gb-text-2);
    text-decoration: underline dotted;
    text-underline-offset: 3px;
  }
  button.rank:hover,
  button.rank:focus-visible {
    background: var(--gb-hover);
    color: inherit;
  }
  .sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
    white-space: nowrap;
  }
  .rank {
    font-size: 12px;
    color: var(--gb-text-2);
    font-variant-numeric: tabular-nums;
    text-align: right;
    min-width: 76px;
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
  .none {
    color: var(--gb-text-muted);
    font-weight: 400;
  }
  .empty,
  .only {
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
