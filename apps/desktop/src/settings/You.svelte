<script lang="ts">
  // Settings > You: the two core settings, where you live and the issues you care about, in one
  // place. For You, the Explorer and the dashboards read them from you.svelte.ts. Saving hands
  // the setup to For You, which gets the data and scores the bills (its progress shows there).
  // Forget me lives here too.
  import { chipText, ownOf, sameWhere, type Mine } from "../politicians/mine.ts";
  import { applySetup, forgetMe, you, type PendingWard } from "./you.svelte.ts";
  import WhereEditor from "./WhereEditor.svelte";
  import IssuePicker from "./IssuePicker.svelte";
  import YourIssues from "./YourIssues.svelte";
  import { untrack } from "svelte";

  type Props = {
    jurisdictions: { code: string; name: string }[];
    claude: boolean;
    /** Start the step-by-step setup (nothing is chosen yet). */
    onsetup: () => void;
    /** Go to For You, to see the new look. */
    toHome: () => void;
  };
  let { jurisdictions, claude, onsetup, toHome }: Props = $props();
  const nameOf = (code: string) => jurisdictions.find((j) => j.code === code)?.name ?? code.toUpperCase();

  // Where: the saved place with Change, or the form.
  let placeOpen = $state(false);
  let place = $state<Mine>({ state: "", lower: "", upper: "", cd: "", issues: [] });
  let pending = $state<PendingWard | null>(null);
  let ward = $state({ note: "", nearLine: false });
  let placeBlocked = $state("");
  function changePlace() {
    if (!you.mine) return;
    place = { ...you.mine };
    pending = null;
    ward = { note: you.wardNote, nearLine: you.wardNearLine };
    placeOpen = true;
  }
  const placeChanged = $derived(!!you.mine && !sameWhere(you.mine, place));
  let said = $state("");
  function savePlace() {
    if (!you.mine) return;
    const next: Mine = { ...you.mine, state: place.state, lower: place.lower, upper: place.upper, cd: place.cd, ward: place.ward };
    you.wardNote = ward.note;
    you.wardNearLine = ward.nearLine;
    placeOpen = false;
    applySetup(next, pending);
    said = "Saved where you live. For You is updating your politicians.";
  }

  // Issues: edited in place; Save hands them over.
  let issues = $state<string[]>([...(you.mine?.issues ?? [])]);
  let own = $state<Record<string, string> | undefined>(you.mine?.own ? { ...you.mine.own } : undefined);
  // A saved change (here, or a Forget me) starts the picker again from what is saved.
  const savedIssues = $derived((you.mine?.issues ?? []).join());
  $effect(() => {
    void savedIssues;
    untrack(() => {
      issues = [...(you.mine?.issues ?? [])];
      own = you.mine?.own ? { ...you.mine.own } : undefined;
    });
  });
  const issuesChanged = $derived([...issues].sort().join() !== [...(you.mine?.issues ?? [])].sort().join());
  function saveIssues() {
    if (!you.mine || !issues.length) return;
    const next: Mine = { ...you.mine, issues: [...issues], own: undefined };
    const words = ownOf({ issues, own: { ...you.mine.own, ...own } });
    if (Object.keys(words).length) next.own = words;
    applySetup(next, null);
    said = "Saved your issues. For You is finding the bills on them.";
  }

  let confirmForget = $state(false);
  function forget() {
    confirmForget = false;
    placeOpen = false;
    said = "";
    forgetMe();
  }

  const placeLine = $derived(
    you.mine
      ? [nameOf(you.mine.state), you.mine.lower && `State House ${you.mine.lower}`, you.mine.upper && `State Senate ${you.mine.upper}`, you.mine.cd && `U.S. House ${you.mine.cd}`, you.mine.ward && `Chicago ward ${you.mine.ward}`].filter(Boolean).join(" · ")
      : "",
  );
</script>

