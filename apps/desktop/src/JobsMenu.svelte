<script lang="ts">
  // The header's "2 running": every job the app is doing (or just did), with its step and
  // counts, Cancel while it runs and Retry when it failed. Choosing a job goes to its tab.
  // Hidden when nothing runs or failed in the last hour.
  import { allJobs, cancelJob, canRetry, jobs, retryJob, startJobs } from "./jobs.svelte.ts";
  import { canCancel, headerLabel, jobLine, latestByKey, live, ordered, type Job } from "./jobs.ts";

  let { go }: { go: (tab: Job["tab"]) => void } = $props();

  startJobs();
  const list = $derived(ordered(latestByKey(allJobs())).slice(0, 12));
  const label = $derived(headerLabel(allJobs()));
  let open = $state(false);
  let box: HTMLElement | null = $state(null);
  $effect(() => {
    if (!open) return;
    const away = (e: PointerEvent) => {
      if (box && !box.contains(e.target as Node)) open = false;
    };
    const esc = (e: KeyboardEvent) => {
      if (e.key === "Escape") open = false;
    };
    document.addEventListener("pointerdown", away);
    document.addEventListener("keydown", esc);
    return () => {
      document.removeEventListener("pointerdown", away);
      document.removeEventListener("keydown", esc);
    };
  });
</script>

{#if label}
  <div class="jobs" bind:this={box}>
    <button class="jobs-btn" class:failed={/failed/.test(label)} type="button" aria-expanded={open} aria-controls="jobs-list" onclick={() => (open = !open)}>
      {#if /running/.test(label)}<span class="dot" aria-hidden="true"></span>{/if}{label}
    </button>
    {#if open}
      <div id="jobs-list" class="panel" role="region" aria-label="What Govbot is doing">
        <ul>
          {#each list as j (j.id)}
            <li class={j.state}>
              <button class="what" type="button" onclick={() => { open = false; go(j.tab); }}>
                <span class="title">{j.title}</span>
                <span class="line">{jobLine(j, jobs.left[j.id] ?? null)}</span>
                {#if live(j) && j.counts?.total}
                  <span class="bar" aria-hidden="true"><span style:width={`${Math.min(100, (j.counts.done / j.counts.total) * 100)}%`}></span></span>
                {/if}
              </button>
              {#if canCancel(j)}
                <button class="act" type="button" onclick={() => cancelJob(j.id)} aria-label={`Cancel: ${j.title}`}>Cancel</button>
              {:else if (j.state === "failed" || j.state === "cancelled") && canRetry(j)}
                <button class="act" type="button" onclick={() => retryJob(j)} aria-label={`Retry: ${j.title}`}>Retry</button>
              {/if}
            </li>
          {/each}
        </ul>
      </div>
    {/if}
  </div>
{/if}

<style>
  .jobs {
    position: relative;
  }
  .jobs-btn {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    white-space: nowrap;
  }
  .jobs-btn.failed {
    color: var(--gb-danger);
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--gb-primary);
    animation: pulse 1.4s ease-in-out infinite;
  }
  @keyframes pulse {
    50% {
      opacity: 0.35;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .dot {
      animation: none;
    }
  }
  .panel {
    position: absolute;
    right: 0;
    top: calc(100% + 8px);
    width: 360px;
    max-height: 70vh;
    overflow: auto;
    z-index: 30;
    background: var(--gb-surface);
    border: 1px solid var(--gb-border);
    border-radius: 12px;
    box-shadow: 0 10px 30px rgb(0 0 0 / 0.18);
    padding: 6px;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  li {
    display: flex;
    gap: 6px;
    align-items: flex-start;
    padding: 4px;
    border-radius: 8px;
  }
  .what {
    flex: 1;
    text-align: left;
    background: none;
    border: 0;
    padding: 6px;
    border-radius: 8px;
    display: grid;
    gap: 2px;
    cursor: pointer;
    color: inherit;
  }
  .what:hover,
  .what:focus-visible {
    background: var(--gb-hover);
  }
  .title {
    font-weight: 600;
    font-size: 14px;
  }
  .line {
    font-size: 13px;
    color: var(--gb-text-2);
    font-variant-numeric: tabular-nums;
  }
  .failed .line {
    color: var(--gb-danger);
  }
  .bar {
    height: 4px;
    border-radius: 2px;
    background: var(--gb-hover);
    overflow: hidden;
    margin-top: 3px;
  }
  .bar span {
    display: block;
    height: 100%;
    background: var(--gb-primary);
    transition: width 1s linear;
  }
  @media (prefers-reduced-motion: reduce) {
    .bar span {
      transition: none;
    }
  }
  .act {
    font-size: 13px;
    padding: 4px 10px;
    margin-top: 6px;
  }
</style>
