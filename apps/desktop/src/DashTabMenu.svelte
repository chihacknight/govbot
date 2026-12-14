<script lang="ts">
  import { keepInView } from "./keepInView";
  // The small menu on an installed dashboard's tab: Reload, Open folder, Check sources, Remove.
  // A button that opens a list; arrows move, Escape closes and gives focus back, a click outside closes.
  import { tick } from "svelte";
  import { menuMove } from "./dashboards";

  let { name, onpick }: { name: string; onpick: (action: "remove" | "reload" | "folder" | "check") => void } = $props();
  const items = [
    { action: "reload", label: "Reload" },
    { action: "folder", label: "Open folder" },
    { action: "check", label: "Check sources" },
    { action: "remove", label: "Remove" },
  ] as const;

  let open = $state(false);
  let root = $state<HTMLSpanElement | null>(null);
  let trigger = $state<HTMLButtonElement | null>(null);
  let els = $state<HTMLButtonElement[]>([]);

  async function show() {
    open = true;
    await tick();
    els[0]?.focus();
  }
  function close(back: boolean) {
    open = false;
    if (back) trigger?.focus();
  }
  function onkey(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      close(true);
      return;
    }
    if (e.key === "Tab") {
      close(true); // focus goes back to the button, then Tab carries on from there
      return;
    }
    const to = menuMove(e.key, els.indexOf(document.activeElement as HTMLButtonElement), items.length);
    if (to !== null) {
      e.preventDefault();
      els[to]?.focus();
    }
  }
  function outside(e: PointerEvent) {
    if (open && root && !root.contains(e.target as Node)) open = false;
  }
</script>

<svelte:window onpointerdown={outside} />

<span class="dtm" bind:this={root}>
  <button
    bind:this={trigger}
    class="more"
    aria-haspopup="menu"
    aria-expanded={open}
    aria-label={`${name} options`}
    onclick={() => (open ? close(false) : show())}
    onkeydown={(e) => { if (!open && e.key === "ArrowDown") { e.preventDefault(); void show(); } }}
  >
    <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true"><circle cx="3" cy="8" r="1.4" fill="currentColor"/><circle cx="8" cy="8" r="1.4" fill="currentColor"/><circle cx="13" cy="8" r="1.4" fill="currentColor"/></svg>
  </button>
  {#if open}
    <div use:keepInView class="menu" role="menu" aria-label={`${name} options`} tabindex="-1" onkeydown={onkey}>
      {#each items as it, i}
        <button role="menuitem" bind:this={els[i]} onclick={() => { close(true); onpick(it.action); }}>{it.label}</button>
      {/each}
    </div>
  {/if}
</span>

<style>
  .dtm { position: relative; display: inline-flex; }
  .more {
    display: inline-grid; place-items: center;
    width: 24px; height: 24px; margin-left: -6px;
    color: var(--gb-text-muted); background: none; border: none; border-radius: 999px; cursor: pointer;
  }
  .more:focus-visible { outline: 2px solid var(--gb-primary); outline-offset: 1px; }
  .more:hover, .more[aria-expanded="true"] { color: var(--gb-text); background: var(--app-pane); }
  .menu {
    position: absolute; top: calc(100% + 6px); left: 0; z-index: 30; min-width: 150px;
    display: flex; flex-direction: column; padding: 4px;
    background: var(--app-pane); border: 1px solid var(--gb-border); border-radius: 10px; box-shadow: var(--app-lift);
  }
  .menu button {
    font: inherit; font-size: 14px; text-align: left; color: var(--gb-text);
    background: none; border: none; border-radius: 6px; padding: 7px 10px; cursor: pointer;
  }
  .menu button:hover, .menu button:focus-visible { background: var(--app-inset); }
  .menu button:focus-visible { outline: 2px solid var(--gb-primary); outline-offset: -2px; }
</style>
