<script lang="ts">
  // Settings > You: the two core settings, where you live and the issues you care about, in one
  // place. For You, the Explorer and the dashboards read them from you.svelte.ts. Saving hands
  // the setup to For You, which gets the data and scores the bills (its progress shows there).
  // A save builds on the setup For You is still working on, if any (youFlow.ts `setupBase`), so
  // two saves in a row add up. Forget me lives here too.
  import { chipText, sameWhere, type Mine } from "../politicians/mine.ts";
  import { applySetup, forgetMe, you, type PendingWard } from "./you.svelte.ts";
  import { setupBase, withIssues, withPlace } from "./youFlow.ts";
  import WhereEditor from "./WhereEditor.svelte";
  import IssuePicker from "./IssuePicker.svelte";
  import YourIssues from "./YourIssues.svelte";
  import { tick, untrack } from "svelte";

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

  /** What is chosen: the setup being worked on, else the saved one. */
  const cur = $derived(setupBase(you.working, you.mine));

  /** Move focus once the DOM has the element (a form opened or closed under the button). */
  async function focusOn(id: string) {
    await tick();
    document.getElementById(id)?.focus();
  }

  // Where: the chosen place with Change, or the form.
  let placeOpen = $state(false);
  let place = $state<Mine>({ state: "", lower: "", upper: "", cd: "", issues: [] });
  let pending = $state<PendingWard | null>(null);
  let ward = $state({ note: "", nearLine: false });
  let placeBlocked = $state("");
  function changePlace() {
    if (!cur) return;
    place = { ...cur };
    pending = null;
    ward = { note: you.wardNote, nearLine: you.wardNearLine };
    placeOpen = true;
    void focusOn("address");
  }
  function closePlace() {
    placeOpen = false;
    void focusOn("you-place-change");
  }
  const placeChanged = $derived(!!cur && !sameWhere(cur, place));
  const placeWhy = $derived(placeBlocked || (placeChanged ? "" : "No changes yet."));
  let said = $state("");
  function savePlace() {
    if (!cur || placeWhy) return;
    you.wardNote = ward.note;
    you.wardNearLine = ward.nearLine;
    applySetup(withPlace(cur, place), pending);
    said = "Saved where you live. For You is updating your politicians.";
    closePlace();
  }

  // Issues: edited in place; Save hands them over.
  // Filled in from what is chosen by the effect below (on mount, and after every save).
  let issues = $state<string[]>([]);
  let own = $state<Record<string, string> | undefined>(undefined);
  // A saved change (here, or a Forget me) starts the picker again from what is chosen.
  const chosenIssues = $derived((cur?.issues ?? []).join());
  $effect.pre(() => {
    void chosenIssues;
    untrack(() => {
      issues = [...(cur?.issues ?? [])];
      own = cur?.own ? { ...cur.own } : undefined;
    });
  });
  const issuesChanged = $derived([...issues].sort().join() !== [...(cur?.issues ?? [])].sort().join());
  function saveIssues() {
    if (!cur || !issues.length) return;
    applySetup(withIssues(cur, issues, own), null);
    said = "Saved your issues. For You is finding the bills on them.";
    void focusOn("you-issues-h");
  }
  function undoIssues() {
    issues = [...(cur?.issues ?? [])];
    own = cur?.own ? { ...cur.own } : undefined;
    void focusOn("you-issues-h");
  }

  let confirmForget = $state(false);
  function askForget() {
    confirmForget = true;
    void focusOn("you-forget-yes");
  }
  function keep() {
    confirmForget = false;
    void focusOn("you-forget");
  }
  function forget() {
    confirmForget = false;
    placeOpen = false;
    said = "";
    forgetMe();
    void focusOn("you-setup");
  }

  const placeLine = $derived(
    cur ? [nameOf(cur.state), cur.lower && `State House ${cur.lower}`, cur.upper && `State Senate ${cur.upper}`, cur.cd && `U.S. House ${cur.cd}`, cur.ward && `Chicago ward ${cur.ward}`].filter(Boolean).join(" · ") : "",
  );
