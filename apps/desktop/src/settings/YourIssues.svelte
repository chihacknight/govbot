<script lang="ts">
  // Settings, "Your issues": every issue the person signed up for, what it means in words
  // (its description and keywords, or their own words) and an "Improve tagging" button per issue
  // that runs Claude Code in the background, its panel below the issue (home/ImproveRun.svelte), or
  // hands the request to Claude on the clipboard (home/improve.ts). Shows the version changed on this computer
  // when there is one. Involvement only: it says what an issue is about, never a side.
  import { invoke } from "../transport.ts";
  import { onMount } from "svelte";
  import { MINE_KEY } from "../politicians/mine.ts";
  import { improveIssue } from "../home/improve.ts";
  import ImproveRun from "../home/ImproveRun.svelte";
  import type { Preset } from "../home/improveTagging.ts";
  import { issueView, NO_ISSUES, savedIssues, splitKeywords, TAGGING_EXPLAINED, type IssueView, type Shown } from "./yourIssues.ts";

  type Props = {
    /** Every jurisdiction's code and name, to name the person's state. */
    jurisdictions: { code: string; name: string }[];
    /** Whether Claude Desktop or Claude Code has Govbot connected. */
    claude: boolean;
    /** Takes the person to Home, where issues are picked. */
    toHome: () => void;
  };
  let { jurisdictions, claude, toHome }: Props = $props();

  const saved = savedIssues(localStorage.getItem(MINE_KEY));
  const code = saved?.state ?? "";
  const stateName = $derived(jurisdictions.find((j) => j.code === code)?.name ?? code.toUpperCase());

  let views = $state<IssueView[]>([]);
  let reading = $state(!!saved?.issues.length);
  let done = $state<{ slug: string; line: string } | null>(null);

  onMount(async () => {
    if (!saved?.issues.length) return;
    let presets: Preset[] = [];
    try {
      presets = await invoke<Preset[]>("issue_presets");
    } catch {
      // the issues still show; their keywords are in the tuning tools
    }
    views = await Promise.all(
      saved.issues.map(async (slug) => {
        let shown: Shown = null;
        try {
          shown = await invoke<Shown>("issue_show", { slug });
        } catch {
          // not defined on this computer yet: the built-in definition or their words stand
        }
        return issueView(slug, presets.find((p) => p.slug === slug), saved.own[slug], shown);
      }),
    );
    reading = false;
  });

  async function improve(slug: string) {
    done = { slug, line: await improveIssue({ slug, state: code, stateName, claude, here: true }) };
  }
</script>

<div class="yi">
  <h2 id="your-issues-h">Your issues</h2>
  <p class="sub">{TAGGING_EXPLAINED}</p>

  {#if !saved?.issues.length}
    <p class="empty">
      {NO_ISSUES}
      <button class="link" type="button" onclick={toHome}>Go to For You</button>
    </p>
  {:else if reading}
    <p class="sub" role="status">Reading your issues…</p>
  {:else}
    <ul>
      {#each views as v (v.slug)}
        {@const inc = splitKeywords(v.include)}
        {@const exc = splitKeywords(v.exclude)}
        <li>
          <div class="head">
            <h3>{v.label}</h3>
            {#if v.tuned}<span class="tuned">Changed on this computer</span>{/if}
          </div>
          {#if v.kind === "own"}
            <p class="row"><span class="k">In your words</span> “{v.own}”</p>
          {/if}
          {#if v.description}<p class="row"><span class="k">About</span> {v.description}</p>{/if}
          <p class="row">
            <span class="k">Looks for</span>
            {#if v.include.length}
              {inc.head.join(", ")}{#if inc.rest.length}<details><summary>Show {inc.rest.length} more</summary>{inc.rest.join(", ")}</details>{/if}
            {:else}
              Its keywords are shown by the tuning tools in Claude.
            {/if}
          </p>
          {#if v.exclude.length}
            <p class="row">
              <span class="k">Skips bills whose title has</span>
              {exc.head.join(", ")}{#if exc.rest.length}<details><summary>Show {exc.rest.length} more</summary>{exc.rest.join(", ")}</details>{/if}
            </p>
          {/if}
          {#if v.threshold !== null}<p class="row"><span class="k">Threshold</span> {v.threshold}</p>{/if}
          <div class="act">
            <button class="ghost sm" type="button" onclick={() => improve(v.slug)} aria-label={`Improve tagging for ${v.label}`}>Improve tagging</button>
            <span class="done" role="status">{done?.slug === v.slug ? done.line : ""}</span>
          </div>
          <ImproveRun slug={v.slug} state={code} {stateName} {claude} />
        </li>
      {/each}
    </ul>
  {/if}
</div>

<style>
  h2 {
    margin: 0 0 4px;
    font-size: 20px;
  }
  h3 {
    margin: 0;
    font-size: 15px;
  }
  .sub,
  .done {
    color: var(--gb-text-2);
    font-size: 13px;
  }
  .sub {
    margin: 0 0 12px;
    max-width: 64ch;
  }
  .empty {
    margin: 0;
    font-size: 14px;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  li {
    padding: 12px 0;
    border-top: 1px solid var(--gb-border);
  }
  li:first-child {
    border-top: 0;
  }
  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  .tuned {
    font-size: 12px;
    font-weight: 600;
    padding: 1px 8px;
    border-radius: var(--gb-radius-pill);
    border: 1px solid var(--gb-border-strong);
    background: var(--gb-surface-2);
  }
  .row {
    margin: 6px 0 0;
    font-size: 13px;
    line-height: 1.45;
    max-width: 80ch;
    overflow-wrap: anywhere;
  }
  .k {
    display: block;
    font-size: 12px;
    font-weight: 600;
    color: var(--gb-text-2);
  }
  details {
    margin-top: 4px;
  }
  summary {
    cursor: pointer;
    color: var(--gb-link);
  }
  .act {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px;
    margin-top: 10px;
  }
  .link {
    background: none;
    border: 0;
    padding: 0;
    font: inherit;
    color: var(--gb-link);
    cursor: pointer;
    text-decoration: underline;
  }
</style>