<div class="you">
  <h2 id="you-h" tabindex="-1">You</h2>
  <p class="sub">Where you live and the issues you care about. For You, Explore and your dashboards all use these two settings. Your address is never stored.</p>

  {#if you.forgetError}<p class="note error" role="alert">{you.forgetError}</p>{/if}
  {#if !you.mine}
    <p>You haven't chosen where you live or your issues yet.</p>
    <button class="primary" onclick={onsetup}>Set up where you live and your issues</button>
  {:else}
    <div class="part" role="group" aria-labelledby="you-where-h">
      <h3 id="you-where-h">Where you live</h3>
      {#if placeOpen}
        <WhereEditor {jurisdictions} bind:draft={place} bind:pending bind:ward bind:blocker={placeBlocked} saved={you.mine} startOpen={true} />
        <div class="actions">
          <button class="ghost" onclick={() => (placeOpen = false)}>Cancel</button>
          <button class="primary" disabled={!!placeBlocked || !placeChanged} aria-describedby="you-place-why" onclick={savePlace}>Save where you live</button>
        </div>
        <p class="why" id="you-place-why">{placeBlocked || (placeChanged ? "" : "No changes yet.")}</p>
      {:else}
        <p class="line"><strong>{placeLine}</strong> <button class="ghost sm" onclick={changePlace}>Change</button></p>
        {#if you.mine.ward}
          <p class="small">Chicago ward {you.mine.ward}, from the City of Chicago's ward map (<a href="https://data.cityofchicago.org/d/p293-wvbd" target="_blank" rel="noopener">source</a>), matched on this computer.{#if you.wardNearLine} Your address is close to a ward line, so check the ward on <a href="https://www.chicago.gov/city/en/depts/dgs/provdrs/ward_boundaries.html" target="_blank" rel="noopener">chicago.gov</a>.{/if}</p>
        {:else if you.wardNote}<p class="small">{you.wardNote}</p>{/if}
      {/if}
    </div>

    <div class="part" role="group" aria-labelledby="you-issues-h">
      <h3 id="you-issues-h">Issues you care about</h3>
      <p class="small">Choose a few, or add one in your own words. Govbot finds the bills about them on your computer.</p>
      <IssuePicker bind:issues bind:own />
      {#if issuesChanged}
        <div class="actions">
          <button class="ghost" onclick={() => { issues = [...(you.mine?.issues ?? [])]; own = you.mine?.own ? { ...you.mine.own } : undefined; }}>Undo</button>
          <button class="primary" disabled={!issues.length} aria-describedby="you-issues-why" onclick={saveIssues}>Save issues</button>
        </div>
        <p class="why" id="you-issues-why">{issues.length ? `Now: ${issues.map(chipText).join(", ")}` : "Choose at least one issue."}</p>
      {/if}
      <YourIssues {jurisdictions} {claude} />
    </div>

    <p class={said ? "note ok saved" : "sr"} role="status">
      {said}
      {#if said}<button class="link" onclick={toHome}>See For You</button>{/if}
    </p>

    <div class="part">
      <button class="ghost sm" onclick={() => (confirmForget = true)} aria-expanded={confirmForget}>Forget me</button>
      {#if confirmForget}
        <div class="forget" role="group" aria-label="Forget me">
          <p>
            This removes your districts, your issues and your last look from Govbot Desktop, and stops anything still running for them.
            It also takes the issues Govbot added for you out of govbot.yml in your data folder, including the words you typed for
            issues of your own. Issues that were there before stay. The lists of bills that matched them stay in the data folder,
            under the issue names.
          </p>
          <div class="row">
            <button class="primary sm" onclick={forget}>Forget me</button>
            <button class="ghost sm" onclick={() => (confirmForget = false)}>Cancel</button>
          </div>
        </div>
      {/if}
    </div>
  {/if}
</div>

<style>
  h2 {
    margin: 0 0 4px;
    font-size: 22px;
  }
  h2:focus {
    outline: none;
  }
  h3 {
    margin: 0 0 8px;
    font-size: 17px;
  }
  .sub {
    color: var(--gb-text-2);
    font-size: 14px;
    margin: 0 0 14px;
    max-width: 64ch;
  }
  .part {
    padding: 16px 0;
    border-top: 1px solid var(--gb-border);
  }
  .line {
    margin: 0;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 12px;
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 10px;
    margin-top: 14px;
  }
  .why {
    min-height: 1.4em;
    margin: 8px 0 0;
    text-align: right;
    font-size: 13px;
    color: var(--gb-text-muted);
  }
  .saved {
    margin: 4px 0 0;
  }
  .forget {
    margin-top: 12px;
  }
  .forget p {
    margin: 0 0 10px;
    font-size: 14px;
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
  }
  .link {
    font: inherit;
    background: none;
    border: none;
    padding: 0 0 0 6px;
    color: var(--gb-link, var(--gb-primary));
    text-decoration: underline;
    cursor: pointer;
  }
</style>
