<script lang="ts">
  // Settings > You, "Where you live": look up an address (sent once to the Census, never kept) or
  // choose the state and districts by hand. Fills in `draft` (state, districts, Chicago ward);
  // the parent saves it. `blocker` says why it can't be saved yet ("" when it can).
  import { invoke } from "../transport.ts";
  import { tick, untrack } from "svelte";
  import { fromLocate, pickSeat, placeBlocker, sameWhere, seats, type Mine } from "../politicians/mine.ts";
  import { wardPlan } from "../politicians/chicagoWard.ts";
  import { loadRosters, rosterState, rosters } from "../politicians/rosters.svelte.ts";
  import type { PendingWard } from "./you.svelte.ts";

  type Props = {
    jurisdictions: { code: string; name: string }[];
    /** The place being chosen; only state, lower, upper, cd and ward are touched. */
    draft: Mine;
    /** A Chicago ward still to find once the Chicago data is here (the point, in memory only). */
    pending: PendingWard | null;
    /** What the ward lookup said about the draft's place. */
    ward: { note: string; nearLine: boolean };
    blocker: string;
    /** The saved setup, when there is one (to say what changing the state does). */
    saved: Mine | null;
    /** Open the form at once, else show the place with (Change). */
    startOpen: boolean;
    /** The heading level of "Look up by address" and "Or choose by hand", under the parent's. */
    level?: 2 | 3 | 4;
  };
  let { jurisdictions, draft = $bindable(), pending = $bindable(), ward = $bindable(), blocker = $bindable(), saved, startOpen, level = 3 }: Props = $props();

  const states = $derived(jurisdictions.filter((j) => /^[a-z]{2}$/.test(j.code)).sort((a, b) => a.name.localeCompare(b.name)));
  const nameOf = (code: string) => jurisdictions.find((j) => j.code === code)?.name ?? code.toUpperCase();

  $effect(() => {
    // After a pause, so arrowing through the state list doesn't download a roster per state.
    if (!draft.state || rosters()[draft.state]) return;
    const code = draft.state;
    const t = setTimeout(() => void loadRosters(code, nameOf(code)), 600);
    return () => clearTimeout(t);
  });

  const list = $derived(rosters());
  const lowerSeats = $derived(list[draft.state] ? seats(list[draft.state], "lower") : []);
  const upperSeats = $derived(list[draft.state] ? seats(list[draft.state], "upper") : []);
  const cdSeats = $derived(list.us ? seats(list.us, "lower", draft.state) : []);
  // A chamber with no seats in the roster (Nebraska has one house; DC none) isn't asked for.
  const rosterBusy = $derived(!!rosterState.busy[draft.state]);
  const rosterReady = $derived(!!list[draft.state] && !rosterBusy);
  const rosterError = $derived(rosterState.error[draft.state] ?? "");
  const whereDone = $derived(
    !!draft.state && rosterReady && (!!draft.lower || !lowerSeats.length) && (!!draft.upper || !upperSeats.length) && (!!draft.cd || !cdSeats.length),
  );
  $effect(() => {
    blocker = placeBlocker({
      stateName: nameOf(draft.state),
      state: draft.state,
      rosterBusy,
      rosterReady,
      rosterError: !!rosterError,
      seats: { lower: lowerSeats.length, upper: upperSeats.length, cd: cdSeats.length },
      picked: { lower: !!draft.lower, upper: !!draft.upper, cd: !!draft.cd },
    });
  });

  // The form while it's being filled in, then a result line with (Change).
  let editing = $state(untrack(() => startOpen)); // the first value only: the form opens or not

  const shown = $derived(!editing && (whereDone || (!!saved && sameWhere(saved, draft))));
  /** Fold the form away; focus goes to the place it found, so it is read out. */
  async function fold() {
    editing = false;
    await tick();
    document.getElementById("where-found")?.focus();
  }
  /** Open the form again, at the address box. */
  async function unfold() {
    editing = true;
    await tick();
    document.getElementById("address")?.focus();
  }
  /** The last district picked by hand: fold the form away. */
  async function picked() {
    await tick();
    if (whereDone) void fold();
  }

  // The address lookup: the click is the consent; the text is dropped once it's answered.
  let address = $state("");
  let looking = $state(false);
  let lookupFound = $state(false);
  let lookupError = $state("");
  let lookupNote = $state("");
  let lookupStatus = $state("");
  async function lookUp() {
    looking = true;
    lookupStatus = "Looking up…";
    lookupError = "";
    lookupNote = "";
    try {
      const got = fromLocate(await invoke<string>("locate_address", { address }));
      if (!got) throw new Error("the lookup's answer couldn't be read");
      // The state list may still be loading (a first run): only a loaded list can say "not here".
      if (states.length && !states.some((s) => s.code === got.state)) throw new Error(`Govbot doesn't have ${got.state.toUpperCase()} yet`);
      const sameState = got.state === draft.state;
      if (!rosters()[got.state]) {
        lookupStatus = `Getting ${nameOf(got.state)}'s list of officials…`;
        await loadRosters(got.state, nameOf(got.state));
        if (!rosters()[got.state]) throw new Error((rosterState.error[got.state] ?? "").replace(/^Error: /, "") || `Couldn't get ${nameOf(got.state)}'s list of officials.`);
      }
      const st = rosters()[got.state] ?? [];
      const us = rosters().us ?? [];
      // The roster's spelling of each district; one the lookup didn't find keeps the person's pick.
      const found = {
        lower: pickSeat(got.lower, seats(st, "lower")),
        upper: pickSeat(got.upper, seats(st, "upper")),
        cd: pickSeat(got.cd, seats(us, "lower", got.state)),
      };
      draft.state = got.state;
      draft.lower = found.lower || (sameState ? draft.lower : "");
      draft.upper = found.upper || (sameState ? draft.upper : "");
      draft.cd = found.cd || (sameState ? draft.cd : "");
      // Chicago: the ward comes from the point, looked up on this computer; the point isn't kept.
      draft.ward = undefined;
      ward = { note: "", nearLine: false };
      pending = null;
      if (got.point && got.state === "il") {
        try {
          const w = JSON.parse(await invoke<string>("locate_ward", { state: got.state, lower: draft.lower, upper: draft.upper, cd: draft.cd, lat: got.point.lat, lon: got.point.lon })) as { ward: string; near_line: boolean; note: string; map_missing?: boolean };
          draft.ward = w.ward || undefined;
          // A Chicago address, but the ward map (it ships in the Chicago data) isn't here yet: say so
          // plainly; the setup downloads it as a step and finds the ward then. The point is kept
          // in memory only, for that one lookup.
          const plan = w.map_missing ? wardPlan(address, got.point) : null;
          pending = plan?.download ? { lower: draft.lower, upper: draft.upper, cd: draft.cd, lat: got.point.lat, lon: got.point.lon } : null;
          ward = { note: plan ? plan.line : w.note, nearLine: w.near_line };
        } catch {
          // A ward is a bonus; the districts above stand without it.
        }
      }
      const missing = [
        !found.lower && seats(st, "lower").length ? "State House" : "",
        !found.upper && seats(st, "upper").length ? "State Senate" : "",
        !found.cd && seats(us, "lower", got.state).length ? "U.S. House" : "",
      ].filter(Boolean);
      if (missing.length) {
        lookupNote = `The lookup didn't find your ${missing.join(", ")} district${missing.length > 1 ? "s" : ""}: please pick ${missing.length > 1 ? "them" : "it"} below.`;
      } else {
        void fold();
      }
      lookupFound = true;
      // Answered: the address is dropped. After an error it stays, so it can be tried again.
      address = "";
    } catch (e) {
      lookupError = String(e).replace(/^Error: /, "");
    } finally {
      looking = false;
    }
  }

  function stateChanged() {
    draft.lower = draft.upper = draft.cd = "";
    draft.ward = undefined;
    ward = { note: "", nearLine: false };
    pending = null;
    lookupFound = false;
    lookupNote = "";
  }
  const placeLine = $derived(
    [nameOf(draft.state), draft.lower && `State House ${draft.lower}`, draft.upper && `State Senate ${draft.upper}`, draft.cd && `U.S. House ${draft.cd}`, draft.ward && `Chicago ward ${draft.ward}`].filter(Boolean).join(" · "),
  );
