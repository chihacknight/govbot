<script lang="ts">
  // One "Improve tagging" run by Claude Code in the background, for one issue and place: its
  // progress lines as they come, Stop, and at the end the proposed definition (keywords added and
  // dropped, bills matched before and after, a few bills that change with their links) with Apply
  // and Discard. Nothing is written until Apply. Shows nothing when there is no run. Errors say
  // what happened, with today's hand-off ("Copy the request for Claude instead") as the way on.
  import { onDestroy, onMount } from "svelte";
  import { openUrl } from "../transport.ts";
  import { copyRequest } from "./improve.ts";
  import { billsLine, heading, moveText, qualityLine, runKey, took, wordChanges, worse, type Run } from "./improveRun.ts";
  import { applyRun, closeRun, improveRuns, startImproveRuns, startRun, stopRun } from "./improveRuns.svelte.ts";

  type Props = {
    slug: string;
    /** The place whose bills it tunes (a state code, or usa for Congress). */
    place: string;
    stateName: string;
    /** Whether Claude Desktop or Claude Code has Govbot connected (for the copied request's line). */
    claude: boolean;
  };
  let { slug, place, stateName, claude }: Props = $props();

  const run = $derived<Run | undefined>(improveRuns.byKey[runKey(slug, place)]);
  let now = $state(Date.now());
  let busy = $state(false);
  let note = $state("");
  let timer: ReturnType<typeof setInterval> | undefined;

  onMount(() => {
    startImproveRuns();
    timer = setInterval(() => (now = Date.now()), 5000);
  });
  onDestroy(() => clearInterval(timer));

  const words = $derived(run?.proposal ? wordChanges(run.proposal.current, run.proposal.definition) : null);

  async function act(f: () => Promise<unknown>) {
    busy = true;
    note = "";
    try {
      await f();
    } catch (e) {
      note = String(e);
    } finally {
      busy = false;
    }
  }
  const copy = () => act(async () => (note = await copyRequest({ slug, state: place, stateName, claude })));
  const again = (r: Run) => act(() => startRun(r.slug, r.state, r.label));
</script>

