<script lang="ts">
  // My Politicians: the data for where you live and what you care about, then a card per
  // politician and a feed of what they did on your issues. Where and what are chosen in
  // Settings > You (src/settings/, saved in you.svelte.ts); this component does the work for
  // the saved setup (getting the data, scoring the bills, the audit) and is always mounted, so
  // that work keeps going while Settings shows its progress. Everything is read from this
  // computer. Network calls happen only on the person's word: the rosters for the state they
  // settle on, and the downloads a saved setup starts (Congress included; on a later visit
  // Congress waits for its own button).
  //
  // Anything that runs for a while (audit, re-scoring, the Congress job) checks `gen` after it
  // awaits: a new setup and Forget me bump it, so work for an older setup never writes or shows.
  import { plainNotes } from "../home/notes.ts";
  import { coverageSections } from "../home/coverage.ts";
  import Sources from "../home/Sources.svelte";
  import { forgetRanks, ranking } from "../home/chambers.svelte.ts";
  import JourneyPanel from "../home/JourneyPanel.svelte";
  import type { StepDef } from "../home/journey.ts";
  import { chicagoSteps } from "./chicagoSteps.ts";
  import { NO_WARD } from "./chicagoWard.ts";
  import { fecStep } from "../home/fecStep.ts";
  import { clock, fecKey, fecRun } from "../home/fec.svelte.ts";
  import { hasFec } from "../home/money.ts";
  import { allJobs, onRetry, setJourney } from "../jobs.svelte.ts";
  import { invoke } from "../transport.ts";
  import { listen } from "../transport.ts";
  import { tick, type Snippet } from "svelte";
  import BillPanel from "../explorer/BillPanel.svelte";
  import type { BillRef } from "../explorer/explorer.ts";
  import { countedLine, day, FEED_LABEL, billRef, byOffice, coverageLine, gaps, matchNote, readAudit, sourceLine, type Audit } from "./audit.ts";
  import { chipText, OURS_KEY, definitionsChanged, mergeOurs, ownOf, presetsOf, sameIssues, scoredKey, tagProgress, sameWhere, whatChanged, type Mine } from "./mine.ts";
  import { loadRosters } from "./rosters.svelte.ts";
  import { congressReaudit } from "../settings/youFlow.ts";
  import { handleSetup, saveMine, you, type PendingWard } from "../settings/you.svelte.ts";
  import { congress, getCongress, resetCongress } from "./congress.svelte.ts";

  type Props = {
    /** Everything Govbot can download, and whether its current session is here. */
    jurisdictions: { code: string; name: string; have: boolean }[];
    /** `jurisdictions` has been read (false for the moment after the window opens). */
    listed?: boolean;
    /** Download (or update) a jurisdiction's current session; "" when it worked. */
    download: (code: string) => Promise<string>;
    /** The latest progress line of a running download. */
    progress: (code: string) => string | undefined;
    /** Govbot is connected to Claude Desktop or Claude Code, so "Ask Claude" can be offered. */
    claude: boolean;
    /** Home's own cards (scorecards, recommended updates) in place of this tab's, given the
     *  audit, the person's issues and a way to open a bill in the panel. */
    dashboard?: Snippet<[Audit, string[], (b: BillRef) => void]>;
    /** Open Settings > You, where the place and issues are chosen. */
    toSettings: () => void;
  };
  let { jurisdictions, listed = true, download, progress, claude, dashboard, toSettings }: Props = $props();

  const saved = you.mine;
  /** The saved setup (Settings > You's single copy). */
  const mine = $derived(you.mine);
  // "none": nothing chosen yet; "get": getting the data for `draft`; "done": the dashboard.
  type Step = "none" | "get" | "done";
  let step = $state<Step>(saved ? "get" : "none");
  // The setup being worked on; saved (you.mine) only when its data is here.
  let draft = $state<Mine>(saved ? { ...saved } : { state: "", lower: "", upper: "", cd: "", issues: [] });

  const haveCode = (code: string) => !!jurisdictions.find((j) => j.code === code)?.have;
  const nameOf = (code: string) => jurisdictions.find((j) => j.code === code)?.name ?? code.toUpperCase();

  /** A Chicago address whose ward waits for the Chicago data download (never saved). */
  let pendingWard = $state<PendingWard | null>(null);
  /** The Chicago data came down this session (jurisdictions may not say so yet). */
  let chiFetched = false;
  /** The Chicago council's data is on this computer, by its catalog (`chi-council`): it is one
   *  unpacked file, not a git repo, so the Data list (`jurisdictions`) never says so. null: not known yet. */
  let chiHere = $state<boolean | null>(null);
  $effect(() => {
    if (!(mine?.ward || draft.ward || pendingWard) || chiHere !== null) return;
    invoke<{ id: string; status?: { installed?: boolean } }[]>("catalogs_list", { sizes: false })
      .then((l) => (chiHere = l.some((c) => c.id === "chi-council" && c.status?.installed === true)))
      .catch(() => (chiHere = false));
  });
  // A Chicago download or Remove that finished since: look again.
  let chiJobsSeen = "";
  $effect(() => {
    const ended = allJobs()
      .filter((j) => (j.key === "download:chi:current" || j.key === "remove:chi:current") && j.state === "done")
      .map((j) => j.id)
      .join();
    if (ended === chiJobsSeen) return;
    chiJobsSeen = ended;
    if (ended) chiHere = null;
  });
  const haveChi = () => haveCode("chi") || chiFetched || chiHere === true;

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
      if (g !== gen) return; // a newer setup took over (it owns `getting` now)
      if (problem) {
        getError = `${nameOf(code)}: ${problem}`;
        getting = false;
        return;
      }
    }
    await loadRosters(code, nameOf(code));
    if (g !== gen) return;
    try {
      const answer = JSON.parse(await invoke<string>("my_tag", { code, tags: draft.issues, own: ownOf(draft), journeyId: journeyOf(draft) }));
      noteOurs(f, answer);
      if (g !== gen) return;
      draft.presets = presetsOf(answer);
      tagDone = { ...tagDone, [code]: true };
    } catch (e) {
      if (g !== gen) return;
      getError = `Finding ${nameOf(code)}'s bills on your issues: ${e}`;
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
    if (g !== gen) return;
    await resolveWard(g, setup);
    if (!setup.ward || g !== gen) return;
    try {
      // The council's data first, as a job on this setup's progress list (named, with bytes);
      // already here, it is left alone and the list says so.
      if (!haveChi()) await invoke("download", { code: "chi", part: "current", journeyId: journeyOf(setup) });
      if (g !== gen) return;
      noteOurs(forgets, JSON.parse(await invoke<string>("my_tag", { code: "chi", tags: setup.issues, own: ownOf(setup), journeyId: journeyOf(setup) })));
    } catch {
      // Not downloaded, or stopped: the card explains.
    }
  }
  /** A Chicago address typed before the ward map was here: download the Chicago data (a row on
   *  the progress list), then look the ward up again. A failure stays on the list with Retry. */
  async function resolveWard(g: number, setup: Mine) {
    const p = pendingWard;
    if (!p || g !== gen) return;
    try {
      await invoke("download", { code: "chi", part: "current", journeyId: journeyOf(setup) });
      chiFetched = true;
      const w = JSON.parse(await invoke<string>("locate_ward", { state: setup.state, lower: p.lower, upper: p.upper, cd: p.cd, lat: p.lat, lon: p.lon })) as { ward: string; near_line: boolean; note: string; map_missing?: boolean };
      if (g !== gen) return;
      if (w.map_missing) throw new Error("the ward map isn't in the download");
      setup.ward = w.ward || undefined;
      you.wardNearLine = w.near_line;
      you.wardNote = w.ward ? w.note : NO_WARD;
      pendingWard = null;
    } catch (e) {
      you.wardNote = `Couldn't get the Chicago data (${String(e).replace(/^Error: /, "")}), so your ward isn't found yet. Use Retry in the list below.`;
    }
  }
  async function chicagoThenFinish() {
    getting = true;
    const g = gen;
    await tagChicago(g, draft);
    if (g !== gen) return;
    getting = false;
    finish(true);
  }
  /** A returning person while the Data list is still being read (a moment after the window opens):
   *  their data was got before, so the setup's progress list isn't shown while that is checked. */
  const opening = $derived(step === "get" && !listed && !getting && !getError && !!mine?.scored && sameIssues(mine, draft));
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
      saveMine(next);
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
  // Done: the cards fill in from a fresh audit, once per Congress job.
  let congressAudited = "";
  $effect(() => {
    if (!congressReaudit(mine, congress, congressAudited)) return;
    congressAudited = congress.key;
    const next = mine!.congress === congress.key ? mine! : { ...mine!, congress: congress.key };
    if (next !== mine) saveMine(next);
    void runAudit(next);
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
  /** Stop everything running for the current setup: it finishes without writing or showing.
   *  `cancel`: also stop the app's scoring and audits (they're for a setup that's gone). */
  function stopWork(cancel = true) {
    gen++;
    getting = false; // the old run returns at its next check; a new one may start
    auditRun++;
    auditing = false;
    peeking = false;
    fresh = false;
    refreshing = false;
    checking = false;
    resetCongress();
    if (cancel) void invoke("my_cancel").catch(() => {});
  }
  /** Show the dashboard for `draft`. `fresh`: its bills were just scored, so the definitions
   *  check can be skipped. A returning visit (not fresh) stops nothing in the app: the audit
   *  running for this same setup (started by the last page load, or by another phone or tab on
   *  the web view) is the work this visit asks for, so it attaches to it instead of killing it
   *  and starting the count over. */
  function finish(fresh: boolean) {
    stopWork(fresh);
    you.forgetError = "";
    const m: Mine = { ...draft, lastViewed: new Date().toISOString() };
    saveMine(m);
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
      if ((draft.ward && draft.ward !== mine?.ward) || pendingWard) {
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
  /** Settings > You saved a place or issues (`setup`, with the ward still to find, if any). */
  function apply(setup: Mine, pending: PendingWard | null) {
    // The setup whose data is being got already: let it carry on.
    if (step === "get" && getting && sameWhere(draft, setup) && sameIssues(draft, setup)) return;
    draft = { ...setup };
    pendingWard = pending;
    getError = "";
    tagDone = {};
    tagLine = {};
    save();
  }
  handleSetup({
    apply,
    forget: () => forget(),
    retry: () => {
      if (step === "get" && !getting) void getData();
    },
  });
  // What Settings shows of this work (the wizard's "Download your data" step).
  $effect(() => {
    you.defs = journeyDefs;
    you.getting = step === "get";
    // The setup being got (a save minutes from done): the next save in Settings builds on it.
    you.working = step === "get" ? ($state.snapshot(draft) as Mine) : null;
    you.error = getError && !getting ? getError : "";
  });
  // Topics govbot added for this tab, remembered even when the setup changed meanwhile (Change),
  // but not once Forget me was asked for (`forgets`): that run's topics were removed already.
  let forgets = 0;
  function noteOurs(f: number, answer: unknown) {
    if (f === forgets) localStorage.setItem(OURS_KEY, JSON.stringify(mergeOurs(localStorage.getItem(OURS_KEY), answer)));
  }
  function forget() {
    stopWork();
    forgets++;
    // The topics this tab added come out of govbot.yml (after the running work stopped; the
    // app waits for any definitions step still going). Tag files made for them stay.
    const saved = mergeOurs(localStorage.getItem(OURS_KEY), null);
    localStorage.removeItem(OURS_KEY);
    you.forgetError = "";
    invoke<string>("my_forget", { saved }).catch((e) => {
      you.forgetError = `Your setup is forgotten, but Govbot couldn't take your issues out of govbot.yml: ${e}`;
    });
    saveMine(null);
    localStorage.removeItem(AUDIT_KEY);
    forgetRanks();
    audit = null;
    auditError = "";
    checked = false;
    startedHere = false;
    draft = { state: "", lower: "", upper: "", cd: "", issues: [] };
    tagDone = {};
    tagLine = {};
    pendingWard = null;
    you.wardNote = "";
    you.wardNearLine = false;
    getError = "";
    feedShown = 20;
    void go("none");
  }

  // The dashboard: `govbot audit`, read from this computer. The app keeps its answer with a
  // stamp of everything it read (politicians.rs, audit_cache.rs), so a visit or refresh with
  // nothing changed shows that answer at once, with no progress list; only new data, an edited
  // issue or another setup counts the roll calls again.
  let audit = $state.raw<Audit | null>(null);
  let auditError = $state("");
  let auditing = $state(false);
  /** Asking the app for its kept answer (a moment): the progress list waits for the outcome. */
  let peeking = $state(false);
  /** The look on screen is the current one: kept for unchanged inputs, or just counted. */
  let fresh = $state(false);
  // The last answer for the same districts and issues, in this browser too, shown at once while
  // the app is asked (and while it counts again when something changed).
  const AUDIT_KEY = "govbot-my-politicians-audit";
  const auditKey = (m: Mine) => JSON.stringify([m.state, m.lower, m.upper, m.cd, m.ward ?? "", m.issues]);
  let auditRun = 0;
  function keepHere(key: string, text: string) {
    try {
      localStorage.setItem(AUDIT_KEY, JSON.stringify({ key, text }));
    } catch {
      // Too big to keep in this browser: the app's kept answer still comes at once.
    }
  }
  async function runAudit(m: Mine) {
    const run = ++auditRun;
    auditError = "";
    fresh = false;
    const key = auditKey(m);
    try {
      const kept = JSON.parse(localStorage.getItem(AUDIT_KEY) ?? "null");
      if (kept?.key === key && !audit) audit = readAudit(kept.text);
    } catch {
      localStorage.removeItem(AUDIT_KEY);
    }
    const ask = { state: m.state, lower: m.lower, upper: m.upper, cd: m.cd, ward: m.ward ?? "", tags: m.issues };
    peeking = true;
    try {
      const kept = await invoke<string>("my_audit", { ...ask, journeyId: null, keptOnly: true });
      if (run !== auditRun) return;
      if (kept) {
        audit = readAudit(kept);
        fresh = true;
        keepHere(key, kept);
        return;
      }
    } catch {
      // Nothing kept that can be read: count it.
    } finally {
      if (run === auditRun) peeking = false;
    }
    auditing = true;
    try {
      const text = await invoke<string>("my_audit", { ...ask, journeyId: journeyOf(m) });
      if (run !== auditRun) return; // a newer look, or a newer setup (Change, Forget me), replaces this one
      audit = readAudit(text);
      fresh = true;
      keepHere(key, text);
    } catch (e) {
      if (run === auditRun) auditError = String(e);
    } finally {
      if (run === auditRun) auditing = false;
    }
  }
  $effect(() => {
    if (step === "done" && mine && !audit && !auditing && !peeking && !auditError) void runAudit(mine);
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
    // The job key my_audit gives this setup's audit (politicians.rs audit_job).
    const auditJob = `audit:${code}|${m.lower}|${m.upper}|${m.cd}|${m.ward ?? ""}|${m.issues.join(",")}`;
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
      {
        id: "audit",
        label: "Checking what your politicians did",
        doneLabel: "Checked what your politicians did",
        match: (k) => k === auditJob,
        journey,
        already: audit && !auditing && !peeking ? "done" : undefined,
        // Not a step yet while the app is asked for its kept look (a moment): kept, nothing runs.
        skip: peeking ? "asking for the kept look" : undefined,
      },
      {
        id: "rank",
        label: "Ranking against their chambers",
        doneLabel: "Ranked against their chambers",
        // This setup's issues only: a ranking for the issues before a change (or one asked for
        // before this page knew its journey) is another chamber's worth of work, not this one's.
        match: (k) => k.startsWith(`chamber:${code}:`) && k.endsWith(`|${m.issues.join(",")}`),
        journey,
        parts: ranking.offices.length || undefined,
        partUnit: "chambers",
        complete: rankedAll,
        already: rankedAll ? "kept from last time" : undefined,
        // Nor while the kept rankings are looked up, or before the look they rank is here.
        skip: peeking || ranking.checking || (audit && ranking.look !== audit.generated_at) ? "asking for the kept rankings" : undefined,
      },
      {
        id: "congress",
        label: "Congress",
        match: (k) => k === "download:usa:current" || k.startsWith("tag:usa|"),
        journey,
        parts: haveCode("usa") ? 1 : 2,
        partUnit: "parts",
        doing: (k) => (k.startsWith("tag:usa|") ? `Finding Congress's bills on ${issueWords(m.issues)}` : undefined),
        already: step === "done" && !congressPending ? "ready" : undefined, // a first setup: Congress comes after the state
        skip: congressAsk ? "waiting for you to ask" : undefined,
      },
    ];
    if (m.ward || pendingWard) defs.push(...chicagoSteps({ pending: !m.ward, have: haveChi(), checking: chiHere === null, journey, sorting: `Finding Chicago council matters on ${issueWords(m.issues)}` }));
    const money = fecStep({ congress: audit ? audit.politicians.some((q) => hasFec(q.politician)) : null, keySaved: fecKey.saved, limitedUntil: fecRun.limitedUntil, settled: fecRun.gen > 0 && !fecRun.busy, checking: fecRun.busy && fecRun.gen === 0 && !allJobs().some((j) => j.key.startsWith("fec:")) }, clock);
    if (money) defs.push(money);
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
  onRetry("download:chi:", () => {
    if (step === "get" || mine) void chicagoThenFinish();
  });
  onRetry("tag:", (j) => {
    if (j.key.startsWith("tag:usa|")) {
      if (mine) startCongress(mine);
    } else if (step === "get") void getData();
    else if (mine) void recheck(mine);
  });
  const nameById = $derived(new Map(cards.map((c) => [c.politician.id, c.politician.name])));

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

  let feedShown = $state(20);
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
    if (step === "get" && getting) {
      const st = nameOf(draft.state);
      return tagLine[draft.state] ? `Finding ${st}'s bills on your issues. This takes a few minutes.` : `Downloading ${st}'s bills.`;
    }
    if (step !== "done") return "";
    if (refreshing) return REFRESHING;
    if (auditing) return audit ? "Checking the data on this computer for anything new." : "Checking what your politicians did on your issues.";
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
  <h1 id="for-you-h" bind:this={heading} tabindex="-1">
    {step === "done" || opening ? "Your politicians" : step === "get" ? "Getting your politicians" : "Audit your politicians"}
  </h1>
</div>

{#if step === "none"}
  {#if you.forgetError}<p class="error" role="alert">{you.forgetError}</p>{/if}
  <section class="pane">
    <p class="lede">
      Tell Govbot where you live and the issues you care about. It finds what your politicians did on them, from data it
      downloads to this computer, with the source for every count.
    </p>
    <button class="primary" onclick={toSettings}>Choose where you live and your issues</button>
    <p class="small">Your address is never stored. Govbot keeps your state and districts and your issues, on this computer.</p>
  </section>
{:else if opening}
  <p class="small opening">Opening your politicians…</p>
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
      <button class="ghost" onclick={toSettings}>Change where or issues</button>
      {#if !getting && (getError || !startedHere)}<button class="primary" onclick={getData}>{getError ? "Try again" : "Continue getting the data"}</button>{/if}
    </div>
  </section>
{:else if mine}
  <div class="bar">
    <p class="lede">
      {[nameOf(mine.state), mine.lower && `House ${mine.lower}`, mine.upper && `Senate ${mine.upper}`, mine.cd && `U.S. House ${mine.cd}`, mine.ward && `Ward ${mine.ward}`, mine.issues.map(chipText).join(", ")].filter(Boolean).join(" · ")}
    </p>
    <button class="link" onclick={toSettings} aria-label="Change where you live or your issues, in Settings">Change</button>
  </div>
  {#if refreshing}
    <p class="note">{REFRESHING}{audit ? " This is your last look until then." : ""}</p>
  {:else if auditing && audit}
    <p class="note">Showing your last look while the steps below count it again from the data on this computer.</p>
  {:else if fresh && audit && !peeking}
    <p class="small uptodate">{countedLine(audit.generated_at, new Date())}</p>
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
    {#if congressPending}
      <div class="congress">
        <p class="small pending">{congressLine}</p>
        {#if congressAsk}
          <button class="ghost sm" onclick={() => (startedHere = true)}>Get Congress data (about 1.5 GB)</button>
        {:else if congress.phase === "error"}
          <button class="ghost sm" onclick={() => mine && startCongress(mine)}>Try again</button>
        {/if}
      </div>
    {/if}
    {#if dashboard && mine}
      {@render dashboard(audit, mine.issues, (b) => (open = b))}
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
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 10px;
    margin-top: 18px;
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
  .feed ol {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .feed li {
    display: flex;
    gap: 10px;
    align-items: baseline;
    padding: 6px 0;
  }
  .title {
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    overflow: hidden;
  }
  .congress {
    margin: 0 0 14px;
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
  .opening {
    color: var(--gb-text-muted);
  }
  .uptodate {
    margin: 0 0 12px;
    font-size: 12px;
    color: var(--gb-text-muted);
  }
</style>
