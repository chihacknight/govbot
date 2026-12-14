<script lang="ts">
  // "Draft" beside a dashboard's tab name until `govbot dash check` passes (no errors; warnings
  // don't count). Checks on mount and again each time the folder watch says the dashboard's
  // files changed (dashboard-changed). The badge is a button: pressing it shows why, so the
  // reason reaches keyboard, touch and screen reader users alike. Mount it beside the tab's own
  // button, never inside it (a button in a button, and its clicks would reach the tab).
  import { onMount } from "svelte";
  import { checkDashboard, onDashboardChanged, type Check } from "./watch.ts";
  import { draftReason } from "./create.ts";

  let { id }: { id: string } = $props();

  let check = $state<Check | null>(null);
  let open = $state(false);
  // Only the newest check's answer is shown when saves come quickly.
  let latest = 0;

  async function run() {
    const mine = ++latest;
    let answer: Check;
    try {
      answer = await checkDashboard(id);
    } catch (e) {
      answer = { ran: false, ok: false, errors: 0, warnings: 0, findings: [], message: String(e) };
    }
    if (mine === latest) check = answer;
  }

  onMount(() => {
    void run();
    return onDashboardChanged((changed) => {
      if (changed === id) void run();
    });
  });

  const why = $derived(check === null ? "" : draftReason(check));
  const reasonId = $derived(`draft-why-${id}`);
</script>

{#if check !== null && why}
  <span class="draft-badge">
    <button type="button" class="draft" aria-expanded={open} aria-controls={reasonId} onclick={() => (open = !open)}>Draft</button>
    <span id={reasonId} class="why" hidden={!open}>{why}</span>
  </span>
{/if}

<style>
  .draft-badge {
    display: inline-flex;
    align-items: center;
  }
  .draft {
    margin-left: 6px;
    min-height: 24px;
    padding: 0 8px;
    font: inherit;
    font-size: 12px;
    background: none;
    border: 1px solid var(--gb-border-strong);
    border-radius: 999px;
    color: var(--gb-text-2);
    cursor: pointer;
  }
  .draft:focus-visible {
    outline: 2px solid currentColor;
    outline-offset: 2px;
  }
  .why {
    margin-left: 6px;
    font-size: 12px;
    color: var(--gb-text-2);
  }
</style>
