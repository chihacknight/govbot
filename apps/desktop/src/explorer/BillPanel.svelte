<script lang="ts">
  // The bill panel: one bill in full, opened from a row of the Explorer's table. It reads
  // `govbot query bill` (the query_bill command): status, sponsors, actions, roll-call
  // votes, bill text, sources, and where the bill is on this computer. Escape closes it and
  // Tab stays inside it; the Explorer puts focus back on the row that opened it.
  import Credit from "../credits/Credit.svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { openUrl, revealItemInDir } from "@tauri-apps/plugin-opener";
  import { revealLabel } from "../platform";
  import { onMount, tick } from "svelte";
  import { loadRoster, type Loaded as RosterLoaded } from "./rosterStore.ts";
  import { matchSponsor, partyShort, rosterCode, seatLabel } from "./people.ts";
  import { chamberLabel, formatDay, localToday } from "./explorer.ts";
  import type { BillRef } from "./explorer.ts";
  import { billLink } from "./deepLink.ts";
  import {
    stageLabels,
    stageIndex,
    becameLaw,
    latestAction,
    newestFirst,
    sponsorGroups,
    docLinks,
    sourceLinks,
    countSummary,
    votersByOption,
    votesNewestFirst,
    citationLine,
    hostOf,
    tallyDisagreement,
    summaryDetails,
    type BillDetail,
  } from "./billPanel.ts";

  type Props = { bill: BillRef; onclose: () => void };
  let { bill, onclose }: Props = $props();
  // Unique per panel: a link can open one while the Explorer's own is still in the page.
  const uid = $props.id();
  const titleId = `bill-title-${uid}`;

  let detail = $state<BillDetail | null>(null);
  let error = $state("");
  let loading = $state(true);
  let showAllActions = $state(false);
  // The state's roster, when it was downloaded: sponsors it can place get a party chip.
  let roster = $state<RosterLoaded | null>(null);
  let panel: HTMLElement;
  let closeButton: HTMLButtonElement;
  const ACTIONS_SHOWN = 8;

  async function load() {
    loading = true;
    error = "";
    try {
      detail = JSON.parse(
        await invoke<string>("query_bill", { state: bill.state, session: bill.session, bill: bill.bill }),
      ) as BillDetail;
    } catch (e) {
      detail = null;
      error = String(e);
    } finally {
      loading = false;
    }
  }

  onMount(() => {
    load();
    const rc = rosterCode(bill.state);
    if (rc) loadRoster(rc).then((r) => (roster = r.kind === "ok" ? r.loaded : null));
    tick().then(() => closeButton?.focus());
  });

  const b = $derived(detail?.bill);
  const actions = $derived(newestFirst(b?.actions));
  const today = localToday();
  // The row's latest action when the panel was opened from one (the table and the panel then
  // agree); else the newest action up to today. Future-dated actions don't move the stage.
  const last = $derived(
    bill.latest_action
      ? { date: bill.latest_action, description: bill.latest_action_desc }
      : latestAction(b?.actions, today),
  );
  const stage = $derived(stageIndex(b?.actions, today, b?.chamber));
  const stages = $derived(stageLabels(b?.chamber, bill.state));
  const sponsors = $derived(sponsorGroups(b?.sponsorships));
  const text = $derived([...docLinks(b?.versions), ...docLinks(b?.documents)]);
  const sources = $derived(sourceLinks(b?.sources, b?.citation?.source_url));
  const votes = $derived(votesNewestFirst(detail?.votes));
  const cite = $derived(citationLine(b?.citation, b?.citation?.commit));

  const placed = (name: string) => (roster ? matchSponsor(roster.index, name) : null);
  const open = (e: Event, url: string) => {
    e.preventDefault();
    openUrl(url).catch(() => {});
  };

  // "Copy link": a govbot:// link that opens this bill in Govbot Desktop.
  let copied = $state<"" | "ok" | "failed">("");
  let copiedTimer: ReturnType<typeof setTimeout> | undefined;
  const link = $derived(billLink(bill));
  async function copyLink() {
    clearTimeout(copiedTimer);
    try {
      await navigator.clipboard.writeText(link);
      copied = "ok";
      copiedTimer = setTimeout(() => (copied = ""), 3000);
    } catch {
      // Say so where it can be seen, and show the link so it can be copied by hand
      // (WebKitGTK can refuse the clipboard). It stays until the next click.
      copied = "failed";
    }
  }

  let revealError = $state("");
  async function reveal() {
    revealError = "";
    try {
      if (detail?.folder_on_disk) await revealItemInDir(detail.folder_on_disk);
    } catch (e) {
      revealError = `Couldn't open the folder: ${String(e)}`;
    }
  }

  // Escape closes; Tab and Shift+Tab wrap around inside the panel.
  function onkeydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      onclose();
      return;
    }
    if (e.key !== "Tab") return;
    const items = [...panel.querySelectorAll<HTMLElement>("a[href], button:not([disabled]), summary, [tabindex='0']")];
    if (!items.length) return;
    const first = items[0];
    const lastItem = items[items.length - 1];
    const active = document.activeElement;
    // The panel itself (focused by a click on its text) counts as the start.
    if (e.shiftKey && (active === first || active === panel || !panel.contains(active))) {
      e.preventDefault();
      lastItem.focus();
    } else if (!e.shiftKey && (active === lastItem || !panel.contains(active))) {
      e.preventDefault();
      first.focus();
    }
  }
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="scrim" onclick={onclose}></div>
<div
  class="panel"
  role="dialog"
  tabindex="-1"
  aria-modal="true"
  aria-labelledby={titleId}
  bind:this={panel}
  {onkeydown}
