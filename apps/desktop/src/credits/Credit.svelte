<script lang="ts">
  // A quiet "Powered by …" line. Links open in the system browser.
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { CREDITS, type CreditKind } from "./credits.ts";

  let { kind }: { kind: CreditKind } = $props();
  const c = $derived(CREDITS[kind]);
</script>

<p class="credit">
  {c.lead}
  {#each c.links as l, i (l.url)}{#if i === 1}{" ("}{/if}<button class="credit-link" type="button" onclick={() => openUrl(l.url)}>{l.text}</button>{#if i === 1}{")"}{/if}{/each}{#if c.tail}{": "}{c.tail}{/if}
</p>

<style>
  .credit {
    margin: 8px 0 0;
    font-size: 12.5px;
    line-height: 1.5;
    color: var(--gb-text, inherit);
  }
  .credit-link {
    all: unset;
    cursor: pointer;
    text-decoration: underline;
    text-underline-offset: 2px;
    color: inherit;
  }
  .credit-link:focus-visible {
    outline: 2px solid currentColor;
    outline-offset: 2px;
    border-radius: 2px;
  }
</style>
