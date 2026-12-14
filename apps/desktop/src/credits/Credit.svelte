<script lang="ts">
  // A quiet "Powered by …" line. Links open in the system browser.
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { CREDITS, type CreditKind } from "./credits.ts";

  /** `badge`: the short, visible "Powered by X" tag; otherwise the full quiet line. */
  let { kind, badge = false }: { kind: CreditKind; badge?: boolean } = $props();
  const c = $derived(CREDITS[kind]);
</script>

{#if badge}
  <p class="credit-badge">
    {c.badge.lead}
    {#each c.links as l, i (l.url)}{#if i === 1}{" ("}{/if}<button class="credit-link" type="button" onclick={() => openUrl(l.url)}>{i === 0 && c.badge.text ? c.badge.text : l.text}</button>{#if i === 1}{")"}{/if}{/each}
  </p>
{:else}
<p class="credit">
  {c.lead}
  {#each c.links as l, i (l.url)}{#if i === 1}{" ("}{/if}<button class="credit-link" type="button" onclick={() => openUrl(l.url)}>{l.text}</button>{#if i === 1}{")"}{/if}{/each}{#if c.tail}{": "}{c.tail}{/if}
</p>
{/if}

<style>
  .credit-badge {
    display: block;
    width: fit-content;
    max-width: 100%;
    margin: 6px 0 0;
    padding: 3px 10px;
    border: 1px solid var(--gb-border, currentColor);
    border-radius: 14px;
    font-size: 13px;
    font-weight: 600;
    line-height: 1.5;
    color: var(--gb-text, inherit);
    background: var(--gb-surface, transparent);
  }
  .credit-badge .credit-link {
    color: var(--gb-link, inherit);
  }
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
