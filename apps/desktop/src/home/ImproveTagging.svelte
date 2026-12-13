<script lang="ts">
  // Home, "How your issues are found": one "Improve tagging quality" button per issue. It puts a
  // request on the clipboard for Claude, which checks a sample of the bills, proposes better
  // keywords, measures them on bills it hadn't seen and changes nothing without a yes
  // (improveTagging.ts; the tools are in the govbot MCP server).
  import { invoke } from "@tauri-apps/api/core";
  import { chipText, MINE_KEY, readMine } from "../politicians/mine.ts";
  import { handoffLine, improvePrompt, type Preset } from "./improveTagging.ts";

  type Props = {
    /** The person's issues (issue slugs, as for the scorecards). */
    issues: string[];
    /** Their state's code and name. */
    code: string;
    stateName: string;
    /** Whether Claude Desktop or Claude Code has Govbot connected. */
    claude: boolean;
  };
  let { issues, code, stateName, claude }: Props = $props();

  let presets = $state<Preset[] | null>(null);
  let done = $state<{ slug: string; line: string } | null>(null);

  async function improve(slug: string) {
    if (presets === null) {
      try {
        presets = await invoke<Preset[]>("issue_presets");
      } catch {
        presets = []; // the request still works without the keywords: the tools show them
      }
    }
    const own = readMine(localStorage.getItem(MINE_KEY))?.own?.[slug];
    const text = improvePrompt({ slug, label: chipText(slug), state: code, stateName, preset: presets.find((p) => p.slug === slug), own });
    let copied = true;
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      copied = false;
    }
    done = { slug, line: handoffLine(copied, claude) };
  }
</script>

{#if issues.length}
  <section class="it" aria-labelledby="it-h">
    <h2 id="it-h">How your issues are found</h2>
    <p class="sub">
      Govbot finds bills on an issue mostly by its keywords. If it misses bills or picks up unrelated ones, Claude can check a
      sample, suggest better keywords and show you what would change. Nothing changes unless you say yes.
    </p>
    <ul>
      {#each issues as slug (slug)}
        <li>
          <span class="chip">{chipText(slug)}</span>
          <button class="link" type="button" onclick={() => improve(slug)} aria-label={`Improve tagging quality for ${chipText(slug)}`}>Improve tagging quality</button>
          <span class="done" role="status">{done?.slug === slug ? done.line : ""}</span>
        </li>
      {/each}
    </ul>
  </section>
{/if}

<style>
  .it {
    margin: 1.5rem 0;
  }
  h2 {
    margin: 0;
    font-size: 1.15rem;
  }
  .sub,
  .done {
    color: var(--gb-text-muted);
    font-size: 13px;
  }
  .sub {
    margin: 2px 0 10px;
    max-width: 60ch;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  li {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 10px;
    padding: 6px 0;
    border-top: 1px solid var(--gb-border);
  }
  li:first-child {
    border-top: 0;
  }
  .chip {
    font-size: 12px;
    font-weight: 600;
    padding: 2px 10px;
    border-radius: var(--gb-radius-pill);
    background: var(--gb-surface-2);
    border: 1px solid var(--gb-border);
  }
</style>
