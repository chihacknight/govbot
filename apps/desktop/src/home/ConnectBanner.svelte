<script lang="ts">
  import { tick } from "svelte";
  // A slim bar on Home: Claude isn't connected yet. "Connect" goes to Settings, where the
  // client cards are. It hides once Claude is connected, and can be dismissed for good.
  const KEY = "govbot-connect-banner-dismissed";
  type Props = { connected: boolean; onconnect: () => void };
  let { connected, onconnect }: Props = $props();
  let dismissed = $state(localStorage.getItem(KEY) === "1");
  let bar: HTMLElement | null = $state(null);
  async function dismiss() {
    // The bar (and the focused button) goes away: focus moves on to the page's own heading.
    const page = bar?.parentElement;
    dismissed = true;
    localStorage.setItem(KEY, "1");
    await tick();
    page?.querySelector<HTMLElement>("h1[tabindex], h2[tabindex]")?.focus();
  }
</script>

{#if !connected && !dismissed}
  <div class="banner" role="region" aria-label="Connect Claude" bind:this={bar}>
    <span>Claude isn't connected yet. Connect it to ask about this data in a chat.</span>
    <span class="acts">
      <button class="primary sm" onclick={onconnect}>Connect</button>
      <button class="ghost sm" onclick={dismiss} aria-label="Dismiss the Connect Claude bar">Dismiss</button>
    </span>
  </div>
{/if}

<style>
  .banner {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 0.5rem 1rem;
    padding: 0.5rem 0.9rem;
    margin-bottom: 1rem;
    border: 1px solid var(--border, #d0d7de);
    border-radius: 8px;
    background: var(--surface-2, rgba(127, 127, 127, 0.08));
    font-size: 0.92rem;
  }
  .acts {
    display: flex;
    gap: 0.4rem;
  }
</style>
