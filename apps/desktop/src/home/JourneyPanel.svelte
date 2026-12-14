<script lang="ts">
  // Where Home's journey is: every step with ✓ / now / next, and on the step running now what
  // it's doing, real counts, percent when known, time so far and a rough time left; what can
  // be done meanwhile; on failure, why and Retry. Hidden once every step is done.
  import { allJobs, canRetry, jobs, retryJob, startJobs } from "../jobs.svelte.ts";
  import { currentStep, facts, position, duration, meanwhileLine, stepFromJobs, type StepDef } from "./journey.ts";

  let {
    title = "Getting your politicians ready",
    defs,
    readyAfter = "",
    ready = "",
  }: {
    title?: string;
    /** The whole path, in order. */
    defs: StepDef[];
    /** Once this step is done, `ready` says what can be done while the rest runs. */
    readyAfter?: string;
    ready?: string;
  } = $props();

  startJobs();
  const journey = $derived.by(() => {
    const all = allJobs();
    const steps = defs.map((d) => stepFromJobs(d, all, jobs.left));
    return { steps, meanwhile: meanwhileLine(steps, readyAfter, ready) };
  });

  let now = $state(Date.now());
  const busy = $derived(journey.steps.some((s) => s.state === "current"));
  $effect(() => {
    if (!busy) return;
    const t = setInterval(() => (now = Date.now()), 1000);
    return () => clearInterval(t);
  });

  const open = $derived(journey.steps.some((s) => s.state === "current" || s.state === "failed" || s.state === "next"));
  const cur = $derived(currentStep(journey.steps));
  const since = $derived(Math.min(...journey.steps.map((s) => s.startedAt ?? Infinity)));
</script>

{#if open}
  <section class="journey" aria-labelledby="journey-h">
    <header>
      <h2 id="journey-h">{title}</h2>
      <p class="where">
        {[cur ? position(journey.steps, cur) : "", Number.isFinite(since) ? `${duration((now - since) / 1000)} so far` : ""].filter(Boolean).join(" · ")}
      </p>
    </header>
    <ol>
      {#each journey.steps.filter((s) => s.state !== "skipped") as s, i (s.id)}
        {@const f = facts(s, now)}
        <li class={s.state} aria-current={s.state === "current" ? "step" : undefined}>
          <span class="mark" aria-hidden="true">
            {#if s.state === "done"}✓{:else if s.state === "failed"}!{:else}{i + 1}{/if}
          </span>
          <div class="body">
            <p class="label">
              {s.label}{#if s.part && s.state !== "next"}<span class="part">{` (${s.part})`}</span>{/if}
              <span class="sr">{s.state === "done" ? ", done" : s.state === "current" ? ", in progress" : s.state === "failed" ? ", failed" : ", next"}</span>
              {#if s.state === "done" && s.note}<span class="aside">{` · ${s.note}`}</span>{/if}
            </p>
            {#if s.state === "current"}
              <p class="doing">{s.doing ?? "Starting"}…</p>
              {#if f.percent !== null}
                <div class="bar" role="progressbar" aria-valuemin="0" aria-valuemax="100" aria-valuenow={f.percent} aria-label={s.label}>
                  <span style:width={`${f.percent}%`}></span>
                </div>
              {/if}
              <p class="facts">
                {[f.counts, f.percent !== null ? `${f.percent}%` : "", f.mb, f.elapsed ? `${f.elapsed} so far` : "", f.left].filter(Boolean).join(" · ")}
              </p>
            {:else if s.state === "failed"}
              <p class="error" role="alert">{s.error}</p>
              {#if s.detail}<details class="detail"><summary>Details</summary><p>{s.detail}</p></details>{/if}
              {#if s.job && canRetry(s.job)}<button type="button" class="retry" onclick={() => s.job && retryJob(s.job)}>Retry this step</button>{/if}
            {/if}
          </div>
        </li>
      {/each}
    </ol>
    {#if journey.meanwhile}<p class="meanwhile">{journey.meanwhile}</p>{/if}
  </section>
{/if}

<style>
  .detail { margin: 4px 0 0; font-size: 13px; color: var(--gb-text-2); }
  .detail summary { cursor: pointer; }
  .detail summary:focus-visible { outline: 2px solid var(--gb-primary); outline-offset: 2px; }
  .detail p { margin: 4px 0 0; overflow-wrap: anywhere; }
  .journey {
    border: 1px solid var(--gb-border);
    border-radius: 14px;
    padding: 16px 18px;
    margin: 0 0 16px;
    background: var(--gb-surface, transparent);
  }
  header {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    gap: 12px;
    flex-wrap: wrap;
  }
  h2 {
    font-size: 17px;
    margin: 0;
  }
  .where {
    margin: 0;
    font-size: 13px;
    color: var(--gb-text-2);
  }
  ol {
    list-style: none;
    margin: 12px 0 0;
    padding: 0;
    display: grid;
    gap: 10px;
  }
  li {
    display: grid;
    grid-template-columns: 26px 1fr;
    gap: 10px;
    align-items: start;
  }
  .mark {
    width: 24px;
    height: 24px;
    border-radius: 50%;
    display: grid;
    place-items: center;
    font-size: 13px;
    font-weight: 700;
    border: 1.5px solid var(--gb-border);
    color: var(--gb-text-2);
  }
  .done .mark {
    background: var(--gb-primary);
    border-color: var(--gb-primary);
    color: var(--gb-on-primary, #fff);
  }
  .current .mark {
    border-color: var(--gb-primary);
    color: var(--gb-primary);
    box-shadow: 0 0 0 3px color-mix(in srgb, var(--gb-primary) 25%, transparent);
  }
  .failed .mark {
    border-color: var(--gb-danger, #c0392b);
    color: var(--gb-danger, #c0392b);
  }
  .body p {
    margin: 0;
  }
  .label {
    font-size: 14px;
    line-height: 24px;
  }
  .next .label {
    color: var(--gb-text-2);
  }
  .current .label {
    font-weight: 700;
  }
  .part,
  .aside {
    font-weight: 400;
    color: var(--gb-text-2);
  }
  .doing {
    font-size: 14px;
  }
  .bar {
    height: 6px;
    border-radius: 3px;
    background: var(--gb-hover);
    margin: 6px 0 4px;
    overflow: hidden;
    max-width: 420px;
  }
  .bar span {
    display: block;
    height: 100%;
    background: var(--gb-primary);
    transition: width 1s linear;
  }
  .facts {
    font-size: 13px;
    color: var(--gb-text-2);
    font-variant-numeric: tabular-nums;
  }
  .error {
    font-size: 14px;
    color: var(--gb-danger, #c0392b);
  }
  .retry {
    margin-top: 6px;
  }
  .meanwhile {
    margin: 12px 0 0;
    padding-top: 10px;
    border-top: 1px solid var(--gb-border);
    font-size: 14px;
  }
  .sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
  }
  @media (prefers-reduced-motion: reduce) {
    .bar span {
      transition: none;
    }
  }
</style>
