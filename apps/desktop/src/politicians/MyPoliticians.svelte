<script lang="ts">
  // My Politicians: where you live (districts, never an address), what you care about, the
  // data for it, then a card per politician and a feed of what they did on your issues.
  // Everything is read from this computer; the one network call is the address lookup, and
  // only when the person asks for it (src-tauri/src/politicians.rs).
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import { tick } from "svelte";
  import BillPanel from "../explorer/BillPanel.svelte";
  import type { BillRef } from "../explorer/explorer.ts";
  import type { Person, Roster } from "../explorer/people.ts";
  import { day, FEED_LABEL, askClaude, billRef, byOffice, coverageLine, gaps, initials, matchNote, missedLine, readAudit, sponsoredFirst, type Audit } from "./audit.ts";
  import { ISSUES, MINE_KEY, definitionsChanged, fromLocate, issueTag, ownOf, presetsOf, readMine, sameIssues, scoredKey, seats, tagProgress, type Mine } from "./mine.ts";
  import { congress, getCongress } from "./congress.svelte.ts";

  type Props = {
    /** Everything Govbot can download, and whether its current session is here. */
    jurisdictions: { code: string; name: string; have: boolean }[];
    /** Download (or update) a jurisdiction's current session; "" when it worked. */
    download: (code: string) => Promise<string>;
    /** The latest progress line of a running download. */
    progress: (code: string) => string | undefined;
    /** Govbot is connected to Claude Desktop or Claude Code, so "Ask Claude" can be offered. */
    claude: boolean;
  };
  let { jurisdictions, download, progress, claude }: Props = $props();

  const saved = readMine(localStorage.getItem(MINE_KEY));
  let mine = $state<Mine | null>(saved);
  type Step = "where" | "issues" | "get" | "done";
  let step = $state<Step>(saved ? "get" : "where");
  // The setup being filled in; saved only when it's finished.
  let draft = $state<Mine>(saved ? { ...saved } : { state: "", lower: "", upper: "", cd: "", issues: [] });

  const states = $derived(jurisdictions.filter((j) => /^[a-z]{2}$/.test(j.code)).sort((a, b) => a.name.localeCompare(b.name)));
  const nameOf = (code: string) => jurisdictions.find((j) => j.code === code)?.name ?? code.toUpperCase();

  // Rosters: the state's and Congress's, read from this computer, downloaded once if missing.
  let rosters = $state.raw<Record<string, Person[]>>({});
  let rosterError = $state("");
  let rosterBusy = $state(false);
  async function readRoster(code: string): Promise<Person[] | null> {
    const text = await invoke<string | null>("people_roster", { code });
    return text ? (JSON.parse(text) as Roster).people : null;
  }
  // One roster download at a time: each also writes Congress's list, and two at once (typing
  // "Illinois" passes through Idaho) trip over each other's files.
  let fetching: Promise<unknown> = Promise.resolve();
  function fetchRoster(code: string): Promise<unknown> {
    const next = fetching.then(() => invoke("fetch_roster", { code }));
    fetching = next.catch(() => {});
    return next;
  }
  async function loadRosters(code: string) {
    rosterError = "";
    rosterBusy = true;
    try {
      let st = await readRoster(code);
      let us = await readRoster("us");
      if (!st || !us) {
        await fetchRoster(code).catch((e) => {
          throw new Error(`Couldn't download the list of who holds each seat: ${e}`);
        });
        st = await readRoster(code);
        us = await readRoster("us");
      }
      if (!st) throw new Error(`Govbot doesn't have a list of ${nameOf(code)}'s legislators yet, so it can't tell who holds each seat. Pick another state, or try again later.`);
      rosters = { ...rosters, [code]: st, us: us ?? [] };
    } catch (e) {
      // A state passed through on the way to another one doesn't get to show an error.
      if (code === draft.state) rosterError = String(e);
    } finally {
      rosterBusy = false;
    }
  }
  $effect(() => {
    if (step === "where" && draft.state && !rosters[draft.state]) void loadRosters(draft.state);
  });

  const lowerSeats = $derived(rosters[draft.state] ? seats(rosters[draft.state], "lower") : []);
  const upperSeats = $derived(rosters[draft.state] ? seats(rosters[draft.state], "upper") : []);
  const cdSeats = $derived(rosters.us ? seats(rosters.us, "lower", draft.state) : []);
  const whereDone = $derived(!!draft.state && !!draft.lower && !!draft.upper && !!draft.cd);

  // The address lookup: shown only when asked for; the text is dropped once it's answered.
  let addressOpen = $state(false);
  let address = $state("");
  let looking = $state(false);
  let lookupError = $state("");
  async function lookUp() {
    looking = true;
    lookupError = "";
    try {
      const got = fromLocate(await invoke<string>("locate_address", { address }));
      if (!got) throw new Error("the lookup's answer couldn't be read");
      if (!states.some((s) => s.code === got.state)) throw new Error(`Govbot doesn't have ${got.state.toUpperCase()} yet`);
      draft = { ...draft, ...got };
      address = "";
      addressOpen = false;
    } catch (e) {
      lookupError = String(e).replace(/^Error: /, "");
    } finally {
      looking = false;
    }
  }

  // Issues: chips plus free text, each a tag name.
  let other = $state("");
  function toggle(tag: string) {
    draft.issues = draft.issues.includes(tag) ? draft.issues.filter((t) => t !== tag) : [...draft.issues, tag];
  }
  function addOther() {
    const t = issueTag(other);
    if (t && !draft.issues.includes(t)) {
      draft.issues = [...draft.issues, t];
      if (!(ISSUES as readonly string[]).includes(t)) draft.own = { ...draft.own, [t]: other.trim().slice(0, 200) };
    }
    other = "";
  }

  // Getting the data: the state's current session, the rosters, then the state's bills scored
  // for the issues. Congress follows on the dashboard (congress.svelte.ts), so the state's
  // cards show in a few minutes instead of waiting for both.
  const needed = $derived(draft.state ? [draft.state, "usa"] : []);
  let getError = $state("");
  let getting = $state(false);
  // Then each jurisdiction's bills are scored against the issues on this computer
  // (`govbot tag`, a few minutes each); its lines arrive as "govbot-progress" for "tag:<code>".
  let tagLine = $state<Record<string, string>>({});
  let tagDone = $state<Record<string, boolean>>({});
  $effect(() => {
    const off = listen<{ code: string; line: string }>("govbot-progress", (e) => {
      const m = /^tag:(.+)$/.exec(e.payload.code);
      const said = m && tagProgress(e.payload.line.trim());
      if (m && said) tagLine = { ...tagLine, [m[1]]: said };
    });
    return () => void off.then((f) => f());
  });
  const haveCode = (code: string) => !!jurisdictions.find((j) => j.code === code)?.have;
  async function getData() {
    getting = true;
    getError = "";
    const code = draft.state;
    if (!haveCode(code)) {
      const problem = await download(code);
      if (problem) {
        getError = `${nameOf(code)}: ${problem}`;
        getting = false;
        return;
      }
    }
    await loadRosters(code);
    try {
      const answer = JSON.parse(await invoke<string>("my_tag", { code, tags: draft.issues, own: ownOf(draft) }));
      draft.presets = presetsOf(answer);
      tagDone = { ...tagDone, [code]: true };
    } catch (e) {
      getError = `Finding ${nameOf(code)}'s bills on your issues: ${e}`;
      getting = false;
      return;
    }
    draft.scored = scoredKey(draft);
    getting = false;
    finish();
  }
  function rowText(code: string, have: boolean): string {
    if (code === "usa") return congress.phase === "done" && congress.key === scoredKey(draft) ? "Ready" : `Next, while you look at ${nameOf(draft.state)}'s politicians`;
    if (tagDone[code]) return "Ready";
    if (tagLine[code]) return `Finding bills on your issues: ${tagLine[code]}`;
    if (!have) return progress(code) ?? (getting ? "Waiting to download…" : "To download");
    return getting ? "Waiting to find bills on your issues…" : "Downloaded; your issues still to be found (a few minutes)";
  }
  $effect(() => {
    // A returning person whose data is all here goes straight to the dashboard.
    // Same state and issues as last scored: the definitions check on the dashboard decides
    // whether anything needs scoring again (govbot's built-ins may have improved meanwhile).
    if (step === "get" && mine?.scored && !getting && sameIssues(mine, draft) && haveCode(draft.state)) finish();
  });

  // Congress, once the state's cards are up; it keeps going on other tabs, and a visit that
  // finds it unfinished starts it again.
  const congressPending = $derived(!!mine && mine.congress !== scoredKey(mine));
  function startCongress(m: Mine) {
    getCongress({ key: scoredKey(m), tags: m.issues, own: ownOf(m) }, () => haveCode("usa"), download);
  }
  $effect(() => {
    if (step === "done" && mine && checked && !refreshing && congressPending && congress.phase !== "error") startCongress(mine);
  });

  // Once a visit, before Congress starts (both write govbot.yml): bring the issue definitions
  // up to date. When govbot's built-in definitions changed since the bills were scored, the
  // last look stays on screen while the state is scored again; Congress then follows, as its
  // scored setup no longer matches.
  const REFRESHING = "Govbot's definitions of your issues were improved, so it is finding the bills on them again (a few minutes). This is your last look until then.";
  let checked = $state(false);
  let checking = false;
  let refreshing = $state(false);
  $effect(() => {
    if (step === "done" && mine && !checked && !checking) void recheck(mine);
  });
  async function recheck(m: Mine) {
    checking = true;
    try {
      const answer = JSON.parse(await invoke<string>("my_issues", { tags: m.issues, own: ownOf(m) }));
      if (!definitionsChanged(m, answer)) return;
      refreshing = true;
      const got = JSON.parse(await invoke<string>("my_tag", { code: m.state, tags: m.issues, own: ownOf(m) }));
      const next: Mine = { ...m, presets: presetsOf(got) ?? presetsOf(answer) };
      next.scored = scoredKey(next);
      localStorage.setItem(MINE_KEY, JSON.stringify(next));
      mine = next;
      void runAudit(next);
    } catch {
      // The last look stays; the next visit tries again.
    } finally {
      refreshing = false;
      checking = false;
      checked = true;
    }
  }
  $effect(() => {
    // Done: the cards fill in from a fresh audit.
    if (mine && congressPending && congress.phase === "done" && congress.key === scoredKey(mine)) {
      mine = { ...mine, congress: congress.key };
      void runAudit(mine);
    }
  });
  const congressLine = $derived(
    congress.phase === "error"
      ? `Couldn't get Congress data: ${congress.error}`
      : congress.phase === "downloading"
        ? "Getting Congress data… downloading its bills (a few minutes)"
        : congress.phase === "tagging"
          ? `Getting Congress data… finding its bills on your issues${congress.line ? ` (${congress.line})` : ""}`
          : "Getting Congress data…",
  );

  let heading: HTMLElement | null = $state(null);
  async function go(to: Step) {
    step = to;
    await tick();
    heading?.focus();
  }
  function finish() {
    const m: Mine = { ...draft, lastViewed: new Date().toISOString() };
    localStorage.setItem(MINE_KEY, JSON.stringify(m));
    mine = m;
    audit = null;
    auditError = "";
    void go("done");
  }
  function forget() {
    localStorage.removeItem(MINE_KEY);
    localStorage.removeItem(AUDIT_KEY);
    mine = null;
    audit = null;
    draft = { state: "", lower: "", upper: "", cd: "", issues: [] };
    void go("where");
  }

  // The dashboard: one `govbot audit` per visit, read from this computer.
  let audit = $state.raw<Audit | null>(null);
  let auditError = $state("");
  let auditing = $state(false);
  // `govbot audit` reads every downloaded bill, which can take a minute, so the last answer
  // for the same districts and issues is kept and shown at once while a fresh one is read.
  const AUDIT_KEY = "govbot-my-politicians-audit";
  const auditKey = (m: Mine) => JSON.stringify([m.state, m.lower, m.upper, m.cd, m.issues]);
  let auditRun = 0;
  async function runAudit(m: Mine) {
    const run = ++auditRun;
    auditing = true;
    auditError = "";
    const key = auditKey(m);
    try {
      const kept = JSON.parse(localStorage.getItem(AUDIT_KEY) ?? "null");
      if (kept?.key === key && !audit) audit = readAudit(kept.text);
    } catch {
      localStorage.removeItem(AUDIT_KEY);
    }
    try {
      const text = await invoke<string>("my_audit", { state: m.state, lower: m.lower, upper: m.upper, cd: m.cd, tags: m.issues });
      if (run !== auditRun) return; // a newer look (Congress just arrived) replaces this one
      audit = readAudit(text);
      try {
        localStorage.setItem(AUDIT_KEY, JSON.stringify({ key, text }));
      } catch {
        // Too big to keep: the next visit reads it again.
      }
    } catch (e) {
      if (run === auditRun) auditError = String(e);
    } finally {
      if (run === auditRun) auditing = false;
    }
  }
  $effect(() => {
    if (step === "done" && mine && !audit && !auditing && !auditError) void runAudit(mine);
  });
  const cards = $derived(audit ? [...audit.politicians].sort(byOffice) : []);
  const nameById = $derived(new Map(cards.map((c) => [c.politician.id, c.politician.name])));
  const VOTE_CLASS: Record<string, string> = { yes: "yes", no: "no", not_voting: "nv", other: "nv" };

  // The bill panel, and the button that opened it (focus goes back there).
  let open = $state<BillRef | null>(null);
  let opener: HTMLElement | null = null;
  function openBill(b: Parameters<typeof billRef>[0], from: HTMLElement) {
    opener = from;
    open = billRef(b);
  }
  async function closeBill() {
    open = null;
    await tick();
    opener?.focus();
  }

  // "Ask Claude": the question goes on the clipboard, to paste in Claude.
  let copied = $state("");
  async function ask(p: Audit["politicians"][number]["politician"]) {
    await navigator.clipboard.writeText(askClaude(p, mine?.issues ?? []));
    copied = p.id;
    setTimeout(() => copied === p.id && (copied = ""), 2500);
  }
  const tagWords = (t: string) => t.replace(/-/g, " ");
  // Each card shows its newest few of each list; "Show all" opens the rest.
  const FEW = 4;
  let feedShown = $state(20);
  let all = $state(new Set<string>());
  function more(k: string) {
    const next = new Set(all);
    if (next.has(k)) next.delete(k);
    else next.add(k);
    all = next;
  }
