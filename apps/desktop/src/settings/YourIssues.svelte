<script lang="ts">
  // Settings > You, under the issue chips: every issue the person signed up for, what it means in
  // words (its description and keywords, or their own words) and an "Improve tagging" button per issue
  // that runs Claude Code in the background, its panel below the issue (home/ImproveRun.svelte),
  // or hands the request to Claude on the clipboard (home/improve.ts). Shows the version changed on this computer
  // when there is one. Involvement only: it says what an issue is about, never a side. Follows the
  // saved setup (you.svelte.ts), so a saved change shows here at once.
  import { invoke } from "../transport.ts";
  import { improveIssue } from "../home/improve.ts";
  import ImproveRun from "../home/ImproveRun.svelte";
  import type { Preset } from "../home/improveTagging.ts";
  import { issueView, splitKeywords, TAGGING_EXPLAINED, type IssueView, type Shown } from "./yourIssues.ts";
  import { you } from "./you.svelte.ts";

  type Props = {
    /** Every jurisdiction's code and name, to name the person's state. */
    jurisdictions: { code: string; name: string }[];
    /** Whether Claude Desktop or Claude Code has Govbot connected. */
    claude: boolean;
  };
  let { jurisdictions, claude }: Props = $props();

  const code = $derived(you.mine?.state ?? "");
  const stateName = $derived(jurisdictions.find((j) => j.code === code)?.name ?? code.toUpperCase());
  // Read again only when the saved issues (or the words for them) change.
  const wanted = $derived(JSON.stringify([you.mine?.issues ?? [], you.mine?.own ?? {}]));

  let views = $state<IssueView[]>([]);
  let reading = $state(false);
  let done = $state<{ slug: string; line: string } | null>(null);
  let presets: Preset[] | null = null;

  let reads = 0;
  $effect(() => {
    const [issues, own] = JSON.parse(wanted) as [string[], Record<string, string>];
    void read(issues, own);
  });
  async function read(issues: string[], own: Record<string, string>) {
    const mine = ++reads;
    if (!issues.length) {
      views = [];
      reading = false;
      return;
    }
    reading = !views.length;
    if (!presets) {
      try {
        presets = await invoke<Preset[]>("issue_presets");
      } catch {
        // the issues still show; their keywords are in the tuning tools
      }
    }
    const got = await Promise.all(
      issues.map(async (slug) => {
        let shown: Shown = null;
        try {
          shown = await invoke<Shown>("issue_show", { slug });
        } catch {
          // not defined on this computer yet: the built-in definition or their words stand
        }
        return issueView(slug, presets?.find((p) => p.slug === slug), own[slug], shown);
      }),
    );
    if (mine !== reads) return;
    views = got;
    reading = false;
  }

  async function improve(slug: string) {
    done = { slug, line: await improveIssue({ slug, state: code, stateName, claude, here: true }) };
  }
</script>

<div class="yi">
  <h3 id="your-issues-h">How Govbot finds your issues</h3>
  <p class="sub">{TAGGING_EXPLAINED}</p>

  <p class={reading ? "sub" : "sr"} role="status">{reading ? "Reading your issues…" : ""}</p>
  {#if !reading}
    <ul>
      {#each views as v (v.slug)}
        {@const inc = splitKeywords(v.include)}
        {@const exc = splitKeywords(v.exclude)}
        <li>
          <div class="head">
            <h4>{v.label}</h4>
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
          <ImproveRun slug={v.slug} place={code} {stateName} {claude} />
        </li>
      {/each}
    </ul>
  {/if}
</div>

<style>
  h3 {
    margin: 18px 0 4px;
    font-size: 16px;
  }
  h4 {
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
</style>