{#if run}
  <section class="ir" aria-label={heading(run, stateName)}>
    <div class="top">
      <h3>{heading(run, stateName)}</h3>
      {#if run.status === "running"}
        <span class="time" aria-hidden="true">{took(now - run.started)}</span>
        <button class="ghost sm" type="button" onclick={() => stopRun(run)}>Stop</button>
      {/if}
    </div>

    {#snippet steps(r: Run)}
      <ol class="lines" aria-label="Progress">
        {#each r.lines as l, i (i)}
          <li class:last={r.status === "running" && i === r.lines.length - 1}>{l.text}</li>
        {/each}
      </ol>
    {/snippet}
    {#if run.status === "running"}
      {#if run.lines.length}{@render steps(run)}{/if}
    {:else if run.lines.length}
      <!-- Done: the steps fold away so the answer is what shows. -->
      <details class="done-steps">
        <summary>What Claude did ({run.lines.length} steps{run.ended ? `, ${took(run.ended - run.started)}` : ""})</summary>
        {@render steps(run)}
      </details>
    {/if}
    {#if run.status === "running"}
      <p class="sub" role="status">{run.lines.length ? "Working… Scoring a whole state takes a few minutes; you can leave this page." : "Starting Claude Code…"}</p>
    {/if}

    {#if run.status === "proposal" && run.proposal}
      {@const p = run.proposal}
      {#if p.summary}<p class="summary">{p.summary}</p>{/if}
      <dl class="nums">
        {#if billsLine(p, stateName)}<div><dt>Bills on this issue</dt><dd>{billsLine(p, stateName)}</dd></div>{/if}
        <div><dt>Checked on bills Claude hadn't seen</dt><dd>{qualityLine(p)}</dd></div>
      </dl>
      {#if words}
        <div class="words">
          {#if words.added.length}<p><span class="k">Adds keywords</span> {words.added.join(", ")}</p>{/if}
          {#if words.removed.length}<p><span class="k">Drops keywords</span> {words.removed.join(", ")}</p>{/if}
          {#if words.excludeAdded.length}<p><span class="k">Adds exclude words (in a bill's title)</span> {words.excludeAdded.join(", ")}</p>{/if}
          {#if words.excludeRemoved.length}<p><span class="k">Drops exclude words</span> {words.excludeRemoved.join(", ")}</p>{/if}
          {#if words.threshold}<p><span class="k">Threshold</span> {words.threshold.from} → {words.threshold.to}</p>{/if}
          {#if !words.added.length && !words.removed.length && !words.excludeAdded.length && !words.excludeRemoved.length && !words.threshold}<p>Same keywords; the description changes.</p>{/if}
        </div>
      {/if}
      {#if p.changes.length}
        <h4>Bills that would change{p.changed > p.changes.length ? ` (${p.changes.length} of ${p.changed})` : ""}</h4>
        <ul class="bills">
          {#each p.changes as c, i (i)}
            <li>
              {#if c.url}
                <a href={c.url} target="_blank" rel="noopener noreferrer" onclick={(e) => { e.preventDefault(); void openUrl(c.url!); }}>{c.identifier ?? "Bill"}</a>
              {:else}<strong>{c.identifier ?? "Bill"}</strong>{/if}
              {c.title}
              <span class="move">{moveText(c)}{c.reason ? `: ${c.reason}` : ""}</span>
            </li>
          {/each}
        </ul>
      {/if}
      {#if worse(p)}<p class="problem" role="note">By Claude's own judgements this is worse than the definition in use now. Discard it unless you have a reason to keep it.</p>{/if}
      <p class="sub">These are Claude's judgements. Nothing changes until you apply it, and it can be undone later.</p>
      <div class="act">
        <button class="primary sm" type="button" disabled={busy} onclick={() => act(() => applyRun(run))}>{busy ? "Saving…" : "Apply"}</button>
        <button class="ghost sm" type="button" disabled={busy} onclick={() => act(() => closeRun(run))}>Discard</button>
      </div>
    {:else if run.status === "no_change"}
      <p class="summary">{run.summary}</p>
      <p class="sub">Nothing was changed.</p>
      <div class="act"><button class="ghost sm" type="button" onclick={() => act(() => closeRun(run))}>Close</button></div>
    {:else if run.status === "failed" || run.status === "cancelled"}
      {#if run.status === "failed"}<p class="problem" role="alert">{run.error?.message ?? "Claude Code stopped."}</p>{:else}<p class="sub">Stopped. Nothing was changed.</p>{/if}
      <div class="act">
        <button class="ghost sm" type="button" disabled={busy} onclick={() => again(run)}>Try again</button>
        <button class="ghost sm" type="button" disabled={busy} onclick={copy}>Copy the request for Claude instead</button>
        <button class="link" type="button" onclick={() => act(() => closeRun(run))}>Close</button>
      </div>
    {:else if run.status === "applied"}
      <p class="sub" role="status">Saved, with Claude's measurements, in Govbot's changelog. Your bills are sorted with it from the next time Govbot sorts them; to go back, ask Claude to undo the last change to this issue.</p>
      <div class="act"><button class="ghost sm" type="button" onclick={() => act(() => closeRun(run))}>Close</button></div>
    {/if}
    {#if run.error && run.status !== "failed"}<p class="problem" role="alert">{run.error.message}</p>{/if}
    {#if note}<p class="sub" role="status">{note}</p>{/if}
  </section>
{/if}

<style>
  .ir {
    margin: 8px 0 4px;
    padding: 12px 14px;
    border: 1px solid var(--gb-border);
    border-radius: var(--gb-radius);
    background: var(--gb-surface-2);
    font-size: 13px;
    width: 100%;
    box-sizing: border-box;
    min-width: 0;
  }
  .top {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 12px;
  }
  h3 {
    margin: 0;
    font-size: 14px;
    flex: 1 1 14rem;
  }
  h4 {
    margin: 12px 0 4px;
    font-size: 13px;
  }
  .time,
  .sub,
  .move {
    color: var(--gb-text-2);
  }
  .lines {
    margin: 8px 0 0;
    padding-left: 1.3rem;
    line-height: 1.45;
  }
  .lines li {
    margin: 2px 0;
    overflow-wrap: anywhere;
  }
  .done-steps {
    margin-top: 8px;
  }
  .done-steps summary {
    cursor: pointer;
    color: var(--gb-link);
  }
  .lines li.last {
    font-weight: 600;
  }
  .sub {
    margin: 8px 0 0;
  }
  .summary {
    margin: 10px 0 0;
    font-size: 14px;
    line-height: 1.5;
    max-width: 75ch;
  }
  .nums {
    margin: 10px 0 0;
    display: grid;
    gap: 6px;
  }
  .nums dt,
  .k {
    display: block;
    font-size: 12px;
    font-weight: 600;
    color: var(--gb-text-2);
  }
  .nums dd {
    margin: 0;
    font-size: 14px;
  }
  .words p {
    margin: 8px 0 0;
    overflow-wrap: anywhere;
  }
  .bills {
    margin: 0;
    padding-left: 1.1rem;
    line-height: 1.45;
  }
  .bills li {
    margin: 4px 0;
    overflow-wrap: anywhere;
  }
  .bills a {
    color: var(--gb-link);
    font-weight: 600;
  }
  .move {
    display: block;
    font-size: 12px;
  }
  .problem {
    margin: 10px 0 0;
    padding: 6px 10px;
    border-left: 3px solid var(--gb-red);
  }
  .act {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 10px;
    margin-top: 12px;
  }
  .link {
    background: none;
    border: 0;
    padding: 0;
    font: inherit;
    color: var(--gb-link);
    cursor: pointer;
    text-decoration: underline;
  }
</style>
