<script module lang="ts">
  // Only one reason is open at a time, across every badge.
  const shown = $state({ id: "" });
</script>

<script lang="ts">
  import { keepInView } from "../keepInView";
  // "Draft" beside a dashboard's tab name until `govbot dash check` passes (no errors; warnings
  // don't count). Checks on mount and again each time the folder watch says the dashboard's
  // files changed (dashboard-changed). The badge is a button: pressing it shows why, so the
  // reason reaches keyboard, touch and screen reader users alike. Mount it beside the tab's own
  // button, never inside it (a button in a button, and its clicks would reach the tab).
  import { onMount } from "svelte";
  import { checkDashboard, onDashboardChanged, type Check } from "./watch.ts";
  import { draftReason } from "./create.ts";

  let { id, name = "" }: { id: string; name?: string } = $props();

  let check = $state<Check | null>(null);
  const open = $derived(shown.id === id);
  function setOpen(on: boolean) {
    if (on) shown.id = id;
    else if (shown.id === id) shown.id = "";
  }
  let root = $state<HTMLSpanElement | null>(null);
  // A click anywhere else closes the reason, so it never sits over another menu.
  function outside(e: PointerEvent) {
    if (open && root && !root.contains(e.target as Node)) setOpen(false);
  }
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

<svelte:window onpointerdown={outside} />

{#if check !== null && why}
  <!-- svelte-ignore a11y_no_static_element_interactions (Escape from the badge button bubbles here) -->
  <span class="draft-badge" bind:this={root} onkeydown={(e) => { if (e.key === "Escape" && open) { setOpen(false); e.stopPropagation(); } }} onfocusout={(e) => { if (open && root && !root.contains(e.relatedTarget as Node | null)) setOpen(false); }}>
    <button type="button" class="draft" aria-expanded={open} aria-controls={reasonId} aria-label={name ? `${name}: draft. Why?` : undefined} onclick={() => setOpen(!open)}>Draft</button>
    <span id={reasonId} class="why" hidden={!open} use:keepInView={open}>{why}</span>
    <!-- Always in the page, so the reason is read out when it opens. -->
    <span class="sr" role="status">{open ? why : ""}</span>
  </span>
{/if}

<style>
  .sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
    white-space: nowrap;
  }
  .draft-badge {
    position: relative;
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
  /* A popover under the badge, so the reason never stretches the tab bar. */
  .why {
    position: absolute;
    top: calc(100% + 6px);
    left: 0;
    z-index: 30;
    width: max-content;
    max-width: 260px;
    padding: 8px 10px;
    font-size: 13px;
    line-height: 1.4;
    white-space: normal;
    color: var(--gb-text);
    background: var(--app-pane, var(--gb-surface));
    border: 1px solid var(--gb-border);
    border-radius: 10px;
    box-shadow: var(--app-lift);
  }
  .why[hidden] {
    display: none;
  }
</style>