</script>

<div class="you">
  <h2 id="you-h" tabindex="-1">You</h2>
  <p class="sub">Where you live and the issues you care about. For You, Explore and your dashboards all use these two settings. Your address is never stored.</p>

  {#if you.forgetError}<p class="note error" role="alert">{you.forgetError}</p>{/if}
  {#if !cur}
    <p>You haven't chosen where you live or your issues yet.</p>
    <button class="primary" id="you-setup" onclick={onsetup}>Set up where you live and your issues</button>
  {:else}
    <div class="part" role="group" aria-labelledby="you-where-h">
      <h3 id="you-where-h" tabindex="-1">Where you live</h3>
      {#if placeOpen}
        <WhereEditor {jurisdictions} bind:draft={place} bind:pending bind:ward bind:blocker={placeBlocked} saved={cur} startOpen={true} level={4} />
        <div class="actions">
          <button class="ghost" onclick={closePlace}>Cancel</button>
          <button class="primary" aria-disabled={!!placeWhy} aria-describedby="you-place-why" onclick={savePlace}>Save where you live</button>
        </div>
        <p class="why" id="you-place-why" role="status">{placeWhy}</p>
      {:else}
        <p class="line"><strong>{placeLine}</strong> <button class="ghost sm" id="you-place-change" onclick={changePlace} aria-label="Change where you live">Change</button></p>
        {#if cur.ward}
          <p class="small">Chicago ward {cur.ward}, from the City of Chicago's ward map (<a href="https://data.cityofchicago.org/d/p293-wvbd" target="_blank" rel="noopener">source</a>), matched on this computer.{#if you.wardNearLine} Your address is close to a ward line, so check the ward on <a href="https://www.chicago.gov/city/en/depts/dgs/provdrs/ward_boundaries.html" target="_blank" rel="noopener">chicago.gov</a>.{/if}</p>
        {:else if you.wardNote}<p class="small">{you.wardNote}</p>{/if}
      {/if}
    </div>

    <div class="part" role="group" aria-labelledby="you-issues-h">
      <h3 id="you-issues-h" tabindex="-1">Issues you care about</h3>
      <p class="small">Choose a few, or add one in your own words. Govbot finds the bills about them on your computer.</p>
      <IssuePicker bind:issues bind:own />
      {#if issuesChanged}
        <div class="actions">
          <button class="ghost" onclick={undoIssues}>Undo</button>
          <button class="primary" aria-disabled={!issues.length} aria-describedby="you-issues-why" onclick={saveIssues}>Save issues</button>
        </div>
      {/if}
      <p class={issuesChanged ? "why" : "sr"} id="you-issues-why" role="status">{issuesChanged ? (issues.length ? `Now: ${issues.map(chipText).join(", ")}` : "Choose at least one issue.") : ""}</p>
      <YourIssues {jurisdictions} {claude} />
    </div>

    <p class={said ? "note ok saved" : "sr"} role="status">
      {said}
      {#if said}<button class="link" onclick={toHome}>See For You</button>{/if}
    </p>

    <div class="part">
      <button class="ghost sm" id="you-forget" onclick={askForget} aria-expanded={confirmForget}>Forget me</button>
      {#if confirmForget}
        <div class="forget" role="group" aria-label="Forget me">
          <p>
            This removes your districts, your issues and your last look from Govbot Desktop, and stops anything still running for them.
            It also takes the issues Govbot added for you out of govbot.yml in your data folder, including the words you typed for
            issues of your own. Issues that were there before stay. The lists of bills that matched them stay in the data folder,
            under the issue names.
          </p>
          <div class="row">
            <button class="primary sm" id="you-forget-yes" onclick={forget}>Forget me</button>
            <button class="ghost sm" onclick={keep}>Cancel</button>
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
  h2:focus,
  h3:focus {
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
