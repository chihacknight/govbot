<script lang="ts">
  // A quiet "Powered by …" line. Links open in the system browser.
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { CREDITS, type CreditKind } from "./credits.ts";
  import openstates from "./logos/openstates.png";
  import datamade from "./logos/datamade.png";
  import fec from "./logos/fec.svg";

  // Each source's own logo, shown beside its name. DataMade's is a wordmark, so it stands in
  // for the name (the name stays as alt text for screen readers).
  const LOGOS: Record<string, { src: string; wordmark?: boolean }> = {
    "https://openstates.org": { src: openstates },
    "https://datamade.us": { src: datamade, wordmark: true },
    "https://www.fec.gov": { src: fec },
  };

  /** `badge`: the short, visible "Powered by X" tag; otherwise the full quiet line. */
  /** `logo`: show each source's own logo (only the Settings data list asks for it). */
  let { kind, badge = false, logo: withLogo = false }: { kind: CreditKind; badge?: boolean; logo?: boolean } = $props();
  const c = $derived(CREDITS[kind]);
</script>

{#snippet named(l: { url: string }, text: string)}
  {@const logo = withLogo ? LOGOS[l.url] : undefined}
  {#if logo?.wordmark}<img class="logo wordmark" src={logo.src} alt={text} />{:else}{#if logo}<img class="logo" src={logo.src} alt="" />{/if}{text}{/if}
{/snippet}

{#if badge}
  <p class="credit-badge">
    {c.badge.lead}
    {#each c.links as l, i (l.url)}{#if i === 1}{" ("}{/if}<button class="credit-link" type="button" onclick={() => openUrl(l.url)}>{@render named(l, i === 0 && c.badge.text ? c.badge.text : l.text)}</button>{#if i === 1}{")"}{/if}{/each}
  </p>
{:else}
<p class="credit">
  {c.lead}
  {#each c.links as l, i (l.url)}{#if i === 1}{" ("}{/if}<button class="credit-link" type="button" onclick={() => openUrl(l.url)}>{@render named(l, l.text)}</button>{#if i === 1}{")"}{/if}{/each}{#if c.tail}{": "}{c.tail}{/if}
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
  .logo {
    height: 1.35em;
    width: auto;
    margin-right: 0.3em;
    vertical-align: -0.35em;
    border-radius: 3px;
  }
  .logo.wordmark {
    height: 1.15em;
    margin-right: 0;
    vertical-align: -0.25em;
    /* A light chip so the red wordmark reads in dark mode too. */
    background: #fff;
    padding: 1px 4px;
  }
  .credit-badge .logo {
    height: 1.6em;
    vertical-align: -0.45em;
  }
  .credit-badge .logo.wordmark {
    height: 1.3em;
    vertical-align: -0.3em;
  }
  .credit-link:focus-visible {
    outline: 2px solid currentColor;
    outline-offset: 2px;
    border-radius: 2px;
  }
</style>