</script>

{#snippet wardBox()}
  {#if draft.ward}
    <p class="note">Chicago ward {draft.ward}, from the City of Chicago's ward map (<a href="https://data.cityofchicago.org/d/p293-wvbd" target="_blank" rel="noopener">source</a>), matched on this computer.{#if ward.nearLine} Your address is close to a ward line, so check the ward on <a href="https://www.chicago.gov/city/en/depts/dgs/provdrs/ward_boundaries.html" target="_blank" rel="noopener">chicago.gov</a>.{/if}</p>
  {:else if ward.note}<p class="note">{ward.note}</p>{/if}
{/snippet}

{#if shown}
  <div class="result" role="group" aria-label="Where you live">
    <p class="found" id="where-found" tabindex="-1">
      <strong>{placeLine}</strong>
      <button type="button" class="link" onclick={unfold} aria-label="Change where you live">(Change)</button>
    </p>
    {#if lookupFound}<p class="small">Found from your address. The address was not saved.</p>{/if}
    {@render wardBox()}
  </div>
{:else}
  <div class="choices">
    <form class="address-form" onsubmit={(e) => { e.preventDefault(); if (address.trim() && !looking) void lookUp(); }}>
      <svelte:element this={`h${level}`} class="h">Look up by address</svelte:element>
      <label class="field" for="address">Your address (street, city, state, ZIP)</label>
      <input id="address" type="text" bind:value={address} placeholder="Street, city, state, ZIP" aria-describedby="address-notice" autocomplete="off" spellcheck="false" />
      <div class="row">
        <button type="submit" class="primary sm" disabled={looking || !address.trim()}>{looking ? "Looking up…" : "Send to the Census and find my districts"}</button>
        <span class="small" role="status">{looking ? lookupStatus : ""}</span>
      </div>
      <p class="notice" id="address-notice">Govbot asks the U.S. Census which districts this address is in. The address is sent once and not saved. Only your districts are kept.</p>
      {#if lookupError}<p class="error" role="alert">{lookupError}</p>{/if}
    </form>
    <div class="by-hand">
      <svelte:element this={`h${level}`} class="h">Or choose by hand</svelte:element>
      <label class="field">
        <span>State</span>
        <select bind:value={draft.state} onchange={stateChanged}>
          <option value="" disabled>Choose a state</option>
          {#each states as s (s.code)}<option value={s.code}>{s.name}</option>{/each}
        </select>
      </label>
      {#if saved && draft.state !== saved.state}<p class="small">Changing the state clears your districts until you pick the new ones.</p>{/if}
      {#if draft.state}
        {#if rosterBusy}
          <p class="note">Reading who holds each seat in {nameOf(draft.state)}…</p>
        {:else if rosterError}
          <p class="error" role="alert">{rosterError.replace(/^Error: /, "")}</p>
          <button type="button" class="ghost sm" onclick={() => loadRosters(draft.state, nameOf(draft.state))}>Try again</button>
        {:else}
          {#if lowerSeats.length}
            <label class="field">
              <span>State House district</span>
              <select bind:value={draft.lower} onchange={picked}>
                <option value="" disabled>Choose</option>
                {#each lowerSeats as s (s.district)}<option value={s.district}>{s.district} · {s.holder}</option>{/each}
              </select>
            </label>
          {/if}
          {#if upperSeats.length}
            <label class="field">
              <span>State Senate district</span>
              <select bind:value={draft.upper} onchange={picked}>
                <option value="" disabled>Choose</option>
                {#each upperSeats as s (s.district)}<option value={s.district}>{s.district} · {s.holder}</option>{/each}
              </select>
            </label>
          {/if}
          {#if cdSeats.length}
            <label class="field">
              <span>U.S. House district</span>
              <select bind:value={draft.cd} onchange={picked}>
                <option value="" disabled>Choose</option>
                {#each cdSeats as s (s.district)}<option value={s.district}>{s.district} · {s.holder}</option>{/each}
              </select>
            </label>
          {/if}
          {#each [[lowerSeats, `${nameOf(draft.state)}'s list of legislators has no State House (or Assembly) seats, so that card is left out.`], [upperSeats, `${nameOf(draft.state)}'s list of legislators has no State Senate seats, so that card is left out.`], [cdSeats, list.us?.length ? `Congress's list has no U.S. House seat for ${nameOf(draft.state)}, so that card is left out.` : "Congress's list of members isn't on this computer, so the U.S. House card is left out."]] as [seatList, note] (note)}
            {#if !(seatList as unknown[]).length}<p class="small">{note}</p>{/if}
          {/each}
        {/if}
      {/if}
    </div>
  </div>
  {#if lookupFound}<p class="small">Found from your address. The address was not saved.</p>{/if}
  <p class={lookupNote ? "note" : "sr"} role="status">{lookupNote}</p>
  {@render wardBox()}
{/if}

<style>
  .field {
    display: flex;
    flex-direction: column;
    gap: 6px;
    font-weight: 600;
    font-size: 14px;
    margin-bottom: 14px;
  }
  /* The Explorer's filter fields (Explorer.svelte), so the two screens look alike. */
  select,
  input[type="text"] {
    font: inherit;
    font-size: 15px;
    font-weight: 400;
    color: var(--gb-text);
    background-color: var(--app-inset);
    border: 1px solid var(--gb-border-strong);
    border-radius: var(--gb-radius);
    padding: 0 10px;
    height: 42px;
    box-sizing: border-box;
    max-width: 100%;
  }
  .choices {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 22px;
    align-items: start;
  }
  @media (max-width: 760px) {
    .choices {
      grid-template-columns: minmax(0, 1fr);
    }
  }
  .choices .h {
    font-size: 15px;
    margin: 0 0 6px;
  }
  .by-hand .field select {
    width: 100%;
  }
  .address-form .field {
    display: block;
    margin: 8px 0 4px;
  }
  .address-form input[type="text"] {
    width: 100%;
    margin-bottom: 10px;
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
    align-items: center;
  }
  .notice {
    font-size: 13px;
    color: var(--gb-text-muted);
    margin: 10px 0;
  }
  .result {
    margin: 0 0 4px;
  }
  .found {
    margin: 8px 0;
  }
  .found:focus {
    outline: none;
  }
  .link {
    font: inherit;
    font-size: 13px;
    background: none;
    border: none;
    padding: 4px 0;
    color: var(--gb-link, var(--gb-primary));
    text-decoration: underline;
    cursor: pointer;
  }
  .error {
    color: var(--gb-red);
  }
</style>