</script>

<div class="intro">
  <h1 bind:this={heading} tabindex="-1">
    {step === "done" ? "Your politicians" : step === "where" ? "Where do you live?" : step === "issues" ? "What do you care about?" : "Getting the data"}
  </h1>
  {#if step !== "done"}
    <ol class="steps" aria-label="Setup">
      {#each [["where", "Where you live"], ["issues", "Your issues"], ["get", "The data"]] as [s, label], i (s)}
        <li aria-current={step === s ? "step" : undefined}><span class="n">{i + 1}</span>{label}</li>
      {/each}
    </ol>
  {/if}
</div>

{#if step === "where"}
  <section class="pane">
    <p class="lede">Pick your state and districts. This stays on your computer.</p>
    <label class="field">
      <span>State</span>
      <select bind:value={draft.state} onchange={() => { draft.lower = draft.upper = draft.cd = ""; }}>
        <option value="" disabled>Choose a state</option>
        {#each states as s (s.code)}<option value={s.code}>{s.name}</option>{/each}
      </select>
    </label>
    {#if draft.state}
      {#if rosterBusy}
        <p class="note" role="status">Reading who holds each seat in {nameOf(draft.state)}…</p>
      {:else if rosterError}
        <p class="error" role="alert">{rosterError.replace(/^Error: /, "")}</p>
        <button class="ghost sm" onclick={() => loadRosters(draft.state)}>Try again</button>
      {:else}
        <div class="grid">
          <label class="field">
            <span>State House district</span>
            <select bind:value={draft.lower}>
              <option value="" disabled>Choose</option>
              {#each lowerSeats as s (s.district)}<option value={s.district}>{s.district} · {s.holder}</option>{/each}
            </select>
          </label>
          <label class="field">
            <span>State Senate district</span>
            <select bind:value={draft.upper}>
              <option value="" disabled>Choose</option>
              {#each upperSeats as s (s.district)}<option value={s.district}>{s.district} · {s.holder}</option>{/each}
            </select>
          </label>
          <label class="field">
            <span>U.S. House district</span>
            <select bind:value={draft.cd}>
              <option value="" disabled>Choose</option>
              {#each cdSeats as s (s.district)}<option value={s.district}>{s.district} · {s.holder}</option>{/each}
            </select>
          </label>
        </div>
      {/if}
    {/if}

    <details class="address" bind:open={addressOpen}>
      <summary>Don't know your districts? Look up your address</summary>
      <p class="notice">
        This sends the address you type, once, to the U.S. Census Bureau's geocoder
        (geocoding.geo.census.gov) to find its districts. Govbot keeps only the district numbers,
        never the address.
      </p>
      <form class="row" onsubmit={(e) => { e.preventDefault(); void lookUp(); }}>
        <input type="text" bind:value={address} placeholder="Street, city, state, ZIP" aria-label="Your address" autocomplete="street-address" />
        <button class="primary sm" disabled={looking || !address.trim()}>{looking ? "Looking up…" : "Look up"}</button>
      </form>
      {#if lookupError}<p class="error" role="alert">{lookupError}</p>{/if}
    </details>

    <div class="actions">
      <button class="primary" disabled={!whereDone} onclick={() => go("issues")}>Next: your issues</button>
    </div>
  </section>
{:else if step === "issues"}
  <section class="pane">
    <p class="lede">Choose a few. Govbot finds the bills about them on your computer.</p>
    <div class="chips" role="group" aria-label="Issues">
      {#each ISSUES as t (t)}
        <button class="chip" aria-pressed={draft.issues.includes(t)} onclick={() => toggle(t)}>{t}</button>
      {/each}
      {#each draft.issues.filter((t) => !(ISSUES as readonly string[]).includes(t)) as t (t)}
        <button class="chip" aria-pressed="true" onclick={() => toggle(t)}>{t.replace(/-/g, " ")}</button>
      {/each}
    </div>
    <form class="row" onsubmit={(e) => { e.preventDefault(); addOther(); }}>
      <input type="text" bind:value={other} placeholder="Something else, e.g. renter protections" aria-label="Another issue" />
      <button class="ghost sm" disabled={!issueTag(other)}>Add</button>
    </form>
    <div class="actions">
      <button class="ghost" onclick={() => go("where")}>Back</button>
      <button class="primary" disabled={!draft.issues.length} onclick={() => go("get")}>Next: get the data</button>
    </div>
  </section>
{:else if step === "get"}
  <section class="pane">
    <p class="lede">
      Govbot downloads {nameOf(draft.state)}'s current session and who holds each seat, then finds the bills on your issues: a few
      minutes, all on this computer. Congress follows while you look at your state's politicians.
    </p>
    <ul class="getting">
      {#each needed as code (code)}
        {@const j = jurisdictions.find((x) => x.code === code)}
        <li>
          <b>{code === "usa" ? "Congress" : nameOf(code)}</b>
          <span class="small">{rowText(code, !!j?.have)}</span>
        </li>
      {/each}
    </ul>
    {#if getError}<p class="error" role="alert">Didn't finish: {getError}</p>{/if}
    <div class="actions">
      <button class="ghost" onclick={() => go("issues")} disabled={getting}>Back</button>
      <button class="primary" onclick={getData} disabled={getting}>{getting ? "Working…" : "Get the data and show my politicians"}</button>
    </div>
  </section>
{:else if mine}
  <div class="bar">
    <p class="lede">
      {nameOf(mine.state)} · House {mine.lower} · Senate {mine.upper} · U.S. House {mine.cd} ·
      {mine.issues.map((t) => t.replace(/-/g, " ")).join(", ")}
    </p>
    <div class="row">
      <button class="ghost sm" onclick={() => { draft = { ...mine! }; void go("where"); }}>Change</button>
      <button class="ghost sm" onclick={forget}>Forget me</button>
    </div>
  </div>
  {#if refreshing}
    <p class="note" role="status">{REFRESHING}</p>
  {:else if auditing}
    <p class="note" role="status">
      {audit ? "Showing your last look; checking the data on this computer for anything new…" : "Checking what your politicians did on your issues. The first look can take a minute or two."}
    </p>
  {/if}
  {#if auditError}
    <p class="error" role="alert">Couldn't read what your politicians did: {auditError}</p>
    <button class="ghost sm" onclick={() => mine && runAudit(mine)}>Try again</button>
  {:else if audit}
    {@const missing = gaps(audit, nameOf(audit.state))}
    {#if missing.length}
      <div class="gaps" role="status">
        {#each missing as g (g)}<p>{g}</p>{/each}
      </div>
    {/if}
    <div class="coverage">
      <p>{coverageLine(audit.coverage)}</p>
      {#each audit.coverage.notes.filter((n) => !(congressPending && /Congress/.test(n))) as n (n)}<p>{n}</p>{/each}
    </div>
    <div class="cards">
      {#each cards as c (c.politician.id)}
        {@const p = c.politician}
        <article class="card" aria-labelledby={`p-${p.id}`}>
          <header>
            <span class="badge" aria-hidden="true">{initials(p.name)}</span>
            <div>
              <h2 id={`p-${p.id}`}>{p.name}</h2>
              <p class="small">{p.party} · {p.office_label}{p.district ? `, district ${p.district}` : ""}</p>
            </div>
          </header>
          {#if congressPending && p.office.startsWith("us_")}
            <p class="small pending">{congressLine}</p>
            {#if congress.phase === "error"}<button class="ghost sm" onclick={() => mine && startCongress(mine)}>Try again</button>{/if}
          {:else}
          <ul class="tags">
            {#each Object.entries(c.by_tag) as [t, n] (t)}
              <li>
                <b>{tagWords(t)}</b>
                <span>{n.sponsored + n.cosponsored} sponsored · {n.yes} yes · {n.no} no{n.not_voting ? ` · ${n.not_voting} didn't vote` : ""}</span>
              </li>
            {/each}
          </ul>
          {#if c.sponsored.length}
            <h3>Sponsored</h3>
            <ul class="items">
              {#each all.has(`s${p.id}`) ? sponsoredFirst(c.sponsored) : sponsoredFirst(c.sponsored).slice(0, FEW) as sp (sp.bill.deep_link)}
                <li>
                  <button class="bill-id" onclick={(e) => openBill(sp.bill, e.currentTarget)} aria-label={`Open ${sp.bill.identifier}, ${sp.bill.title}`}>{sp.bill.identifier}</button>
                  <span class="what"><span class="title">{sp.bill.title}</span><span class="sub">{sp.role === "primary" ? "Sponsored" : "Co-sponsored"}{sp.date ? `, ${day(sp.date)}` : ""}{matchNote(sp.match, p.name) ? ` · ${matchNote(sp.match, p.name)}` : ""}</span></span>
                </li>
              {/each}
            </ul>
            {#if c.sponsored.length > FEW}<button class="link" onclick={() => more(`s${p.id}`)}>{all.has(`s${p.id}`) ? "Show fewer" : `Show all ${c.sponsored.length}`}</button>{/if}
          {/if}
          {#if c.votes.length}
            <h3>Votes</h3>
            <ul class="items">
              {#each all.has(`v${p.id}`) ? c.votes : c.votes.slice(0, FEW) as v (v.citation.path + v.date + v.motion)}
                <li>
                  <button class="bill-id" onclick={(e) => openBill(v.bill, e.currentTarget)} aria-label={`Open ${v.bill.identifier}, ${v.bill.title}`}>{v.bill.identifier}</button>
                  <span class="what"><span class="title"><span class={`vote ${VOTE_CLASS[v.vote]}`}>{v.label}</span> {v.bill.title}</span><span class="sub">{v.motion}, {day(v.date)} · {v.outcome === "pass" ? "Passed" : v.outcome === "fail" ? "Failed" : v.outcome}{v.counts ? ` ${v.counts.yes}-${v.counts.no}` : ""}{matchNote(v.match, p.name) ? ` · ${matchNote(v.match, p.name)}` : ""}</span></span>
                </li>
              {/each}
            </ul>
            {#if c.votes.length > FEW}<button class="link" onclick={() => more(`v${p.id}`)}>{all.has(`v${p.id}`) ? "Show fewer" : `Show all ${c.votes.length}`}</button>{/if}
          {/if}
          {#if !c.sponsored.length && !c.votes.length}<p class="small">Nothing on your issues in the downloaded data yet.</p>{/if}
          {#if c.missed.roll_calls}<p class="small missed">{missedLine(c.missed)}</p>{/if}
          {#each c.notes as n (n)}<p class="small">{n}</p>{/each}
          {#each c.unmatched ?? [] as u (u.as_written)}<p class="small">Not counted, written "{u.as_written}": {u.reason}</p>{/each}
          {#if claude}
            <button class="ghost sm" onclick={() => ask(p)}>{copied === p.id ? "Copied: paste it in Claude" : "Ask Claude about this"}</button>
          {/if}
          {/if}
        </article>
      {/each}
    </div>

    <section class="feed" aria-labelledby="feed-h">
      <h2 id="feed-h">What they did on your issues</h2>
      {#if audit.feed.length}
        <ol>
          {#each audit.feed.slice(0, feedShown) as f, i (i)}
            <li>
              <span class="when">{day(f.date)}</span>
              <span class={`kind ${f.kind}`}>{FEED_LABEL[f.kind]}</span>
              <span class="what"><span class="title">{f.text}</span><span class="sub">{nameById.get(f.politician_id) ?? ""} · {f.citation.repo}/{f.citation.path}</span></span>
              <button class="ghost sm" onclick={(e) => openBill(f.bill, e.currentTarget)} aria-label={`Open ${f.bill.identifier}`}>Open {f.bill.identifier}</button>
            </li>
          {/each}
        </ol>
        {#if audit.feed.length > feedShown}
          <button class="ghost sm" onclick={() => (feedShown += 20)}>Show {Math.min(20, audit.feed.length - feedShown)} more</button>
          <span class="small">Showing {feedShown} of {audit.feed.length}</span>
        {/if}
      {:else}
        <p class="small">Nothing yet on your issues in the downloaded data.</p>
      {/if}
    </section>
  {/if}
{/if}

{#if open}
  <BillPanel bill={open} onclose={closeBill} />
{/if}

<style>
  .intro {
    margin: 8px 0 18px;
  }
  .intro h1 {
    margin: 0 0 10px;
  }
  .intro h1:focus {
    outline: none;
  }
  .steps {
    display: flex;
    gap: 18px;
    list-style: none;
    margin: 0;
    padding: 0;
    color: var(--gb-text-muted);
    font-size: 14px;
  }
  .steps li {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .steps li[aria-current="step"] {
    color: var(--gb-text);
    font-weight: 600;
  }
  .steps .n {
    display: inline-grid;
    place-items: center;
    width: 22px;
    height: 22px;
    border-radius: 50%;
    border: 1px solid var(--gb-border-strong);
    font-size: 12px;
  }
  .steps li[aria-current="step"] .n {
    background: var(--gb-primary);
    border-color: var(--gb-primary);
    color: var(--gb-on-primary, #fff);
  }
  .pane {
    background: var(--app-pane);
    border: 1px solid var(--app-pane-border);
    border-radius: var(--gb-radius-lg, 16px);
    box-shadow: var(--app-lift);
    padding: 20px 22px;
    margin: 0 0 16px;
  }
  .lede {
    margin: 0 0 14px;
    color: var(--gb-text-muted);
  }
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
  .field select {
    max-width: 420px;
  }
  .grid .field select {
    max-width: 100%;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 14px;
  }
  .address {
    margin: 6px 0 4px;
  }
  .address summary {
    cursor: pointer;
    color: var(--gb-link, var(--gb-primary));
  }
  .notice {
    font-size: 13px;
    color: var(--gb-text-muted);
    margin: 10px 0;
  }
  .row {
    display: flex;
    gap: 10px;
    align-items: center;
  }
  .row input {
    flex: 1;
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 10px;
    margin-top: 18px;
  }
  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-bottom: 14px;
  }
  .chip {
    font: inherit;
    text-transform: capitalize;
    padding: 6px 14px;
    border-radius: var(--gb-radius-pill);
    border: 1px solid var(--gb-border-strong);
    background: none;
    color: var(--gb-text);
    cursor: pointer;
  }
  .chip[aria-pressed="true"] {
    background: var(--gb-primary);
    border-color: var(--gb-primary);
    color: var(--gb-on-primary, #fff);
  }
  .getting {
    list-style: none;
    padding: 0;
    margin: 0;
  }
  .getting li {
    display: flex;
    justify-content: space-between;
    padding: 10px 0;
    border-bottom: 1px solid var(--gb-border);
  }
  .bar {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
    margin-bottom: 14px;
  }
  .bar .lede {
    margin: 0;
    text-transform: none;
  }
  .cards {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(300px, 1fr));
    gap: 14px;
  }
  .card {
    background: var(--app-pane);
    border: 1px solid var(--app-pane-border);
    border-radius: var(--gb-radius-lg, 16px);
    box-shadow: var(--app-lift);
    padding: 16px 18px;
  }
  .card h2 {
    margin: 0 0 4px;
    font-size: 20px;
  }
  .coverage {
    font-size: 13px;
    color: var(--gb-text-muted);
    margin: 0 0 14px;
  }
  .gaps {
    border: 1px solid var(--gb-border-strong);
    border-left: 4px solid var(--gb-warn, #b7791f);
    border-radius: var(--gb-radius);
    background: var(--app-pane);
    padding: 10px 14px;
    margin: 0 0 14px;
  }
  .gaps p {
    margin: 0 0 4px;
  }
  .coverage p {
    margin: 0 0 2px;
  }
  .card header {
    display: flex;
    gap: 12px;
    align-items: center;
    margin-bottom: 10px;
  }
  .card header .small {
    margin: 0;
  }
  .badge {
    display: grid;
    place-items: center;
    width: 44px;
    height: 44px;
    border-radius: 50%;
    background: var(--app-inset);
    border: 1px solid var(--gb-border);
    font-weight: 700;
    flex: none;
  }
  .card h3 {
    font-size: 13px;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--gb-text-muted);
    margin: 14px 0 6px;
  }
  .tags,
  .items,
  .feed ol {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .tags li {
    display: flex;
    justify-content: space-between;
    gap: 10px;
    font-size: 14px;
    padding: 4px 0;
    border-bottom: 1px solid var(--gb-border);
  }
  .tags b {
    text-transform: capitalize;
  }
  .tags span {
    color: var(--gb-text-muted);
    font-variant-numeric: tabular-nums;
  }
  .items li,
  .feed li {
    display: flex;
    gap: 10px;
    align-items: baseline;
    padding: 6px 0;
  }
  .bill-id {
    font: inherit;
    font-weight: 700;
    background: none;
    border: none;
    padding: 0;
    color: var(--gb-link, var(--gb-primary));
    text-decoration: underline;
    cursor: pointer;
    flex: none;
  }
  .title {
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    overflow: hidden;
  }
  .pending {
    margin: 4px 0 0;
  }
  .what {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-width: 0;
  }
  .sub {
    font-size: 12px;
    color: var(--gb-text-muted);
    overflow-wrap: anywhere;
  }
  .vote {
    font-weight: 700;
  }
  .vote.yes {
    color: var(--gb-success, #1e8e3e);
  }
  .vote.no {
    color: var(--gb-danger, #c0392b);
  }
  .vote.nv {
    color: var(--gb-text-muted);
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
  .missed {
    margin: 12px 0 8px;
  }
  .feed {
    background: var(--app-pane);
    border: 1px solid var(--app-pane-border);
    border-radius: var(--gb-radius-lg, 16px);
    box-shadow: var(--app-lift);
    padding: 18px 20px;
    margin: 16px 0;
  }
  .feed h2 {
    margin: 0 0 8px;
  }
  .feed li {
    border-bottom: 1px solid var(--gb-border);
  }
  .when {
    font-variant-numeric: tabular-nums;
    color: var(--gb-text-muted);
    font-size: 13px;
    flex: none;
    width: 88px;
  }
  .kind {
    flex: none;
    font-size: 12px;
    font-weight: 700;
    padding: 2px 8px;
    border-radius: var(--gb-radius-pill);
    background: var(--app-inset);
    width: 82px;
    text-align: center;
  }
  .error {
    color: var(--gb-danger, #c0392b);
  }
</style>
