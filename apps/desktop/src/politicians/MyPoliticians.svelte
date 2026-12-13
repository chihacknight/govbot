<script lang="ts">
  // My Politicians: where you live (districts, never an address), what you care about, the
  // data for it, then a card per politician and a feed of what they did on your issues.
  // Everything is read from this computer. Network calls happen only on the person's word: the
  // address lookup when they ask for it (src-tauri/src/politicians.rs), the rosters for the state
  // they settle on, and the downloads they start with "Get the data" (Congress included; on a
  // later visit Congress waits for its own button).
  //
  // Anything that runs for a while (audit, re-scoring, the Congress job) checks `gen` after it
  // awaits: Change and Forget me bump it, so work for an older setup never writes or shows.
  import { plainNotes } from "../home/notes.ts";
  import { coverageSections } from "../home/coverage.ts";
  import Sources from "../home/Sources.svelte";
  import { forgetRanks, ranking } from "../home/chambers.svelte.ts";
  import JourneyPanel from "../home/JourneyPanel.svelte";
  import type { StepDef } from "../home/journey.ts";
  import { allJobs, onRetry, setJourney } from "../jobs.svelte.ts";
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import { tick, type Snippet } from "svelte";
  import BillPanel from "../explorer/BillPanel.svelte";
  import type { BillRef } from "../explorer/explorer.ts";
  import type { Person, Roster } from "../explorer/people.ts";
  import { day, FEED_LABEL, askClaude, billRef, byOffice, coverageLine, gaps, initials, matchNote, missedLine, readAudit, sourceLine, sponsoredFirst, type Audit } from "./audit.ts";
  import { ISSUES, MINE_KEY, chipText, OURS_KEY, definitionsChanged, mergeOurs, fromLocate, issueTag, ownOf, pickSeat, presetsOf, readMine, sameIssues, scoredKey, seats, tagProgress, sameWhere, saveBlocker, whatChanged, type Mine } from "./mine.ts";
  import { congress, getCongress, resetCongress } from "./congress.svelte.ts";

  type Props = {
    /** Everything Govbot can download, and whether its current session is here. */
    jurisdictions: { code: string; name: string; have: boolean }[];
    /** Download (or update) a jurisdiction's current session; "" when it worked. */
    download: (code: string) => Promise<string>;
    /** The latest progress line of a running download. */
    progress: (code: string) => string | undefined;
    /** Govbot is connected to Claude Desktop or Claude Code, so "Ask Claude" can be offered. */
    claude: boolean;
    /** Home's own cards (scorecards, recommended updates) in place of this tab's, given the
     *  audit, the person's issues and a way to open a bill in the panel. */
    dashboard?: Snippet<[Audit, string[], (b: BillRef) => void]>;
  };
  let { jurisdictions, download, progress, claude, dashboard }: Props = $props();

  const saved = readMine(localStorage.getItem(MINE_KEY));
  let mine = $state<Mine | null>(saved);
  type Step = "where" | "issues" | "get" | "done";
  let step = $state<Step>(saved ? "get" : "where");
  // The setup being filled in; saved only when it's finished.
  let draft = $state<Mine>(saved ? { ...saved } : { state: "", lower: "", upper: "", cd: "", issues: [] });

  const states = $derived(jurisdictions.filter((j) => /^[a-z]{2}$/.test(j.code)).sort((a, b) => a.name.localeCompare(b.name)));
  const haveCode = (code: string) => !!jurisdictions.find((j) => j.code === code)?.have;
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
    // After a pause, so arrowing through the state list doesn't download a roster per state.
    if ((step !== "where" && step !== "issues") || !draft.state || rosters[draft.state]) return;
    const code = draft.state;
    const t = setTimeout(() => void loadRosters(code), 600);
    return () => clearTimeout(t);
  });

  const lowerSeats = $derived(rosters[draft.state] ? seats(rosters[draft.state], "lower") : []);
  const upperSeats = $derived(rosters[draft.state] ? seats(rosters[draft.state], "upper") : []);
  const cdSeats = $derived(rosters.us ? seats(rosters.us, "lower", draft.state) : []);
  // A chamber with no seats in the roster (Nebraska has one house; DC none) isn't asked for.
  const rosterReady = $derived(!!rosters[draft.state] && !rosterBusy);
  const whereDone = $derived(
    !!draft.state && rosterReady && (!!draft.lower || !lowerSeats.length) && (!!draft.upper || !upperSeats.length) && (!!draft.cd || !cdSeats.length),
  );

  // Where you live, as one box: open while it's being filled in, then a result line with (Change).
  // Collapsed again as soon as every district is known.
  let whereEditing = $state(!saved);
  let issuesOpen = $state(!saved);
  let lookupFound = $state(false);
  let wasDone = false;
  $effect(() => {
    const d = whereDone;
    if (d && !wasDone) whereEditing = false;
    wasDone = d;
  });
  const whereShown = $derived(!whereEditing && (whereDone || (!!mine && sameWhere(mine, draft))));
  const changed = $derived(whatChanged(mine, draft, haveCode(draft.state)) !== "nothing");
  const blocker = $derived(
    saveBlocker({
      stateName: nameOf(draft.state),
      state: draft.state,
      editing: !!mine,
      placeSaved: !!mine && sameWhere(mine, draft),
      changed,
      rosterBusy,
      rosterReady,
      rosterError: !!rosterError,
      seats: { lower: lowerSeats.length, upper: upperSeats.length, cd: cdSeats.length },
      picked: { lower: !!draft.lower, upper: !!draft.upper, cd: !!draft.cd },
      issues: draft.issues.length,
    }),
  );

  // The address lookup: the click is the consent; the text is dropped once it's answered.
  let address = $state("");
  let wardNearLine = $state(false);
  let wardNote = $state("");
  let looking = $state(false);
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
      if (!rosters[got.state]) {
        lookupStatus = `Getting ${nameOf(got.state)}'s list of officials…`;
        await loadRosters(got.state);
        if (!rosters[got.state]) throw new Error(rosterError.replace(/^Error: /, "") || `Couldn't get ${nameOf(got.state)}'s list of officials.`);
      }
      const st = rosters[got.state] ?? [];
      const us = rosters.us ?? [];
      // The roster's spelling of each district; one the lookup didn't find keeps the person's pick.
      const found = {
        lower: pickSeat(got.lower, seats(st, "lower")),
        upper: pickSeat(got.upper, seats(st, "upper")),
        cd: pickSeat(got.cd, seats(us, "lower", got.state)),
      };
      draft = {
        ...draft,
        state: got.state,
        lower: found.lower || (sameState ? draft.lower : ""),
        upper: found.upper || (sameState ? draft.upper : ""),
        cd: found.cd || (sameState ? draft.cd : ""),
      };
      // Chicago: the ward comes from the point, looked up on this computer; the point isn't kept.
      draft.ward = undefined;
      wardNearLine = false;
      wardNote = "";
      if (got.point && got.state === "il") {
        try {
          const w = JSON.parse(await invoke<string>("locate_ward", { state: got.state, lower: draft.lower, upper: draft.upper, cd: draft.cd, lat: got.point.lat, lon: got.point.lon })) as { ward: string; near_line: boolean; note: string };
          draft.ward = w.ward || undefined;
          wardNearLine = w.near_line;
          wardNote = w.note;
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
        whereEditing = false;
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
  let getError = $state("");
  let getting = $state(false);
  // Then each jurisdiction's bills are scored against the issues on this computer
  // (`govbot tag`, a few minutes each); its lines arrive as "govbot-progress" for "tag:<code>".
  let tagLine = $state<Record<string, string>>({});
  let tagDone = $state<Record<string, boolean>>({});
  $effect(() => {
    const off = listen<{ code: string; line: string }>("govbot-progress", (e) => {
      const m = /^tag:(.+)$/.exec(e.payload.code);
      if (!m || m[1] === "usa") return; // Congress's lines are congress.svelte.ts's
      const said = tagProgress(e.payload.line.trim());
      if (said) tagLine = { ...tagLine, [m[1]]: said };
    });
    return () => void off.then((f) => f());
  });
  /** The person asked for the data in this session, so Congress may download without asking again. */
  let startedHere = $state(false);
  async function getData() {
    if (getting) return;
    getting = true;
    getError = "";
    startedHere = true;
    const g = gen;
    const f = forgets;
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
      const answer = JSON.parse(await invoke<string>("my_tag", { code, tags: draft.issues, own: ownOf(draft), journeyId: journeyOf(draft) }));
      noteOurs(f, answer);
      if (g !== gen) return;
      draft.presets = presetsOf(answer);
      tagDone = { ...tagDone, [code]: true };
    } catch (e) {
      if (g === gen) getError = `Finding ${nameOf(code)}'s bills on your issues: ${e}`;
      getting = false;
      return;
    }
    await tagChicago(g, draft);
    if (g !== gen) return;
    draft.scored = scoredKey(draft);
    getting = false;
    finish(true);
  }

  /** A Chicago ward: the City Council's matters on the issues too (after the state). Best effort: when the
   *  council's data isn't on this computer yet the Chicago card says it has nothing scored. */
  async function tagChicago(g: number, setup: Mine) {
    // The setup being worked on (the saved one when refreshing), never an edit still in the form.
    if (!setup.ward || g !== gen) return;
    try {
      noteOurs(forgets, JSON.parse(await invoke<string>("my_tag", { code: "chi", tags: setup.issues, own: ownOf(setup), journeyId: journeyOf(setup) })));
    } catch {
      // Not downloaded, or stopped: the card explains.
    }
  }
  async function chicagoThenFinish() {
    getting = true;
    const g = gen;
    await tagChicago(g, draft);
    getting = false;
    if (g === gen) finish(true);
  }
  $effect(() => {
    // A returning person whose data is all here goes straight to the dashboard.
    // Same state and issues as last scored: the definitions check on the dashboard decides
    // whether anything needs scoring again (govbot's built-ins may have improved meanwhile).
    if (step === "get" && mine?.scored && !getting && sameIssues(mine, draft) && haveCode(draft.state)) finish(false);
  });

  // Congress, once the state's cards are up; it keeps going on other tabs, and a visit that
  // finds it unfinished starts it again.
  const congressPending = $derived(!!mine && mine.congress !== scoredKey(mine));
  function startCongress(m: Mine) {
    journeyOf(m);
    getCongress({ key: scoredKey(m), tags: m.issues, own: ownOf(m) }, () => haveCode("usa"), download);
  }
  // Congress downloads by itself only when the person started the data in this session, or it
  // is already here (scoring it is local); otherwise its cards ask first.
  const congressAuto = $derived(startedHere || haveCode("usa"));
  $effect(() => {
    if (step === "done" && mine && checked && !refreshing && congressPending && congressAuto && congress.phase !== "error") startCongress(mine);
  });

  // Once a visit, before Congress starts (both write govbot.yml): bring the issue definitions
  // up to date. When govbot's built-in definitions changed since the bills were scored, the
  // last look stays on screen while the state is scored again; Congress then follows, as its
  // scored setup no longer matches.
  const REFRESHING = "Govbot's definitions of your issues were improved, so it is finding the bills on them again (a few minutes).";
  let checked = $state(false);
  let checking = false;
  let refreshing = $state(false);
  $effect(() => {
    if (step === "done" && mine && !checked && !checking) void recheck(mine);
  });
  async function recheck(m: Mine) {
    const g = gen;
    const f = forgets;
    checking = true;
    try {
      const answer = JSON.parse(await invoke<string>("my_issues", { tags: m.issues, own: ownOf(m) }));
      noteOurs(f, answer);
      if (g !== gen || !definitionsChanged(m, answer)) return;
      refreshing = true;
      const got = JSON.parse(await invoke<string>("my_tag", { code: m.state, tags: m.issues, own: ownOf(m), journeyId: journeyOf(m) }));
      noteOurs(f, got);
      if (g !== gen) return;
      await tagChicago(g, m);
      if (g !== gen) return;
      const next: Mine = { ...m, presets: presetsOf(got) ?? presetsOf(answer) };
      next.scored = scoredKey(next);
      localStorage.setItem(MINE_KEY, JSON.stringify(next));
      mine = next;
      void runAudit(next);
    } catch {
      // The last look stays; the next visit tries again.
    } finally {
      if (g === gen) {
        refreshing = false;
        checking = false;
        checked = true;
      }
    }
  }
  $effect(() => {
    // Done: the cards fill in from a fresh audit.
    if (mine && congressPending && congress.phase === "done" && congress.key === scoredKey(mine)) {
      mine = { ...mine, congress: congress.key };
      void runAudit(mine);
    }
  });
  const congressAsk = $derived(congressPending && !congressAuto && congress.phase === "idle");
  const congressLine = $derived(
    congressAsk
      ? "Congress's bills aren't on this computer yet."
      : congress.phase === "error"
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
  // The setup's generation: see the note at the top.
  let gen = 0;
  /** Stop everything running for the current setup: it finishes without writing or showing. */
  function stopWork() {
    gen++;
    auditRun++;
    auditing = false;
    refreshing = false;
    checking = false;
    resetCongress();
    void invoke("my_cancel").catch(() => {});
  }
  /** Show the dashboard for `draft`. `fresh`: its bills were just scored, so the definitions
   *  check can be skipped. */
  function finish(fresh: boolean) {
    stopWork();
    forgetError = "";
    const m: Mine = { ...draft, lastViewed: new Date().toISOString() };
    localStorage.setItem(MINE_KEY, JSON.stringify(m));
    mine = m;
    audit = null;
    auditError = "";
    checked = fresh;
    void go("done");
  }
  // Saving the setup again. The same place and issues change nothing (the look on screen, a score or
  // an audit in progress carry on); other districts need a new audit only, the bills being scored
  // already; anything else gets the data and scores it.
  function save() {
    const what = whatChanged(mine, draft, haveCode(draft.state));
    if (what === "nothing") {
      void go("done");
      return;
    }
    if (what === "districts") {
      // A ward newly found: the council's matters get scored too.
      if (draft.ward && draft.ward !== mine?.ward) {
        stopWork();
        tagDone = { ...tagDone, [draft.state]: true }; // the state's bills are scored already (same issues)
        void go("get");
        void chicagoThenFinish();
      } else {
        finish(true);
      }
      return;
    }
    stopWork();
    void go("get");
    void getData();
  }
  function change() {
    // Opening the form stops nothing: a setup that ends up unchanged keeps what is running.
    draft = { ...mine! };
    getError = "";
    tagDone = {};
    tagLine = {};
    confirmForget = false; // a question about the old setup
    whereEditing = false;
    issuesOpen = false;
    lookupFound = false;
    lookupNote = "";
    lookupError = "";
    address = "";
    void go("where");
  }
  /** Leave the form without writing anything. */
  function cancelEdit() {
    if (!mine) return;
    draft = { ...mine };
    lookupFound = false;
    lookupNote = "";
    lookupError = "";
    address = "";
    void go("done");
  }
  /** Back to the saved districts after starting to change them. */
  function keepPlace() {
    if (!mine) return;
    draft = { ...draft, state: mine.state, lower: mine.lower, upper: mine.upper, cd: mine.cd, ward: mine.ward };
    wardNearLine = false;
    wardNote = "";
    lookupFound = false;
    lookupNote = "";
    whereEditing = false;
  }
  // Topics govbot added for this tab, remembered even when the setup changed meanwhile (Change),
  // but not once Forget me was asked for (`forgets`): that run's topics were removed already.
  let forgets = 0;
  function noteOurs(f: number, answer: unknown) {
    if (f === forgets) localStorage.setItem(OURS_KEY, JSON.stringify(mergeOurs(localStorage.getItem(OURS_KEY), answer)));
  }
  let confirmForget = $state(false);
  let forgetError = $state("");
  function forget() {
    stopWork();
    forgets++;
    confirmForget = false;
    // The topics this tab added come out of govbot.yml (after the running work stopped; the
    // app waits for any definitions step still going). Tag files made for them stay.
    const saved = mergeOurs(localStorage.getItem(OURS_KEY), null);
    localStorage.removeItem(OURS_KEY);
    forgetError = "";
    invoke<string>("my_forget", { saved }).catch((e) => {
      forgetError = `Your setup is forgotten, but Govbot couldn't take your issues out of govbot.yml: ${e}`;
    });
    localStorage.removeItem(MINE_KEY);
    localStorage.removeItem(AUDIT_KEY);
    forgetRanks();
    mine = null;
    audit = null;
    auditError = "";
    checked = false;
    startedHere = false;
    draft = { state: "", lower: "", upper: "", cd: "", issues: [] };
    tagDone = {};
    tagLine = {};
    address = "";
    whereEditing = true;
    issuesOpen = true;
    lookupFound = false;
    lookupError = "";
    lookupNote = "";
    getError = "";
    other = "";
    feedShown = 20;
    all = new Set();
    void go("where");
  }

  // The dashboard: one `govbot audit` per visit, read from this computer.
  let audit = $state.raw<Audit | null>(null);
  let auditError = $state("");
  let auditing = $state(false);
  // `govbot audit` reads every downloaded bill, which can take a minute, so the last answer
  // for the same districts and issues is kept and shown at once while a fresh one is read.
  const AUDIT_KEY = "govbot-my-politicians-audit";
  const auditKey = (m: Mine) => JSON.stringify([m.state, m.lower, m.upper, m.cd, m.ward ?? "", m.issues]);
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
      const text = await invoke<string>("my_audit", { state: m.state, lower: m.lower, upper: m.upper, cd: m.cd, ward: m.ward ?? "", tags: m.issues, journeyId: journeyOf(m) });
      if (run !== auditRun) return; // a newer look, or a newer setup (Change, Forget me), replaces this one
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

  // "Sort them now" on a coverage note: find that place's bills on the issues, then look again.
  let sorting = $state<Record<string, boolean>>({});
  let sortError = $state<Record<string, string>>({});
  async function sortNow(code: string) {
    const m = mine;
    if (!m || sorting[code]) return;
    sorting = { ...sorting, [code]: true };
    const { [code]: _, ...rest } = sortError;
    sortError = rest;
    try {
      noteOurs(forgets, JSON.parse(await invoke<string>("my_tag", { code, tags: m.issues, own: ownOf(m) })));
      if (mine === m) void runAudit(m);
    } catch (e) {
      sortError = { ...sortError, [code]: String(e) };
    } finally {
      sorting = { ...sorting, [code]: false };
    }
  }
  // The whole path as steps, for the journey panel (JourneyPanel reads each step's state from
  // the app's jobs, by key): first run and the work that keeps going after it.
  /** This setup's journey: its jobs, and only its, make up the steps. */
  function journeyOf(m: Mine): string {
    const id = `home:${auditKey(m)}`;
    setJourney(id);
    return id;
  }
  const journeyDefs = $derived.by((): StepDef[] => {
    const m = step === "get" ? draft : mine;
    const code = m?.state;
    if (!m || !code || (step !== "get" && step !== "done")) return [];
    const journey = `home:${auditKey(m)}`;
    const name = nameOf(code);
    const rankedAll = ranking.offices.length > 0 && !ranking.pending.length && ranking.offices.every((o) => ranking.chambers[o]);
    const defs: StepDef[] = [
      { id: "get", label: `Downloading ${name}`, doneLabel: `Downloaded ${name}`, match: (k) => k === `download:${code}:current`, already: haveCode(code) ? "already on this computer" : undefined },
      {
        id: "tag",
        label: "Finding bills on your issues",
        doneLabel: "Found the bills on your issues",
        doing: `Finding bills on ${issueWords(m.issues)}`,
        match: (k) => k.startsWith(`tag:${code}|`),
        journey,
        already: tagDone[code] || (step === "done" && !refreshing) ? "done" : undefined,
      },
      { id: "audit", label: "Checking what your politicians did", doneLabel: "Checked what your politicians did", match: (k) => k.startsWith(`audit:${code}|`), journey, already: audit && !auditing ? "done" : undefined },
      {
        id: "rank",
        label: "Ranking against their chambers",
        doneLabel: "Ranked against their chambers",
        match: (k) => k.startsWith(`chamber:${code}:`),
        journey,
        parts: ranking.offices.length || undefined,
        partUnit: "chambers",
        complete: rankedAll,
        already: rankedAll ? "kept from last time" : undefined,
      },
      {
        id: "congress",
        label: "Congress",
        match: (k) => k === "download:usa:current" || k.startsWith("tag:usa|"),
        journey,
        parts: haveCode("usa") ? 1 : 2,
        partUnit: "parts",
        doing: (k) => (k.startsWith("tag:usa|") ? `Finding Congress's bills on ${issueWords(m.issues)}` : undefined),
        already: !congressPending ? "ready" : undefined,
        skip: congressAsk ? "waiting for you to ask" : undefined,
      },
    ];
    if (m.ward) defs.push({ id: "chicago", label: "Chicago City Council", match: (k) => k.startsWith("download:chi:") || k.startsWith("tag:chi|"), journey, doing: (k) => (k.startsWith("tag:chi|") ? `Finding Chicago council matters on ${issueWords(m.issues)}` : undefined), already: "read with your politicians" });
    return defs;
  });
  /** Is that place's bills being sorted right now (the journey panel shows it)? Then its "Sort them now" waits. */
  const sortingNow = (code: string): boolean => allJobs().some((j) => j.state === "running" && j.key.startsWith(`tag:${code}|`));
  /** "Housing, Transit and Policing" */
  function issueWords(tags: string[]): string {
    const w = tags.map(chipText);
    return w.length > 1 ? `${w.slice(0, -1).join(", ")} and ${w.at(-1)}` : (w[0] ?? "your issues");
  }
  // Retry from the panel or the header list: ask again; the app attaches to the same job.
  onRetry("audit:", () => {
    auditError = "";
    if (mine) void runAudit(mine);
  });
  onRetry("tag:", (j) => {
    if (j.key.startsWith("tag:usa|")) {
      if (mine) startCongress(mine);
    } else if (step === "get") void getData();
    else if (mine) void recheck(mine);
  });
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
  let copyFailed = $state("");
  async function ask(p: Audit["politicians"][number]["politician"]) {
    try {
      await navigator.clipboard.writeText(askClaude(p, mine?.issues ?? []));
      copied = p.id;
      copyFailed = "";
      setTimeout(() => copied === p.id && (copied = ""), 2500);
    } catch {
      copyFailed = p.id;
    }
  }
  const tagWords = (t: string) => t.replace(/-/g, " ");
  // Each card shows its newest few of each list; "Show all" opens the rest.
  const FEW = 4;
  let feedShown = $state(20);
  let all = $state(new Set<string>());
  /** Open or fold a card's list; opening moves focus to the first newly shown row. */
  async function more(k: string) {
    const next = new Set(all);
    const opening = !next.has(k);
    if (opening) next.add(k);
    else next.delete(k);
    all = next;
    if (opening) {
      await tick();
      document.getElementById(`${k}-${FEW}`)?.focus();
    }
  }
  async function moreFeed() {
    const first = feedShown;
    feedShown += 20;
    await tick();
    document.getElementById(`feed-${first}`)?.focus();
  }
  const placeName = (code: string) => (code === "usa" ? "Congress" : nameOf(code));

  // One live region for what's happening, always on the page, so screen readers hear changes.
  // The seats the person gave at setup: a state without a chamber leaves one out, and the
  // dashboard then says so plainly rather than calling the card missing.
  const seatsGiven = $derived(mine ? { state_house: !!mine.lower, state_senate: !!mine.upper, us_house: !!mine.cd } : {});
  const announce = $derived.by(() => {
    if (step === "where" && draft.state && rosterBusy) return `Reading who holds each seat in ${nameOf(draft.state)}.`;
    if (step === "get" && getting) {
      const st = nameOf(draft.state);
      return tagLine[draft.state] ? `Finding ${st}'s bills on your issues. This takes a few minutes.` : `Downloading ${st}'s bills.`;
    }
    if (step !== "done") return "";
    if (refreshing) return REFRESHING;
    if (auditing) return audit ? "Checking the data on this computer for anything new." : "Checking what your politicians did on your issues.";
    if (copied) return "Copied the question. Paste it in Claude.";
    if (congressPending && congress.phase === "downloading") return "Getting Congress data: downloading its bills.";
    if (congressPending && congress.phase === "tagging") return "Getting Congress data: finding its bills on your issues.";
    if (congress.phase === "done") return "Congress data is ready; the Congress cards are filled in.";
    // What the cards can't show, said once when the look arrives.
    if (audit) return gaps(audit, nameOf(audit.state), seatsGiven).join(" ");
    return "";
  });
</script>

<p class="sr" aria-live="polite">{announce}</p>

<div class="intro">
  <h1 bind:this={heading} tabindex="-1">
    {step === "done" ? "Your politicians" : step === "get" ? "Getting your politicians" : mine ? "Change your setup" : "Audit your politicians"}
  </h1>
</div>

{#snippet wardBox()}
  {#if draft.ward}
    <p class="note ward">Chicago ward {draft.ward}, from the City of Chicago's ward map (<a href="https://data.cityofchicago.org/d/p293-wvbd" target="_blank" rel="noopener">source</a>), matched on this computer.{#if wardNearLine} Your address is close to a ward line, so check the ward on <a href="https://www.chicago.gov/city/en/depts/dgs/provdrs/ward_boundaries.html" target="_blank" rel="noopener">chicago.gov</a>.{/if}</p>
  {:else if wardNote}<p class="note ward">{wardNote}</p>{/if}
{/snippet}

{#if step === "where" || step === "issues"}
  {#if forgetError}<p class="error" role="alert">{forgetError}</p>{/if}
  <section class="pane">
    {#if mine}<p class="editing">You are editing. Nothing changes until you press Save changes.</p>{/if}
    <h2 class="sec">Where do you live?</h2>
    {#if whereShown}
      <div class="result" role="group" aria-label="Where you live">
        <p class="found">
          <strong>{[nameOf(draft.state), draft.lower && `State House ${draft.lower}`, draft.upper && `State Senate ${draft.upper}`, draft.cd && `U.S. House ${draft.cd}`, draft.ward && `Chicago ward ${draft.ward}`].filter(Boolean).join(" · ")}</strong>
          <button class="link" onclick={() => (whereEditing = true)}>(Change)</button>
        </p>
        {#if lookupFound}<p class="small">Found from your address. The address was not saved.</p>{/if}
        {@render wardBox()}
      </div>
    {:else}
      <div class="choices">
        <form class="address-form" onsubmit={(e) => e.preventDefault()}>
          <h3>Look up by address</h3>
          <label class="field" for="address">Your address (street, city, state, ZIP)</label>
          <input id="address" type="text" bind:value={address} placeholder="Street, city, state, ZIP" aria-describedby="address-notice" autocomplete="off" spellcheck="false" />
          <div class="row">
            <button type="button" class="primary sm" disabled={looking || !address.trim()} onclick={() => void lookUp()}>{looking ? "Looking up…" : "Send to the Census and find my districts"}</button>
            {#if looking}<span class="small" role="status">{lookupStatus}</span>{/if}
          </div>
          <p class="notice" id="address-notice">Govbot asks the U.S. Census which districts this address is in. The address is sent once and not saved. Only your districts are kept.</p>
          {#if lookupError}<p class="error" role="alert">{lookupError}</p>{/if}
        </form>
        <div class="by-hand">
          <h3>Or choose by hand</h3>
          <label class="field">
            <span>State</span>
            <select bind:value={draft.state} onchange={() => { draft.lower = draft.upper = draft.cd = ""; draft.ward = undefined; wardNearLine = false; wardNote = ""; lookupFound = false; lookupNote = ""; }}>
              <option value="" disabled>Choose a state</option>
              {#each states as s (s.code)}<option value={s.code}>{s.name}</option>{/each}
            </select>
          </label>
          {#if mine && draft.state !== mine.state}<p class="small">Changing the state clears your districts until you pick the new ones.</p>{/if}
          {#if draft.state}
            {#if rosterBusy}
              <p class="note">Reading who holds each seat in {nameOf(draft.state)}…</p>
            {:else if rosterError}
              <p class="error" role="alert">{rosterError.replace(/^Error: /, "")}</p>
              <button class="ghost sm" onclick={() => loadRosters(draft.state)}>Try again</button>
            {:else}
              {#if lowerSeats.length}
                <label class="field">
                  <span>State House district</span>
                  <select bind:value={draft.lower}>
                    <option value="" disabled>Choose</option>
                    {#each lowerSeats as s (s.district)}<option value={s.district}>{s.district} · {s.holder}</option>{/each}
                  </select>
                </label>
              {/if}
              {#if upperSeats.length}
                <label class="field">
                  <span>State Senate district</span>
                  <select bind:value={draft.upper}>
                    <option value="" disabled>Choose</option>
                    {#each upperSeats as s (s.district)}<option value={s.district}>{s.district} · {s.holder}</option>{/each}
                  </select>
                </label>
              {/if}
              {#if cdSeats.length}
                <label class="field">
                  <span>U.S. House district</span>
                  <select bind:value={draft.cd}>
                    <option value="" disabled>Choose</option>
                    {#each cdSeats as s (s.district)}<option value={s.district}>{s.district} · {s.holder}</option>{/each}
                  </select>
                </label>
              {/if}
              {#each [[lowerSeats, `${nameOf(draft.state)}'s list of legislators has no State House (or Assembly) seats, so that card is left out.`], [upperSeats, `${nameOf(draft.state)}'s list of legislators has no State Senate seats, so that card is left out.`], [cdSeats, rosters.us?.length ? `Congress's list has no U.S. House seat for ${nameOf(draft.state)}, so that card is left out.` : "Congress's list of members isn't on this computer, so the U.S. House card is left out."]] as [list, note] (note)}
                {#if !(list as unknown[]).length}<p class="small">{note}</p>{/if}
              {/each}
            {/if}
          {/if}
        </div>
      </div>
      {#if lookupFound}<p class="small">Found from your address. The address was not saved.</p>{/if}
      {#if lookupNote}<p class="note" role="status">{lookupNote}</p>{/if}
      {@render wardBox()}
      {#if mine && !sameWhere(mine, draft)}
        <button class="link" onclick={keepPlace}>(Keep my saved place)</button>
      {/if}
    {/if}

    {#if whereShown}
      <h2 class="sec">What do you care about?</h2>
      {#if mine && !issuesOpen}
        <p class="found">
          <strong>{draft.issues.map(chipText).join(", ") || "None chosen"}</strong>
          <button class="link" onclick={() => (issuesOpen = true)}>(Change)</button>
        </p>
      {:else}
        <p class="lede">Choose a few. Govbot finds the bills about them on your computer.</p>
        <div class="chips" role="group" aria-label="Issues">
          {#each ISSUES as t (t)}
            <button class="chip" aria-pressed={draft.issues.includes(t)} onclick={() => toggle(t)}>{#if draft.issues.includes(t)}<span aria-hidden="true">✓&nbsp;</span>{/if}{chipText(t)}</button>
          {/each}
          {#each draft.issues.filter((t) => !(ISSUES as readonly string[]).includes(t)) as t (t)}
            <button class="chip" aria-pressed="true" onclick={() => toggle(t)}><span aria-hidden="true">✓&nbsp;</span>{chipText(t)}</button>
          {/each}
        </div>
        <form class="row" onsubmit={(e) => { e.preventDefault(); addOther(); }}>
          <input type="text" bind:value={other} placeholder="Something else, e.g. renter protections" aria-label="Another issue" />
          <button class="ghost sm" disabled={!issueTag(other)}>Add</button>
        </form>
      {/if}
    {/if}

    <div class="actions">
      {#if mine}<button class="ghost" onclick={cancelEdit}>Cancel</button>{/if}
      <button class="primary" disabled={!!blocker} aria-describedby="save-why" onclick={save}>{mine ? "Save changes" : "Show my politicians"}</button>
    </div>
    <p class="why" id="save-why">
      {blocker}
      {#if rosterError && draft.state && !rosterBusy}<button class="link" onclick={() => loadRosters(draft.state)}>Try again</button>{/if}
    </p>
    <p class="small">Your address is never stored. Govbot keeps your state and districts, your issues, and the bills it found, all on this computer. Forget me removes them.</p>
  </section>
{:else if step === "get"}
  <section class="pane">
    <p class="lede">
      Govbot downloads {nameOf(draft.state)}'s current session and who holds each seat, then finds the bills on your issues: a few
      minutes. Finding them happens on this computer; the first time, Govbot also downloads the model it uses for that (about 90 MB).
      Congress follows while you look at your state's politicians.
    </p>
    <JourneyPanel defs={journeyDefs} />
    {#if getError && !getting}<p class="error" role="alert">Didn't finish: {getError}</p>{/if}
    <div class="actions">
      <button class="ghost" onclick={() => go("where")} disabled={getting}>Back</button>
      {#if !getting && (getError || !startedHere)}<button class="primary" onclick={getData}>{getError ? "Try again" : "Continue getting the data"}</button>{/if}
    </div>
  </section>
{:else if mine}
  <div class="bar">
    <p class="lede">
      {[nameOf(mine.state), mine.lower && `House ${mine.lower}`, mine.upper && `Senate ${mine.upper}`, mine.cd && `U.S. House ${mine.cd}`, mine.ward && `Ward ${mine.ward}`, mine.issues.map(chipText).join(", ")].filter(Boolean).join(" · ")}
    </p>
    <div class="row">
      <button class="ghost sm" onclick={change}>Change</button>
      <button class="ghost sm" onclick={() => (confirmForget = true)} aria-expanded={confirmForget}>Forget me</button>
    </div>
  </div>
  {#if confirmForget}
    <div class="pane forget" role="group" aria-label="Forget me">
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
  {#if refreshing}
    <p class="note">{REFRESHING}{audit ? " This is your last look until then." : ""}</p>
  {:else if auditing && audit}
    <p class="note">Showing your last look while the steps below check the data on this computer for anything new.</p>
  {/if}
  <JourneyPanel defs={journeyDefs} readyAfter="audit" ready={`Your ${nameOf(mine.state)} cards are ready below.`} />
  {#if auditError}
    <!-- Not an alert: the journey panel just above announces the failed step. -->
    <p class="error">Couldn't read what your politicians did: {auditError}</p>
    <button class="ghost sm" onclick={() => mine && runAudit(mine)}>Try again</button>
  {:else if audit}
    {@const missing = gaps(audit, nameOf(audit.state), seatsGiven)}
    {#if missing.length}
      <div class="gaps">
        {#each missing as g (g)}<p>{g}</p>{/each}
      </div>
    {/if}
    <div class="coverage">
      <p>{coverageLine(audit.coverage)} <Sources title="Bills on your issues" sections={coverageSections(audit.coverage, nameOf)} version="coverage.v1" /></p>
      {#each plainNotes(audit.coverage.notes.filter((n) => !(congressPending && /Congress/.test(n))), nameOf).filter((n) => !n.sort || !sortingNow(n.sort)) as n (n.text)}
        <p>
          {n.text}
          {#if n.sort}
            <button class="ghost sm" onclick={() => n.sort && sortNow(n.sort)} disabled={!!sorting[n.sort]}>{sorting[n.sort] ? "Sorting…" : "Sort them now"}</button>
          {/if}
        </p>
      {/each}
      {#each Object.entries(sortError) as [code, e] (code)}<p class="error" role="alert">Couldn't sort {code === "chi" ? "Chicago council matters" : nameOf(code)}: {e}</p>{/each}
    </div>
    {#if dashboard && mine}
      {@render dashboard(audit, mine.issues, (b) => (open = b))}
    {:else}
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
            {#if congressAsk}
              <button class="ghost sm" onclick={() => (startedHere = true)}>Get Congress data (about 1.5 GB)</button>
            {:else if congress.phase === "error"}
              <button class="ghost sm" onclick={() => mine && startCongress(mine)}>Try again</button>
            {/if}
          {:else}
          <ul class="tags">
            {#each Object.entries(c.by_tag) as [t, n] (t)}
              <li>
                <b>{tagWords(t)}</b>
                <span>{n.sponsored} sponsored{n.cosponsored ? `, ${n.cosponsored} co-sponsored` : ""} · {n.yes} yes · {n.no} no{n.not_voting ? ` · ${n.not_voting} didn't vote` : ""}</span>
              </li>
            {/each}
          </ul>
          {#if c.sponsored.length}
            <h3>Sponsored</h3>
            <ul class="items">
              {#each all.has(`s${p.id}`) ? sponsoredFirst(c.sponsored) : sponsoredFirst(c.sponsored).slice(0, FEW) as sp, i (sp.bill.deep_link)}
                <li>
                  <button class="bill-id" id={`s${p.id}-${i}`} onclick={(e) => openBill(sp.bill, e.currentTarget)} aria-label={`Open ${sp.bill.identifier}, ${sp.bill.title}`}>{sp.bill.identifier}</button>
                  <span class="what"><span class="title">{sp.bill.title}</span><span class="sub">{sp.role === "primary" ? "Sponsored" : "Co-sponsored"}{sp.date ? `, ${day(sp.date)}` : ""}{matchNote(sp.match, p.name) ? ` · ${matchNote(sp.match, p.name)}` : ""}</span></span>
                </li>
              {/each}
            </ul>
            {#if c.sponsored.length > FEW}
              <button class="link" onclick={() => more(`s${p.id}`)} aria-expanded={all.has(`s${p.id}`)}
                aria-label={all.has(`s${p.id}`) ? `Show fewer sponsored bills for ${p.name}` : `Show all ${c.sponsored.length} sponsored bills for ${p.name}`}
                >{all.has(`s${p.id}`) ? "Show fewer" : `Show all ${c.sponsored.length}`}</button>
            {/if}
          {/if}
          {#if c.votes.length}
            <h3>Votes</h3>
            <ul class="items">
              {#each all.has(`v${p.id}`) ? c.votes : c.votes.slice(0, FEW) as v, i (v.citation.path + v.date + v.motion)}
                <li>
                  <button class="bill-id" id={`v${p.id}-${i}`} onclick={(e) => openBill(v.bill, e.currentTarget)} aria-label={`Open ${v.bill.identifier}, ${v.bill.title}`}>{v.bill.identifier}</button>
                  <span class="what"><span class="title"><span class={`vote ${VOTE_CLASS[v.vote]}`}>{v.label}</span> {v.bill.title}</span><span class="sub">{v.motion}, {day(v.date)} · {v.outcome === "pass" ? "Passed" : v.outcome === "fail" ? "Failed" : v.outcome}{v.counts ? ` ${v.counts.yes}-${v.counts.no}` : ""}{matchNote(v.match, p.name) ? ` · ${matchNote(v.match, p.name)}` : ""}</span></span>
                </li>
              {/each}
            </ul>
            {#if c.votes.length > FEW}
              <button class="link" onclick={() => more(`v${p.id}`)} aria-expanded={all.has(`v${p.id}`)}
                aria-label={all.has(`v${p.id}`) ? `Show fewer votes for ${p.name}` : `Show all ${c.votes.length} votes for ${p.name}`}
                >{all.has(`v${p.id}`) ? "Show fewer" : `Show all ${c.votes.length}`}</button>
            {/if}
          {/if}
          {#if !c.sponsored.length && !c.votes.length}<p class="small">Nothing on your issues in the downloaded data yet.</p>{/if}
          {#if c.missed.roll_calls}<p class="small missed">{missedLine(c.missed)}</p>{/if}
          {#each c.notes as n (n)}<p class="small">{n}</p>{/each}
          {#each c.unmatched ?? [] as u (u.as_written)}<p class="small">Not counted, written "{u.as_written}": {u.reason}</p>{/each}
          {#if claude}
            <button class="ghost sm" onclick={() => ask(p)}>{copied === p.id ? "Copied: paste it in Claude" : "Ask Claude about this"}</button>
            {#if copyFailed === p.id}<p class="error" role="alert">Couldn't copy the question to the clipboard.</p>{/if}
          {/if}
          {/if}
        </article>
      {/each}
    </div>
    {/if}

    <section class="feed" aria-labelledby="feed-h">
      <h2 id="feed-h">What they did on your issues</h2>
      {#if audit.feed.length}
        <ol>
          {#each audit.feed.slice(0, feedShown) as f, i (i)}
            {@const who = nameById.get(f.politician_id) ?? ""}
            <li>
              <span class="when">{day(f.date)}</span>
              <span class={`kind ${f.kind}`}>{FEED_LABEL[f.kind]}</span>
              <span class="what"><span class="title">{f.text}</span><span class="sub">{who} · {sourceLine(f, placeName(f.bill.jurisdiction))}{f.match && matchNote(f.match, who) ? ` · ${matchNote(f.match, who)}` : ""}</span></span>
              <button class="ghost sm" id={`feed-${i}`} onclick={(e) => openBill(f.bill, e.currentTarget)} aria-label={`Open ${f.bill.identifier}`}>Open {f.bill.identifier}</button>
            </li>
          {/each}
        </ol>
        {#if audit.feed.length > feedShown}
          <button class="ghost sm" onclick={moreFeed} aria-label={`Show ${Math.min(20, audit.feed.length - feedShown)} more of what they did`}>Show {Math.min(20, audit.feed.length - feedShown)} more</button>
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
  .grid {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 14px;
  }
  .address {
    margin: 6px 0 4px;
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
  .choices h3 {
    font-size: 15px;
    margin: 0 0 6px;
  }
  .by-hand .field select {
    max-width: 100%;
  }
  .result {
    margin: 0 0 4px;
  }
  .editing {
    margin: 0 0 12px;
    font-weight: 600;
  }
  .why {
    min-height: 1.4em;
    margin: 8px 0 0;
    text-align: right;
    font-size: 13px;
    color: var(--gb-text-muted);
  }
  .sec {
    font-size: 20px;
    margin: 18px 0 8px;
  }
  .sec:first-child {
    margin-top: 0;
  }
  .found {
    margin: 8px 0;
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
  .bar {
    display: flex;
    flex-wrap: wrap;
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
    border-left: 4px solid var(--gb-amber);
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
  .forget {
    margin: 0 0 14px;
  }
  .forget p {
    margin: 0 0 10px;
  }
  .address-form .field {
    display: block;
    margin: 8px 0 4px;
  }
  .address-form input[type="text"] {
    width: 100%;
    margin-bottom: 10px;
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
    /* Toward the text colour: darker in light, lighter in dark, readable in both (4.5:1+). */
    color: color-mix(in srgb, var(--gb-green) 80%, var(--gb-text));
  }
  .vote.no {
    color: var(--gb-red);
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
    color: var(--gb-red);
  }
</style>
