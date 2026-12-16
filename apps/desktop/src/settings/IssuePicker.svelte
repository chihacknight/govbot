<script lang="ts">
  // Settings > You, "Issues you care about": Govbot's issue chips plus issues in the person's own
  // words (each a tag name; the words are kept to define it). Edits `issues` and `own`; the parent saves.
  import { ISSUES, chipText, issueTag } from "../politicians/mine.ts";
  import { tick } from "svelte";

  let { issues = $bindable(), own = $bindable() }: { issues: string[]; own: Record<string, string> | undefined } = $props();

  let other = $state("");
  let box: HTMLInputElement | null = $state(null);
  function toggle(tag: string) {
    issues = issues.includes(tag) ? issues.filter((t) => t !== tag) : [...issues, tag];
  }
  /** An issue of one's own goes when turned off, and its chip with it: focus goes to the box. */
  async function drop(tag: string) {
    toggle(tag);
    await tick();
    box?.focus();
  }
  function addOther() {
    const t = issueTag(other);
    if (t && !issues.includes(t)) {
      issues = [...issues, t];
      if (!(ISSUES as readonly string[]).includes(t)) own = { ...own, [t]: other.trim().slice(0, 200) };
    }
    other = "";
  }
</script>

<div class="chips" role="group" aria-label="Issues">
  {#each ISSUES as t (t)}
    <button type="button" class="chip" aria-pressed={issues.includes(t)} onclick={() => toggle(t)}>{#if issues.includes(t)}<span aria-hidden="true">✓&nbsp;</span>{/if}{chipText(t)}</button>
  {/each}
  {#each issues.filter((t) => !(ISSUES as readonly string[]).includes(t)) as t (t)}
    <button type="button" class="chip" aria-pressed="true" onclick={() => drop(t)} title="Turning it off removes it"><span aria-hidden="true">✓&nbsp;</span>{chipText(t)}</button>
  {/each}
</div>
<form class="row" onsubmit={(e) => { e.preventDefault(); addOther(); }}>
  <input type="text" bind:this={box} bind:value={other} placeholder="Something else, e.g. renter protections" aria-label="Another issue, in your own words" />
  <button class="ghost sm" disabled={!issueTag(other)}>Add</button>
</form>

<style>
  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-bottom: 14px;
  }
  .chip {
    font: inherit;
    min-height: 44px; /* a touch target */
    padding: 6px 14px;
    border-radius: var(--gb-radius-pill);
    border: 1px solid var(--gb-border-strong);
    background: none;
    color: var(--gb-text);
    cursor: pointer;
  }
  .chip[aria-pressed="true"] {
    background: var(--gb-primary);
    border-color: var(--gb-primary);
    color: var(--gb-on-primary, #fff);
  }
  .row {
    display: flex;
    gap: 10px;
    align-items: center;
  }
  input[type="text"] {
    flex: 1;
    min-width: 0;
    font: inherit;
    font-size: 15px;
    color: var(--gb-text);
    background-color: var(--app-inset);
    border: 1px solid var(--gb-border-strong);
    border-radius: var(--gb-radius);
    padding: 0 10px;
    height: 42px;
    box-sizing: border-box;
  }
</style>