>
  <header>
    <div class="chips">
      <span class="chip state">{b?.jurisdiction_name ?? bill.state.toUpperCase()}</span>
      <span class="chip">{b?.id ?? bill.id}</span>
      {#if b?.chamber}<span class="chip">{chamberLabel(b.chamber)}</span>{/if}
      <span class="chip">{b?.session ?? bill.session}</span>
      {#if becameLaw(last?.description)}<span class="chip law">Became law</span>{/if}
    </div>
    <div class="head-buttons">
      <button class="ghost sm" onclick={copyLink} aria-label="Copy link to this bill">{copied === "ok" ? "Copied ✓" : "Copy link"}</button>
      <button class="ghost sm close" bind:this={closeButton} onclick={onclose} aria-label="Close bill">Close</button>
    </div>
    <span class="sr" role="status">{copied === "ok" ? "Link copied" : ""}</span>
  </header>
  {#if copied === "failed"}
    <p class="error small" role="alert">Couldn't copy the link. Select it here instead: <code class="link-text">{link}</code></p>
  {/if}
  <h2 id={titleId}>{b?.title || bill.id}</h2>

  <div class="body" aria-busy={loading}>
    {#if loading}
      <p class="muted" role="status">Opening {bill.id}…</p>
    {:else if error}
      <p class="error" role="alert">{error}</p>
      <button class="ghost sm" onclick={load}>Try again</button>
    {:else if detail && b}
      {#if detail.summary}
        <section class="ai" aria-labelledby="h-ai">
          <h3 id="h-ai"><span class="chip">{detail.summary.label}</span></h3>
          {#if detail.summary.headline}<p class="ai-head">{detail.summary.headline}</p>{/if}
          <p>{detail.summary.summary}</p>
          <p class="muted small">{summaryDetails(detail.summary)}</p>
          <p class="muted small">{detail.summary.disclaimer}</p>
        </section>
      {:else if detail.summary_error}
        <p class="muted small" role="status">AI summary not shown: {detail.summary_error}</p>
      {/if}

      <section aria-labelledby="h-status">
        <h3 id="h-status">Status</h3>
        <ol class="timeline" aria-label="How far the bill got">
          {#each stages as label, i (label)}
            <li class:done={i < stage} class:current={i === stage} aria-current={i === stage ? "step" : undefined}>
              <span class="node" aria-hidden="true"></span>
              <span class="lbl">{label}</span>
            </li>
          {/each}
        </ol>
        <p class="muted small">Read from the wording of the bill's actions, which differs by state.</p>
        {#if last}
          <p class="latest"><b>{formatDay(last.date?.slice(0, 10))}</b> {last.description}</p>
        {/if}
      </section>

      <section aria-labelledby="h-sponsors">
        <h3 id="h-sponsors">Sponsors</h3>
        {#if sponsors.primary.length || sponsors.other.length}
          {#each [["Primary", sponsors.primary], ["Co-sponsors", sponsors.other]] as [label, names] (label)}
            {#if names.length}
              <p>
                <span class="k">{label}</span>
                <!-- The name's last word, its chip and the comma never break apart, so a line
                     doesn't start with a comma or a lone chip. -->
                {#each names as n, i (`${i}-${n}`)}{@const m = placed(n)}{@const cut = n.lastIndexOf(" ") + 1}{#if i > 0}{" "}{/if}{n.slice(0, cut)}<span class="nowrap"
                    >{n.slice(cut)}{#if m && partyShort(m.party)}<span class="party" aria-hidden="true">{partyShort(m.party)}</span><span class="sr"
                        >{` (${m.party}, ${seatLabel(m)})`}</span
                      >{/if}{#if i < names.length - 1},{/if}</span
                  >{/each}
              </p>
            {/if}
          {/each}
        {:else}
          <p class="muted">No sponsors are listed.</p>
        {/if}
      </section>

      <section aria-labelledby="h-votes">
        <h3 id="h-votes">Roll-call votes</h3>
        {#if votes.length}
          <ul class="votes">
            {#each votes as v, i (i)}
              <li>
                <p class="motion">{v.motion_text || "Vote"}</p>
                <p class="muted small">
                  {formatDay(v.start_date?.slice(0, 10))}{v.chamber ? ` · ${chamberLabel(v.chamber)}` : ""}{v.result ? ` · ${v.result}` : ""}
                </p>
                {#if v.counts}<p class="counts">{countSummary(v.counts)}</p>{/if}
                {#if tallyDisagreement(v)}<p class="note" role="note">{tallyDisagreement(v)}</p>{/if}
                {#if v.citation?.source_url && /^https?:\/\//.test(v.citation.source_url)}
                  <p class="small"><a href={v.citation.source_url} target="_blank" rel="noopener noreferrer" onclick={(e) => open(e, v.citation!.source_url!)}>This vote on {hostOf(v.citation.source_url).replace(/^www\./, "")}</a></p>
                {/if}
                {#if v.votes?.length}
                  <details>
                    <summary>How each member voted</summary>
                    {#each votersByOption(v.votes) as [option, names] (option)}
                      <p><span class="k">{option} ({names.length})</span> {names.join(", ")}</p>
                    {/each}
                  </details>
                {/if}
              </li>
            {/each}
          </ul>
        {:else}
          <p class="muted">No roll-call votes are recorded for this bill.</p>
        {/if}
      </section>

      <section aria-labelledby="h-actions">
        <h3 id="h-actions">Actions</h3>
        {#if actions.length}
          <ol class="actions">
            {#each showAllActions ? actions : actions.slice(0, ACTIONS_SHOWN) as a, i (i)}
              <li><span class="when">{formatDay(a.date?.slice(0, 10))}</span> {a.description}</li>
            {/each}
          </ol>
          {#if actions.length > ACTIONS_SHOWN}
            <button class="link" onclick={() => (showAllActions = !showAllActions)} aria-expanded={showAllActions}>
              {showAllActions ? "Show fewer actions" : `Show all ${actions.length} actions`}
            </button>
          {/if}
        {:else}
          <p class="muted">No actions are recorded.</p>
        {/if}
      </section>

      {#if text.length}
        <section aria-labelledby="h-text">
          <h3 id="h-text">Bill text</h3>
          <ul class="links">
            {#each text as t (t.url)}
              <li>
                <a href={t.url} target="_blank" rel="noopener noreferrer" onclick={(e) => open(e, t.url)}>{t.label}</a>
                {#if t.type}<span class="muted small">{t.type}</span>{/if}
              </li>
            {/each}
          </ul>
        </section>
      {/if}

      {#if sources.length}
        <section aria-labelledby="h-sources">
          <h3 id="h-sources">Sources</h3>
          <ul class="links">
            {#each sources as s (s.url)}
              <li><a href={s.url} target="_blank" rel="noopener noreferrer" onclick={(e) => open(e, s.url)}>{s.label}</a></li>
            {/each}
          </ul>
        </section>
      {/if}

      <section aria-labelledby="h-cite">
        <h3 id="h-cite">Where this came from</h3>
        {#if sources.length}
          <p class="official">The official record is on <a href={sources[0].url} target="_blank" rel="noopener noreferrer" onclick={(e) => open(e, sources[0].url)}>{hostOf(sources[0].url).replace(/^www\./, "")}</a>.</p>
        {/if}
        <Credit kind={bill.state === "chi" ? "chicago" : "states"} />
        {#if detail.folder_on_disk}
          <button class="ghost sm" onclick={reveal}>{revealLabel}</button>
        {:else}
          <p class="muted small">This bill's folder wasn't found on this computer.</p>
        {/if}
        {#if revealError}<p class="error" role="alert">{revealError}</p>{/if}
        {#if cite}
          <details class="tech">
            <summary>Technical details</summary>
            <p class="cite">{cite}</p>
          </details>
        {/if}
      </section>
    {/if}
  </div>
</div>

<style>
  .scrim {
    position: fixed;
    inset: 0;
    z-index: 4;
    background: color-mix(in srgb, #000 28%, transparent);
  }
  .panel {
    position: fixed;
    top: 0;
    right: 0;
    bottom: 0;
    width: min(520px, 100%);
    z-index: 5;
    display: flex;
    flex-direction: column;
    padding: 20px 22px 0;
    overflow: hidden;
    background: var(--app-pane);
    color: var(--gb-text);
    box-shadow: var(--app-lift-hover);
  }
  header {
    display: flex;
    justify-content: space-between;
    align-items: flex-start;
    gap: 12px;
  }
  .link-text {
    user-select: all;
    word-break: break-all;
  }
  .head-buttons {
    display: flex;
    gap: 6px;
    flex-shrink: 0;
  }
  h2 {
    margin: 10px 0 4px;
    font-size: 20px;
    line-height: 1.25;
  }
  h3 {
    margin: 0 0 8px;
    font-size: 13px;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--gb-text-muted, var(--gb-text));
  }
  .body {
    flex: 1;
    overflow-y: auto;
    padding: 8px 2px 28px 0;
  }
  section {
    padding: 14px 0;
    border-top: 1px solid var(--gb-border);
  }
  p {
    margin: 0 0 6px;
  }
  .muted {
    opacity: 0.75;
  }
  .small {
    font-size: 12.5px;
  }
  .error {
    color: var(--gb-red);
  }
  .chips {
    display: flex;
    flex-wrap: wrap;
  }
  .chip {
    font-size: 12px;
    padding: 2px 8px;
    margin: 0 4px 4px 0;
    border-radius: var(--gb-radius-pill);
    border: 1px solid var(--gb-border-strong);
    white-space: nowrap;
  }
  .chip.law {
    background: color-mix(in srgb, var(--gb-primary) 14%, var(--app-pane));
    border-color: var(--gb-primary);
    font-weight: 600;
  }
  .timeline {
    display: flex;
    list-style: none;
    margin: 4px 0 8px;
    padding: 0;
  }
  .timeline li {
    flex: 1;
    position: relative;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 4px;
    font-size: 12px;
    text-align: center;
  }
  .timeline li:not(:first-child)::before {
    content: "";
    position: absolute;
    top: 6px;
    right: 50%;
    width: 100%;
    height: 2px;
    background: var(--gb-border-strong);
  }
  .timeline li.done::before,
  .timeline li.current::before {
    background: var(--gb-primary);
  }
  .node {
    position: relative;
    z-index: 1;
    width: 14px;
    height: 14px;
    border-radius: 50%;
    border: 2px solid var(--gb-border-strong);
    background: var(--app-pane);
  }
  .done .node {
    background: var(--gb-primary);
    border-color: var(--gb-primary);
  }
  .current .node {
    border-color: var(--gb-primary);
    box-shadow: 0 0 0 3px color-mix(in srgb, var(--gb-primary) 25%, transparent);
  }
  .current .lbl {
    font-weight: 700;
  }
  .k {
    font-weight: 600;
    text-transform: capitalize;
    margin-right: 4px;
  }
  .nowrap {
    white-space: nowrap;
  }
  .party {
    display: inline-block;
    margin-left: 3px;
    padding: 0 5px;
    font-size: 11px;
    font-weight: 700;
    line-height: 16px;
    border-radius: var(--gb-radius-pill);
    border: 1px solid var(--gb-border-strong);
    vertical-align: 1px;
  }
  .ai {
    padding: 10px 12px;
    border-radius: var(--gb-radius, 10px);
    border: 1px dashed var(--gb-border-strong);
    background: var(--app-inset);
  }
  .ai h3 {
    margin: 0 0 6px;
  }
  .ai p {
    margin: 4px 0;
  }
  .ai-head {
    font-weight: 600;
  }
  .latest {
    margin-top: 8px;
  }
  .actions {
    margin: 0 0 6px;
    padding: 0;
    list-style: none;
  }
  .actions li {
    padding: 3px 0;
  }
  .when {
    display: inline-block;
    min-width: 96px;
    opacity: 0.75;
    font-size: 12.5px;
  }
  .votes,
  .links {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .votes li {
    padding: 8px 0;
    border-bottom: 1px solid var(--gb-border);
  }
  .votes li:last-child {
    border-bottom: 0;
  }
  .motion {
    font-weight: 600;
  }
  .counts {
    font-variant-numeric: tabular-nums;
  }
  details {
    margin-top: 4px;
  }
  summary {
    cursor: pointer;
  }
  .links li {
    padding: 3px 0;
  }
  .official {
    margin: 0 0 8px;
  }
  .tech {
    margin-top: 10px;
    font-size: 13px;
  }
  .tech summary {
    cursor: pointer;
  }
  .cite {
    font-family: ui-monospace, monospace;
    font-size: 12px;
    word-break: break-all;
  }
  a {
    color: var(--gb-link, var(--gb-primary));
  }
  :where(a, button, summary):focus-visible {
    outline: 2px solid var(--gb-primary);
    outline-offset: 2px;
  }
</style>
