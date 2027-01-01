<script lang="ts">
  import "../../../../docs/src/dashboard/assets/govbot.css";
  import mascot from "../../assets/govbot-clear.png";
  import { invoke } from "../transport.ts";
  import { listen } from "../transport.ts";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { onMount, tick } from "svelte";
  import { openUrl, revealItemInDir, pickFolder, isWeb } from "../transport.ts";
  import { isMac, os, restartClaude, revealLabel } from "../platform";
  import { downloadProgress } from "../progress";
  import { STARTER_KEY, starterPicks } from "../starter";
  import { repoMb } from "../repoSize.ts";
  import { updates, checkForUpdates, restartToUpdate, startUpdates, DOWNLOAD_PAGE } from "../updates.svelte";
  import Explorer from "../explorer/Explorer.svelte";
  import Credit from "../credits/Credit.svelte";
  import Home from "../home/Home.svelte";
  import JobsMenu from "../JobsMenu.svelte";
  import SavedCatalogs from "../catalogs/SavedCatalogs.svelte";
  import { size, when } from "../format.ts";
  import FecKey from "../home/FecKey.svelte";
  import WebView from "../settings/WebView.svelte";
  import You from "../settings/You.svelte";
  import Wizard from "../settings/Wizard.svelte";
  import { putOffSetup, setupLater, you } from "../settings/you.svelte.ts";
  import { wizardStays } from "../settings/youFlow.ts";
  import { aboutLines, type Versions } from "../aboutVersions";
  import { dashIdOf, dashScreen, readListing, screenAfterList, tabMove, type Dashboard, type Listing, type Screen } from "../dashboards";
  import ConfirmRemove from "../dashboards/ConfirmRemove.svelte";
  import DashTabMenu from "../DashTabMenu.svelte";
  import DashboardTab from "../DashboardTab.svelte";
  import AddDashboard from "../AddDashboard.svelte";
  import DraftBadge from "../dashboards/DraftBadge.svelte";
  import { onDashboardChanged } from "../dashboards/watch.ts";
  import Needs from "../dashboards/Needs.svelte";
  import DeepLinkHost from "../explorer/DeepLinkHost.svelte";
  import { flagFor } from "../explorer/flags.ts";
  import { searchableFor, summarize as summarizeSearch, type IndexStatus } from "../searchIndex.ts";

  // Prompts to paste into Claude once it's connected. "Start here" and "Audit my
  // politicians" are two names for one experience: Claude asks where you live and what
  // you care about, then builds your dashboard (a feed of activity on those issues and an
  // activity scorecard for everyone who represents you). The scorecard measures how active
  // someone is, not whether they're right.
  const PROMPTS = [
    {
      label: "Start here · Audit my politicians",
      text: "Use Govbot: build my dashboard. Ask where I live and which issues I care about. Then show me what my state and Congress are doing on those issues, and an activity scorecard for everyone who represents me: what they sponsored, how they voted and which votes they missed. Link every claim to its source.",
    },
    { label: "", text: "Use Govbot: what housing bills moved in Illinois this month?" },
    { label: "", text: "Use Govbot: how did my state senator vote on the budget?" },
  ];
  let copied = $state("");
  async function copyPrompt(text: string) {
    try {
      await navigator.clipboard.writeText(text);
      copied = text;
      setTimeout(() => {
        if (copied === text) copied = "";
      }, 1800);
    } catch (e) {
      invoke("log_app_event", { event: "copy_failed", detail: String(e) }).catch(() => {});
    }
  }

  // One Claude client's state; mirrors ClientState in src-tauri/src/connect.rs.
  type ClientState =
    | { state: "not_installed" }
    | { state: "not_connected" }
    | { state: "connected" }
    | { state: "connected_via_extension" }
    | { state: "needs_restart" }
    | { state: "other_folder"; folder: string }
    | { state: "failing"; issue: string }
    | { state: "other_setup"; command: string }
    | { state: "error"; message: string };
  type Client = ClientState & { warnings: string[] };
  type ClientKey = "claude_code" | "claude_desktop";
  type Action =
    | { label: string; kind: "primary" | "ghost"; command: string; done: string }
    | { label: string; kind: "primary" | "ghost"; href: string }
    | { label: string; kind: "ghost"; refresh: true };
  type View = { pill: string; tone: "on" | "off" | "warn" | ""; note: string; actions: Action[] };
  type Status = {
    cli_installed: boolean;
    mcp_installed: boolean;
    bin_dir: string;
    claude_code: Client;
    claude_desktop: Client;
  };
  // The folder everything is pointed at; mirrors Folder in src-tauri/src/lib.rs.
  let versions = $state<Versions | null>(null);
  type Folder = { path: string; shown: string; is_default: boolean; warning: string | null };
  type Part = {
    part: "current" | "archive";
    label: string;
    repos: string[];
    cloned: boolean;
    size_bytes: number;
    updated: number | null;
  };
  type Jurisdiction = { code: string; name: string; kind: string; parts: Part[] };

  let status = $state<Status | null>(null);
  /** Govbot is connected to Claude Desktop or Claude Code. */
  const claudeConnected = $derived(["connected", "connected_via_extension"].includes(status?.claude_desktop.state ?? "") || ["connected", "connected_via_extension"].includes(status?.claude_code.state ?? ""));
  let setupError = $state("");
  let busy = $state<string | null>(null); // which action is running
  let message = $state<{ kind: "ok" | "error"; text: string } | null>(null);

  let items = $state<Jurisdiction[] | null>(null);
  // Home (audit your politicians), the Explorer, or Settings (Connect Claude, Data, the old
  // Home). A tile's Explore button opens the Explorer on that jurisdiction; a finished
  // download offers it.
  // A fresh install (no place chosen yet) opens on Settings as the step-by-step setup.
  let wizard = $state(!you.mine && !setupLater());
  let screen = $state<Screen>(you.mine || setupLater() ? "home" : "settings");
  // Installed dashboards (<workspace>/dashboards/*/dashboard.json), one tab each.
  let dashList = $state<Listing>({ dashboards: [], problems: [] });
  let dashNote = $state("");
  // The open "Remove ...?" question: its answer settles the promise in dashAction.
  let removing = $state<{ name: string; done: (yes: boolean) => void } | null>(null);
  let dashReloads = $state<Record<string, number>>({});
  let dashChecking = $state<Record<string, boolean>>({});
  // A note belongs to the tab it was made on: it goes when the screen changes.
  $effect.pre(() => {
    void screen;
    dashNote = "";
  });
  function tabKeys(e: KeyboardEvent) {
    const tabs = [...(e.currentTarget as HTMLElement).querySelectorAll<HTMLButtonElement>(":scope > button, :scope > .dtab > button")];
    const at = tabs.indexOf(e.target as HTMLButtonElement);
    if (at < 0) return; // a badge or a tab menu has its own keys
    const to = tabMove(e.key, at, tabs.length);
    if (to !== null) {
      e.preventDefault();
      tabs[to].focus();
    }
  }
  const openDash = $derived(dashIdOf(screen));
  const shownDash = $derived<Dashboard | undefined>(dashList.dashboards.find((d) => d.id === openDash));
  async function readDashboards() {
    try {
      dashList = readListing(await invoke("dashboards_list"));
    } catch {
      dashList = { dashboards: [], problems: [] };
    }
    screen = screenAfterList(screen, dashList.dashboards);
  }
  // The folder watch (dashboards.rs): a saved dashboard reloads its tab, and a folder that
  // appears or goes updates the tab bar.
  onMount(() =>
    onDashboardChanged(async (id) => {
      await readDashboards();
      dashReloads[id] = (dashReloads[id] ?? 0) + 1;
    }),
  );
  // The + tab added a dashboard (id), or tried to ("" : read the list again, stay here).
  async function addedDash(id: string) {
    await readDashboards();
    if (id && dashList.dashboards.some((d) => d.id === id)) screen = dashScreen(id);
  }
  async function dashAction(d: Dashboard, action: "remove" | "reload" | "folder" | "check") {
    dashNote = "";
    if (action === "reload") {
      await readDashboards();
      if (!dashList.dashboards.some((x) => x.id === d.id)) {
        // The tab is gone (and the screen moved off it): say why, after that change settles.
        const why = dashList.problems.find((p) => p.folder === d.id)?.message ?? "its folder is gone";
        await tick();
        dashNote = `${d.name} can't be used now: ${why}.`;
        return;
      }
      dashReloads[d.id] = (dashReloads[d.id] ?? 0) + 1;
      dashNote = `Reloaded ${d.name}.`;
    } else if (action === "check") {
      dashChecking[d.id] = !dashChecking[d.id];
      dashNote = `Check sources is ${dashChecking[d.id] ? "on" : "off"} for ${d.name}.`;
    } else if (action === "folder") {
      try {
        await revealItemInDir(await invoke<string>("dashboard_folder", { id: d.id }));
      } catch (e) {
        dashNote = `Couldn't open the folder: ${String(e)}`;
      }
    } else {
      const yes = await new Promise<boolean>((done) => (removing = { name: d.name, done }));
      removing = null;
      if (!yes) {
        // Back to the menu's button, where the person was.
        await tick();
        document.querySelector<HTMLButtonElement>(`.dtab [aria-label="${CSS.escape(`${d.name} options`)}"]`)?.focus();
        return;
      }
      try {
        await invoke("dashboard_remove", { id: d.id });
        await readDashboards();
        await tick();
        dashNote = `Removed ${d.name}.`;
        // The open tab is gone: focus the first tab instead of dropping to the page.
        document.querySelector<HTMLButtonElement>(".views > button")?.focus();
      } catch (e) {
        dashNote = `Couldn't remove ${d.name}: ${String(e)}`;
      }
    }
  }
  // Each tab keeps its own scroll place: a tab opens where it was left, a new one at the top
  // (the page is one scroll, so Settings used to open halfway down the Home list).
  const scrollOf: Record<string, number> = {};
  let leftTab = "home";
  // A switch can carry a place to land on (an element id) instead of the saved scroll: Connect
  // lands on #claude, the map's Download on #data, "top" is the top. Set it just before changing `screen`.
  let scrollTarget: string | null = null;
  // $effect.pre: runs before the DOM switches, while the old tab still has its height (afterwards
  // Home is hidden and the browser has already clamped the scroll).
  $effect.pre(() => {
    const now = screen;
    if (now === leftTab) return;
    scrollOf[leftTab] = window.scrollY;
    leftTab = now;
    const target = scrollTarget;
    scrollTarget = null;
    void tick().then(() => {
      const el = target && target !== "top" ? document.getElementById(target) : null;
      if (target === "top") window.scrollTo(0, 0);
      else if (el) el.scrollIntoView();
      else window.scrollTo(0, scrollOf[now] ?? 0);
    });
  });
  /** Open Settings at an element; on Settings already, just scroll there. */
  async function settingsAt(id: string) {
    // A section of the normal page was asked for (Data, You, Connect Claude): not the wizard.
    wizard = wizardStays({ wizard, screen: "settings", target: id });
    if (screen === "settings") {
      document.getElementById(id)?.scrollIntoView();
      return;
    }
    scrollTarget = id;
    screen = "settings";
    await tick();
  }
  let exploreRequest = $state<{ code: string; n: number } | null>(null);
  let justDownloaded = $state<{ code: string; name: string } | null>(null);
  function explore(code: string) {
    exploreRequest = { code, n: (exploreRequest?.n ?? 0) + 1 };
    scrollTarget = "top"; // the restore would override a plain scrollTo
    screen = "explorer";
  }
  /** Settings' Data list. From the Explorer's map, filtered to the jurisdiction that was
   *  clicked, so its Download button is the first thing there. */
  async function goToData(j?: { code: string; name: string }) {
    if (j) filter = j.name;
    await settingsAt("data");
    // The map's button is gone: focus goes to the filter that now names the jurisdiction.
    if (j) filterBox?.focus();
  }
  /** For You's Change (or its first-time button): Settings > You, or the setup steps when nothing is chosen yet. */
  async function toYou() {
    if (!you.mine && !you.working) {
      putOffSetup(false);
      wizard = true;
      scrollTarget = "top";
      screen = "settings";
      return;
    }
    await settingsAt("you");
    document.getElementById("you-h")?.focus({ preventScroll: true });
  }
  async function endWizard(later: boolean) {
    if (later) putOffSetup(true);
    wizard = false;
    scrollTarget = "top";
    screen = "home";
    await tick();
    document.getElementById("for-you-h")?.focus({ preventScroll: true });
  }
  // Leaving Settings by the header (a tab, the gear's neighbours) ends the wizard too, so the gear
  // opens the normal page next time; For You's button starts it again while nothing is saved.
  $effect(() => {
    if (wizard && !wizardStays({ wizard, screen })) wizard = false;
  });
  let filterBox = $state<HTMLInputElement | null>(null);
  let libraryError = $state("");
  let filter = $state("");
  // A bill from a link (or its download offer) is on screen: the page behind it can't be reached.
  let linkOpen = $state(false);
  let working = $state<Record<string, string>>({}); // "il:current" -> last progress line
  // Whether Claude can search each state's bill text, and what the background index job is
  // doing (src-tauri/src/index_job.rs). Only the newest call may set it, as with `status`.
  let indexStatus = $state<IndexStatus | null>(null);
  let indexCall = 0;
  let indexBusy = $state(false);
  async function refreshIndex() {
    const mine = ++indexCall;
    try {
      const s = await invoke<IndexStatus>("index_status");
      if (mine === indexCall) indexStatus = s;
    } catch {
      // The line is information; the rest of the page works without it.
    }
  }
  async function indexControl(command: "index_stop" | "index_resume") {
    indexBusy = true;
    try {
      await invoke(command);
    } catch (e) {
      libraryError = String(e);
    } finally {
      indexBusy = false;
      await refreshIndex();
    }
  }
  const nameOfCode = (code: string) => items?.find((j) => j.code === code)?.name ?? code.toUpperCase();
  const searchLine = $derived(summarizeSearch(indexStatus, nameOfCode));

  // An archive download waits for a second click; its approximate size is looked up
  // from GitHub meanwhile (null while loading, 0 when unknown).
  let confirming = $state<Record<string, number | null>>({});

  let folder = $state<Folder | null>(null);
  let folderMessage = $state<{ kind: "ok" | "error"; text: string } | null>(null);
  let changingFolder = $state(false);
  let changeButton = $state<HTMLButtonElement | null>(null);
  const downloading = $derived(Object.keys(working).length > 0);

  /** Point the whole app at another folder (null: the default). The old folder's data stays
   *  where it is. What Claude reads and what's downloaded are re-read from the new one. */
  async function useFolder(path: string | null) {
    changingFolder = true;
    folderMessage = null;
    try {
      folder = await invoke<Folder>("set_workspace", { path });
      folderMessage = {
        kind: "ok",
        text: `Now using ${folder.shown}. Data in the old folder was left where it is, not moved or copied.`,
      };
      items = null;
      status = null;
      confirming = {};
      // Sizes belong to the old folder: clear them, and drop a walk of it that is still running.
      sizes = {};
      sizesEpoch++;
      indexStatus = null;
      await Promise.all([refreshLibrary(true), refreshStatus(), readDashboards(), refreshIndex()]);
    } catch (e) {
      folderMessage = { kind: "error", text: String(e) };
    } finally {
      changingFolder = false;
    }
    // "Use the default folder" disappears once it worked: keep keyboard focus on the page.
    if (path === null) {
      await tick();
      changeButton?.focus();
    }
  }

  async function changeFolder() {
    try {
      const picked = await pickFolder({ defaultPath: folder?.path, title: "Choose Govbot's folder" });
      if (picked) await useFolder(picked);
    } catch (e) {
      folderMessage = { kind: "error", text: String(e) };
    }
  }

  async function showFolder() {
    if (!folder) return;
    try {
      await revealItemInDir(folder.path);
    } catch (e) {
      folderMessage = { kind: "error", text: `Couldn't open the folder: ${String(e)}` };
    }
  }

  // Only the newest status call may set `status`: a slow earlier one (it can take a while)
  // must not land after a folder switch and show the old folder's result.
  let statusCall = 0;
  async function refreshStatus() {
    const mine = ++statusCall;
    const s = await invoke<Status>("status");
    if (mine === statusCall) status = s;
  }

  // Codes that had data when the list last loaded for a folder (see `shown`).
  let firstHad = $state(new Set<string>());

  // Folder sizes arrive after the list: measuring them reads every file and can take 30 s
  // or more for big states. Until then the page shows the list without sizes.
  let sizes = $state<Record<string, number>>({});
  // `sizesEpoch` changes when a walk in flight can no longer be trusted (another folder, or a
  // part was downloaded or deleted): its answer is dropped. Walks run one at a time; a refresh
  // that comes while one runs only sets `sizesAgain`, so three deletes in a row cost one more
  // walk, not three at once.
  let sizesEpoch = 0;
  let sizesRunning = false;
  let sizesAgain = false;
  const sizeOf = (j: Jurisdiction, p: Part) => sizes[key(j, p)];

  async function loadSizes() {
    if (sizesRunning) {
      sizesAgain = true;
      return;
    }
    sizesRunning = true;
    try {
      do {
        sizesAgain = false;
        const epoch = sizesEpoch;
        try {
          const list = await invoke<Jurisdiction[]>("library_sizes");
          // Only downloaded parts have a size; the others would hold a 0.
          if (epoch === sizesEpoch)
            sizes = Object.fromEntries(
              list.flatMap((j) => j.parts.filter((p) => p.cloned).map((p) => [key(j, p), p.size_bytes])),
            );
        } catch {
          // The sizes are decoration; the list works without them.
        }
      } while (sizesAgain);
    } finally {
      sizesRunning = false;
    }
  }

  async function refreshLibrary(reorder = false) {
    libraryError = "";
    try {
      const list = await invoke<Jurisdiction[]>("library");
      if (reorder) firstHad = new Set(list.filter((j) => j.parts.some((p) => p.cloned)).map((j) => j.code));
      // A part that was downloaded or deleted since the last list has no trustworthy size
      // until the next walk: show none rather than the old one.
      const was = new Map((items ?? []).flatMap((j) => j.parts.map((p) => [key(j, p), p.cloned] as const)));
      const changed = list.flatMap((j) => j.parts.filter((p) => was.has(key(j, p)) && was.get(key(j, p)) !== p.cloned).map((p) => key(j, p)));
      if (changed.length) {
        sizes = Object.fromEntries(Object.entries(sizes).filter(([k]) => !changed.includes(k)));
        sizesEpoch++;
      }
      items = list;
      loadSizes();
    } catch (e) {
      libraryError = String(e);
    }
  }

  async function act(name: string, command: string, done: string) {
    busy = name;
    message = null;
    try {
      await invoke<string>(command);
      message = { kind: "ok", text: done };
    } catch (e) {
      message = { kind: "error", text: String(e) };
    } finally {
      busy = null;
      await refreshStatus();
    }
  }

  const key = (j: Jurisdiction, p: Part) => `${j.code}:${p.part}`;

  const desktopBlurb = { windows: "The Claude app for Windows.", mac: "The Claude app for Mac.", linux: "The Claude app for Linux (beta)." }[os];

  const CLIENTS: { key: ClientKey; title: string; blurb: string; get: string }[] = [
    { key: "claude_code", title: "Claude Code", blurb: "The coding assistant in your terminal and editor.", get: "https://claude.com/claude-code" },
    { key: "claude_desktop", title: "Claude Desktop", blurb: desktopBlurb, get: "https://claude.ai/download" },
  ];

  /** Every state a client can be in, and what the card shows for it. The switch is
   *  exhaustive: a new state in connect.rs fails `npm run check` until it's handled here. */
  function view(c: (typeof CLIENTS)[number], s: Client): View {
    const connect = (label: string, kind: "primary" | "ghost" = "primary"): Action => ({
      label,
      kind,
      command: `connect_${c.key}`,
      done:
        c.key === "claude_code"
          ? "Connected. Start a new Claude Code session and ask about a bill."
          : `Connected. ${restartClaude} to load Govbot.`,
    });
    const disconnect: Action = {
      label: "Disconnect",
      kind: "ghost",
      command: `disconnect_${c.key}`,
      done: `Govbot was removed from ${c.title}.`,
    };
    switch (s.state) {
      case "not_installed":
        return { pill: "Not installed", tone: "off", note: "", actions: [{ label: `Get ${c.title} ↗`, kind: "ghost", href: c.get }] };
      case "not_connected":
        return { pill: "Not connected", tone: "", note: "", actions: [connect(`Connect to ${c.title}`)] };
      case "connected":
        return { pill: "Connected", tone: "on", note: "", actions: [disconnect] };
      case "connected_via_extension":
        return {
          pill: "Connected",
          tone: "on",
          note: "Through the Govbot extension in Claude Desktop's settings. Manage it there, including its folder: the extension has its own folder setting, which this app can't change.",
          actions: [],
        };
      case "needs_restart":
        return { pill: "Restart Claude", tone: "warn", note: `${restartClaude} to load Govbot.`, actions: [disconnect] };
      case "other_folder":
        return {
          pill: "Other folder",
          tone: "warn",
          note: `Claude is reading ${s.folder}, not the folder above.`,
          actions: [
            {
              ...connect("Use this folder"),
              done:
                c.key === "claude_code"
                  ? "Claude Code now reads this folder. Start a new Claude Code session."
                  : `Claude Desktop now reads this folder. ${restartClaude} to load it.`,
            },
            disconnect,
          ],
        };
      case "failing":
        return { pill: "Not working", tone: "warn", note: s.issue, actions: [connect("Repair"), disconnect] };
      case "other_setup":
        return {
          pill: "Set up elsewhere",
          tone: "warn",
          note: `Govbot is already set up here by something else (${s.command}).`,
          actions: [connect("Use this app's Govbot", "ghost")],
        };
      case "error":
        return { pill: "Can't tell", tone: "warn", note: s.message, actions: [{ label: "Check again", kind: "ghost", refresh: true }] };
      default: {
        const unknown: never = s;
        invoke("log_unhandled", { client: c.key, detail: unknown }).catch(() => {});
        return { pill: "Unknown", tone: "warn", note: "Govbot found something it doesn't recognize; it was logged.", actions: [] };
      }
    }
  }

  async function run(c: (typeof CLIENTS)[number], a: Action) {
    if ("command" in a) await act(c.key, a.command, a.done);
    else if ("refresh" in a) await refreshStatus();
  }

  // Returns what went wrong ("" when it worked), so a caller can show it where the person is
  // looking; the same text goes to the Home banner.
  async function data(j: Jurisdiction, p: Part, command: "download" | "remove"): Promise<string> {
    const k = key(j, p);
    let problem = "";
    delete confirming[k];
    working[k] = command === "download" ? "Starting…" : "Deleting…";
    justDownloaded = null;
    try {
      await invoke<string>(command, { code: j.code, part: p.part });
      if (command === "download") justDownloaded = { code: j.code, name: j.name };
    } catch (e) {
      problem = String(e).split("\n").slice(-3).join(" ");
      libraryError = `${j.name} (${p.part === "current" ? "current session" : "archive"}): ${problem}`;
    } finally {
      delete working[k];
      await Promise.all([refreshLibrary(), refreshIndex()]);
    }
    return problem;
  }

  /** My Politicians' setup: a jurisdiction's current session, by code. */
  async function downloadCurrent(code: string): Promise<string> {
    const j = items?.find((x) => x.code === code);
    const p = j?.parts.find((x) => x.part === "current");
    if (!j || !p) return `Govbot can't download ${code.toUpperCase()}`;
    return data(j, p, "download");
  }

  // The first launch on Windows downloads five places (src/starter.ts), so the Explorer has
  // bills to show straight away, one at a time, with each one's size from GitHub and a Stop
  // that ends the run after the place downloading now. It is marked done once any place has
  // downloaded or the person stopped it, so an offline first launch tries again next time;
  // once something is downloaded, starterPicks offers nothing anyway.
  type Starter = { codes: string[]; names: string[]; mb: (number | null)[]; at: number; ok: number; failed: string[]; stop: boolean; done: boolean };
  let starter = $state<Starter | null>(null);
  async function startStarter() {
    if (os !== "windows" || !items) return;
    try {
      if (localStorage.getItem(STARTER_KEY)) return;
    } catch {
      return;
    }
    const codes = starterPicks(items);
    if (!codes.length) {
      try { localStorage.setItem(STARTER_KEY, "already had data"); } catch { /* nothing to remember */ }
      return;
    }
    const current = (c: string) => items?.find((j) => j.code === c);
    const names = codes.map((c) => current(c)?.name ?? c.toUpperCase());
    starter = { codes, names, mb: codes.map(() => null), at: 0, ok: 0, failed: [], stop: false, done: false };
    // Sizes are shown as they arrive; a failed lookup just shows none.
    codes.forEach((c, i) => {
      const repos = current(c)?.parts.find((p) => p.part === "current")?.repos ?? [];
      void repoMb(repos).then((mb) => { if (starter) starter.mb[i] = mb; });
    });
    for (const [i, code] of codes.entries()) {
      if (starter.stop) break;
      starter.at = i;
      if (await downloadCurrent(code)) starter.failed.push(names[i]);
      else starter.ok++;
    }
    if (starter.ok || starter.stop) {
      try { localStorage.setItem(STARTER_KEY, new Date().toISOString()); } catch { /* tries again next launch */ }
    }
    starter.done = true;
  }
  const starterLine = $derived.by(() => {
    if (!starter || starter.done) return "";
    const line = working[`${starter.codes[starter.at]}:current`];
    return line ? (downloadProgress(line)?.label ?? line).replace(/[.…]+$/, "") : "";
  });
  const starterSizes = $derived(
    starter ? starter.names.map((n, i) => (starter!.mb[i] ? `${n} (up to ${starter!.mb[i]} MB)` : n)).join(", ") : "",
  );

  // GitHub reports a repository's packed size in KB; the files on disk come to about that much
  // or more. One request per archive the person asks about, so the unauthenticated limit is fine.
  async function askArchive(j: Jurisdiction, p: Part) {
    const k = key(j, p);
    confirming[k] = null;
    let kb = 0;
    for (const repo of p.repos) {
      try {
        const r = await fetch(`https://api.github.com/repos/${repo}`);
        if (r.ok) kb += (await r.json()).size ?? 0;
      } catch {
        // Offline or rate-limited: ask without a size.
      }
    }
    if (k in confirming) confirming[k] = kb * 1024;
  }

  // What was already in the folder when the list loaded comes first (the rest is in the
  // catalog's order). Fixed at load, so a row doesn't jump while you use it.
  const shown = $derived(
    (items ?? [])
      .filter((j) => `${j.name} ${j.code}`.toLowerCase().includes(filter.trim().toLowerCase()))
      // A name typed (or set from the map) in full comes first: "Kansas" also finds Arkansas.
      .map((j, i) => ({ j, i, have: firstHad.has(j.code), exact: j.name.toLowerCase() === filter.trim().toLowerCase() }))
      .sort((a, b) => Number(b.exact) - Number(a.exact) || Number(b.have) - Number(a.have) || a.i - b.i)
      .map((x) => x.j),
  );
  const downloaded = $derived((items ?? []).filter((j) => j.parts.some((p) => p.cloned)));
  // What the Explorer can open. The stamp changes when a jurisdiction's data does.
  const places = $derived(
    downloaded.map((j) => ({
      code: j.code,
      name: j.name,
      stamp: j.parts
        .filter((p) => p.cloned)
        .map((p) => `${p.part}:${p.updated ?? ""}:${p.size_bytes}`)
        .join(","),
    })),
  );
  const totalSize = $derived(
    (items ?? []).flatMap((j) => j.parts.filter((p) => p.cloned).map((p) => sizeOf(j, p) ?? 0)).reduce((n, b) => n + b, 0),
  );
  // The total is shown only when every downloaded part has been measured; a part downloaded
  // since the last walk would count as 0 and make the total too low.
  const sizesKnown = $derived(
    (items ?? []).every((j) => j.parts.every((p) => !p.cloned || sizeOf(j, p) !== undefined)),
  );

  // Light by default; the person can pick dark, or follow the system setting. govbot.css
  // reads data-theme="light" | "dark", and follows the OS when the attribute is absent.
  type Theme = "light" | "dark" | "system";
  const THEME_KEY = "govbot-theme";
  let theme = $state<Theme>("light");
  // The header is the page colour at the top and turns to glass once content scrolls under it.
  let scrolled = $state(false);
  // On a Mac the window has no title bar: the close/minimise/zoom buttons sit on our header
  // (tauri.conf.json titleBarStyle "Overlay"), so the header leaves room for them, except in
  // full screen, where macOS hides them.
  // aria-disabled, not disabled: a disabled button drops keyboard focus, and this one keeps
  // it while its label changes from checking to "Restart to update".
  const versionBusy = $derived(["installing", "checking", "downloading"].includes(updates.s.state));
  const isReady = $derived(updates.s.state === "ready" || updates.s.state === "installing");
  let fullscreen = $state(false);
  // Only the Mac window has no title bar, so only there does the header move the window.
  const drag = isMac ? "" : undefined;
  function applyTheme(t: Theme) {
    theme = t;
    localStorage.setItem(THEME_KEY, t);
    if (t === "system") document.documentElement.removeAttribute("data-theme");
    else document.documentElement.setAttribute("data-theme", t);
  }

  onMount(() => {
    const onScroll = () => (scrolled = window.scrollY > 4);
    window.addEventListener("scroll", onScroll, { passive: true });
    // The browser (web view) has no Tauri window to watch.
    const win = isWeb ? null : getCurrentWindow();
    const unResize = isMac && win
      ? win.onResized(async () => (fullscreen = await win.isFullscreen()))
      : Promise.resolve(() => {});
    const saved = localStorage.getItem(THEME_KEY);
    applyTheme(saved === "dark" || saved === "system" ? saved : "light");
    const unlisten = listen<{ code: string; line: string }>("govbot-progress", (e) => {
      const line = e.payload.line.trim();
      if (line && e.payload.code in working) working[e.payload.code] = line;
    });
    // The index job's lines come every 30 s while it embeds; each also refreshes the
    // per-state percentages. Its end refreshes everything.
    const unIndexLine = listen<{ line: string }>("index-progress", (e) => {
      if (indexStatus) indexStatus.line = e.payload.line;
      if (/ vectors: /.test(e.payload.line) || /^Indexing bill text/.test(e.payload.line)) refreshIndex();
    });
    const unIndexEnd = listen("index-finished", () => refreshIndex());
    const stopUpdates = startUpdates();
    (async () => {
      try {
        await invoke("setup");
      } catch (e) {
        setupError = String(e);
      }
      try {
        versions = await invoke<Versions>("versions");
      } catch {
        versions = null;
      }
      try {
        folder = await invoke<Folder>("workspace_info");
      } catch (e) {
        setupError = String(e);
      }
      await Promise.all([readDashboards(), refreshStatus()]);
      await refreshLibrary(true);
      // Make whatever is downloaded searchable, unless the person paused it (index_job.rs).
      // Each download (the starter's too) also starts it, so this need not wait for them.
      void invoke("index_start").catch(() => {}).then(refreshIndex);
      void startStarter();
    })();
    return () => {
      window.removeEventListener("scroll", onScroll);
      stopUpdates();
      unlisten.then((f) => f());
      unIndexLine.then((f) => f());
      unIndexEnd.then((f) => f());
      unResize.then((f) => f());
    };
  });
</script>

<div class="app" inert={linkOpen}>
  <!-- The header has a dozen stops: this jumps past them to the open tab's content. -->
  <a class="skip" href="#main-content" onclick={(e) => { e.preventDefault(); document.getElementById("main-content")?.focus(); }}>Skip to the page</a>
  <header class="top" class:scrolled class:mac={isMac && !isWeb && !fullscreen} data-tauri-drag-region={drag}>
    <div class="brand" data-tauri-drag-region={drag}>
      <img src={mascot} alt="" width="36" height="36" draggable="false" data-tauri-drag-region={drag} />
      <span data-tauri-drag-region={drag}>Govbot</span>
    </div>
    <!-- Every button stays a Tab stop; Left/Right/Home/End also move between the tabs themselves. -->
    <!-- svelte-ignore a11y_no_noninteractive_element_interactions (the keys come from the buttons inside) -->
    <nav class="views" aria-label="Views" onkeydown={tabKeys}>
      <button aria-current={screen === "home" ? "page" : undefined} onclick={() => (screen = "home")}>For You</button>
      <button aria-current={screen === "explorer" ? "page" : undefined} onclick={() => { exploreRequest = null; screen = "explorer"; }}>Explore</button>
      {#each dashList.dashboards as d (d.id)}
        <span class="dtab">
          <button title={d.name} aria-current={screen === dashScreen(d.id) ? "page" : undefined} onclick={() => (screen = dashScreen(d.id))}>{d.name}</button>
          <DraftBadge id={d.id} name={d.name} />
          <DashTabMenu name={d.name} onpick={(a) => dashAction(d, a)} />
        </span>
      {/each}
      <button class="plus" aria-label="Add a dashboard" title="Add a dashboard" aria-current={screen === "add" ? "page" : undefined} onclick={() => (screen = "add")}>+</button>
    </nav>
    <div class="glass">
      <button class="gear" aria-label="Settings" title="Settings" aria-current={screen === "settings" ? "page" : undefined} onclick={() => (screen = "settings")}>
        <svg viewBox="0 0 24 24" width="18" height="18" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z"/></svg>
      </button>
      <JobsMenu go={(tab) => (screen = tab === "explore" ? "explorer" : tab)} />
      {#if !isWeb}
      <button
        class="version"
        class:ready={isReady}
        onclick={() => { if (!versionBusy) (isReady ? restartToUpdate() : checkForUpdates(false)); }}
        aria-disabled={versionBusy}
        title={updates.s.state === "ready" ? `Install Govbot ${updates.s.version} and restart` : isReady ? "Restarting" : "Check for updates"}
      >
        {#if updates.s.state === "installing"}Restarting…{:else if updates.s.state === "ready"}Restart to update{:else if updates.s.state === "checking"}Checking…{:else if updates.s.state === "downloading"}Downloading update{#if updates.s.percent !== null}{` · ${updates.s.percent}%`}{/if}…{:else if updates.s.state === "up_to_date"}Up to date{#if updates.current}{` · v${updates.current}`}{/if}{:else}Check for updates{#if updates.current}{` · v${updates.current}`}{/if}{/if}
      </button>
      {/if}
    </div>
    <span class="sr" role="status">{updates.s.state === "ready" ? `Govbot ${updates.s.version} is ready. Restart to update. Your data and Claude connections stay as they are.` : ""}</span>
  </header>

  {#if removing}<ConfirmRemove name={removing.name} answer={removing.done} />{/if}

  <main id="main-content" tabindex="-1">
    <p class={dashNote ? "note" : "sr"} role="status">{dashNote}</p>
    {#if updates.s.state === "failed"}
      <div class="update warn" role="alert">
        <span>{updates.s.message}{#if updates.s.version} Govbot {updates.s.version} is available from the download page.{/if}</span>
        {#if updates.s.version}<button class="ghost" onclick={() => openUrl(DOWNLOAD_PAGE)}>Open download page ↗</button>{/if}
      </div>
    {/if}
    {#if setupError}
      <p class="note error" role="alert">Setup didn't finish: {setupError}</p>
    {/if}
    <!-- One line each: .note keeps the text's own line breaks (pre-wrap). -->
    {#if starter && !starter.done}
      <div class="note ok explore-next">
        <span><b>Getting you started:</b> Govbot downloads a few places once, so you have bills to explore: {starterSizes}. Sizes are what GitHub holds; the download is usually smaller. Now {starter.names[starter.at]}, {starter.at + 1} of {starter.names.length}{starterLine ? `: ${starterLine}` : ""}.{starter.stop ? " Stopping after this one." : ""}</span>
        <!-- Announced once per place, not on every progress line. -->
        <span class="sr" role="status">Downloading {starter.names[starter.at]}, {starter.at + 1} of {starter.names.length}.</span>
        {#if !starter.stop}<span class="starter-acts"><button class="ghost sm" onclick={() => starter && (starter.stop = true)}>Stop after this one</button></span>{/if}
      </div>
    {:else if starter}
      <div class="note ok explore-next" role="status">
        <span>{starter.failed.length ? `Downloaded ${starter.ok} of ${starter.names.length} places. ${starter.failed.join(", ")} didn't download; try again from Data in Settings.` : starter.ok ? `Downloaded ${starter.ok} ${starter.ok === 1 ? "place" : "places"} to explore.` : "Stopped. Download any place from Data in Settings."}</span>
        <span class="starter-acts">
          {#if starter.ok}<button class="primary sm" onclick={() => { starter = null; exploreRequest = null; screen = "explorer"; }}>Open the Explorer</button>{/if}
          <button class="ghost sm" onclick={() => (starter = null)}>Dismiss</button>
        </span>
      </div>
    {/if}

    <!-- Always mounted, so a setup or its downloads survive a look at another tab. -->
    <div hidden={screen !== "home"}>
      <Needs dashboard="for-you" tab="For You" shown={screen === "home"} blocks={false} afterPlace {goToData}>
      <Home
        jurisdictions={(items ?? []).map((j) => ({ code: j.code, name: j.name, have: j.parts.some((p) => p.part === "current" && p.cloned) }))}
        listed={items !== null || !!libraryError}
        download={downloadCurrent}
        progress={(code) => {
          const line = working[`${code}:current`];
          return line && (downloadProgress(line)?.label ?? line);
        }}
        claude={claudeConnected}
        onconnect={async () => {
          await settingsAt("claude");
          // Focus goes where the eye goes: the Connect Claude heading, not the page body.
          document.getElementById("claude-h")?.focus({ preventScroll: true });
        }}
        toSettings={toYou}
      />
      </Needs>
    </div>
    {#if screen === "explorer"}
      <Needs dashboard="explore" tab="Explore" shown blocks {goToData}>
      <Explorer {places} reading={items === null && !libraryError} folder={folder?.path ?? ""} request={exploreRequest}
        {goToData}
        jurisdictions={(items ?? []).map((j) => ({ code: j.code, name: j.name }))}
      />
      </Needs>
    {:else if screen === "add"}
      <AddDashboard first={dashList.dashboards.length === 0 && dashList.problems.length === 0} problems={dashList.problems} taken={[...dashList.dashboards.map((d) => d.id), ...dashList.problems.map((p) => p.folder)]} onadded={addedDash} onopen={(id) => (screen = dashScreen(id))} />
    {:else if shownDash}
      {#key shownDash.id + (dashReloads[shownDash.id] ?? 0)}
        <Needs dashboard={shownDash.id} tab={shownDash.name} shown blocks={false} {goToData}>
          <DashboardTab dash={shownDash} reloads={dashReloads[shownDash.id] ?? 0} checking={!!dashChecking[shownDash.id]} {theme} />
        </Needs>
      {/key}
    {:else if screen === "settings" && wizard}
      <Wizard
        jurisdictions={(items ?? []).map((j) => ({ code: j.code, name: j.name }))}
        connected={claudeConnected}
        claude={claudeCards}
        onfinish={() => endWizard(false)}
        onlater={() => endWizard(true)}
      />
    {:else if screen === "settings"}
    <div class="hero">
      <div>
        <h1>Government data on your computer</h1>
        <p class="lede">
          Download legislation from any state, then ask Claude about bills, votes and legislators.
          Every answer comes from data on this computer, with a link to the source.
        </p>
      </div>
      <img class="mascot" src={mascot} alt="The Govbot robot waving, in a baseball cap" />
    </div>

    <section id="you" aria-labelledby="you-h">
      <You
        jurisdictions={(items ?? []).map((j) => ({ code: j.code, name: j.name }))}
        claude={claudeConnected}
        onsetup={() => { putOffSetup(false); wizard = true; window.scrollTo(0, 0); }}
        toHome={() => (screen = "home")}
      />
    </section>

    <section class="folder" aria-labelledby="folder-h">
      <div class="folder-main">
        <h2 id="folder-h">Govbot's folder</h2>
        <p class="folder-path" title={folder?.path}>{folder ? folder.shown : "Reading…"}</p>
        <p class="small">Downloads go here, and Claude reads from here.{folder?.is_default ? "" : " This isn't the default folder."}</p>
      </div>
      <div class="folder-actions">
        <button class="primary" bind:this={changeButton} onclick={changeFolder} disabled={!folder || changingFolder || downloading || busy !== null} title={downloading ? "Wait for the downloads to finish" : undefined}>
          {changingFolder ? "Switching…" : "Change…"}
        </button>
        <button class="ghost" onclick={showFolder} disabled={!folder}>{revealLabel}</button>
        {#if folder && !folder.is_default}
          <button class="link" onclick={() => useFolder(null)} disabled={changingFolder || downloading || busy !== null}>Use the default folder</button>
        {/if}
      </div>
      {#if folder?.warning}
        <p class="note error" role="alert">{folder.warning}</p>
      {/if}
      {#if folderMessage?.kind === "error"}
        <p class="note error" role="alert">{folderMessage.text}</p>
      {/if}
      <!-- Always mounted so screen readers announce the text when it changes. -->
      <p class={folderMessage?.kind === "ok" ? "note ok" : "sr"} role="status">{folderMessage?.kind === "ok" ? folderMessage.text : ""}</p>
    </section>


    <section id="claude">
      <div class="section-head">
        <div>
          <h2 id="claude-h" tabindex="-1"><span class="step" aria-hidden="true">1</span>Connect Claude</h2>
          <p>Connect once, then ask Claude about the data you download below.</p>
        </div>
      </div>

      {@render claudeCards()}

      <div class="try">
        <h3>Then paste a prompt into Claude</h3>
        <p class="small">Starting with “Use Govbot” makes Claude look in your data instead of searching the web.</p>
        <ul class="prompts">
          {#each PROMPTS as p, i (p.text)}
            <li class:lead={i === 0}>
              {#if p.label}<span class="prompt-label">{p.label}</span>{/if}
              <code>{p.text}</code>
              <button class="ghost copy" onclick={() => copyPrompt(p.text)} aria-label={`Copy: ${p.text}`}>
                {copied === p.text ? "Copied" : "Copy"}
              </button>
            </li>
          {/each}
        </ul>
        <p class="small">Claude can also download a state's data itself when you ask.</p>
      </div>
    </section>

    <section id="data">
      <div class="section-head">
        <div>
          <h2><span class="step" aria-hidden="true">2</span>Data</h2>
          <p>
            {#if items}
              {#if downloaded.length}
                {downloaded.length} {downloaded.length === 1 ? "jurisdiction" : "jurisdictions"} downloaded{#if sizesKnown}{" · "}{size(totalSize)}{/if}
              {:else}
                Nothing downloaded in this folder yet. Download a state below.
              {/if}
            {:else if libraryError}
              Couldn't read the folder.
            {:else}
              Reading what's in the folder…
            {/if}
          </p>
        </div>
        <input
          type="search"
          placeholder="Find a state or territory"
          bind:value={filter}
          bind:this={filterBox}
          aria-label="Find a jurisdiction"
        />
      </div>

      {#if searchLine}
        <div class="note search-line" class:warn={searchLine.tone === "warn"}>
          <!-- Two live regions that stay mounted, so each change is announced: the state as a
               status, a failure as an alert. The moving progress (detail) is never announced. -->
          <span>
            <span role="status">{searchLine.tone === "warn" ? "" : searchLine.text}</span><span role="alert">{searchLine.tone === "warn" ? searchLine.text : ""}</span>
            {#if searchLine.detail}<span>{searchLine.detail}</span>{/if}
          </span>
          {#if searchLine.action}
            <!-- One button whose label changes, so keyboard focus stays on it after Stop / Resume. -->
            <button
              class="sm"
              class:ghost={searchLine.action === "stop"}
              class:primary={searchLine.action === "resume"}
              onclick={() => { if (!indexBusy) indexControl(searchLine?.action === "stop" ? "index_stop" : "index_resume"); }}
              aria-disabled={indexBusy}
              aria-label={searchLine.action === "stop" ? "Stop making bills searchable" : indexStatus?.paused ? "Resume making bills searchable" : "Make bills searchable"}
            >{searchLine.action === "stop" ? "Stop" : indexStatus?.paused ? "Resume" : "Make searchable"}</button>
          {/if}
        </div>
      {/if}
      <SavedCatalogs />

      {#if libraryError}
        <p class="note error" role="alert">{libraryError} <button class="ghost sm" onclick={() => refreshLibrary()}>Retry</button></p>
      {/if}
      {#if justDownloaded}
        <div class="note ok explore-next" role="status">
          <span>{justDownloaded.name} is downloaded. Search and browse its bills in the Explorer.</span>
          <button class="primary sm" onclick={() => justDownloaded && explore(justDownloaded.code)}>Explore {justDownloaded.name}</button>
        </div>
      {/if}

      {#if items}
        <h3 class="states-h">Legislation by state</h3>
        <ul class="grid">
          {#each shown as j (j.code)}
            {@const main = j.parts.find((p) => p.part === "current") ?? j.parts[0]}
            {@const others = j.parts.filter((p) => p !== main)}
            <li class="tile" class:have={j.parts.some((p) => p.cloned)}>
              <div class="tile-row">
                {#if flagFor(j.code)}
                  <img class="flag" src={flagFor(j.code)} alt="" />
                {/if}
                <div class="tile-body">
                  <div class="tile-name">{j.name}</div>
                  <div class="tile-meta">{@render partStatus(j, main, true)}</div>
                  {#if j.parts.some((p) => p.cloned) && !working[key(j, main)]}
                    {@const search = searchableFor(indexStatus, j.code)}
                    {#if search}<div class="tile-search" class:ready={search.state === "ready"}>{search.text}</div>{/if}
                  {/if}
                </div>
                <div class="tile-actions">{@render partActions(j, main, true)}</div>
              </div>
              <Credit kind="states" badge logo />
              {#if others.length}
                <details class="other" open={others.some((p) => p.cloned || key(j, p) in working || key(j, p) in confirming)}>
                  <summary>Other versions</summary>
                  {#each others as p (p.part)}
                    <div class="tile-row">
                      <div class="tile-body">
                        <div class="tile-meta">{@render partStatus(j, p, false)}</div>
                      </div>
                      <div class="tile-actions">{@render partActions(j, p, false)}</div>
                    </div>
                  {/each}
                </details>
              {/if}
            </li>
          {/each}
        </ul>
        {#if !shown.length}
          <p class="small">No jurisdiction matches “{filter}”.</p>
        {/if}
        <Credit kind="states" />
      {/if}
    </section>

    <section id="fec" aria-labelledby="fec-key-h"><FecKey /></section>

    <section id="appearance" aria-labelledby="appearance-h">
      <h2 id="appearance-h" class="appearance-h">Appearance</h2>
      <p class="small appearance-p">Light, dark, or follow your computer's setting.</p>
      <label class="theme">
        <span class="theme-label">Theme</span>
        <select value={theme} onchange={(e) => applyTheme((e.currentTarget as HTMLSelectElement).value as Theme)}>
          <option value="light">Light theme</option>
          <option value="dark">Dark theme</option>
          <option value="system">Match system</option>
        </select>
      </label>
    </section>

    <section id="web-view" aria-labelledby="web-view-h"><WebView /></section>

    <section id="contribute">
      <div class="section-head">
        <div>
          <h2><span class="step" aria-hidden="true">3</span>Contribute your computer <span class="pill soon">Coming soon</span></h2>
          <p>
            Some legislatures block the cloud servers Govbot runs on. Soon you'll be able to let
            Govbot use your home internet connection, while you're not using your computer, to
            keep those states up to date for everyone. It will be off unless you turn it on, and
            it will show you everything it did.
          </p>
        </div>
      </div>
    </section>

    {#if versions}
      <footer class="about" aria-label="About">
        {#each aboutLines(versions) as line}<p class="small">{line}</p>{/each}
      </footer>
    {/if}
    {/if}
  </main>
</div>
<DeepLinkHost
  items={items}
  download={(j, p) => data(j, p, "download")}
  busy={(code) => Object.keys(working).some((k) => k.startsWith(`${code}:`))}
  bind:active={linkOpen}
/>

{#snippet claudeCards()}
      <div class="cards">
        {#each CLIENTS as c (c.key)}
          {@const s = status?.[c.key]}
          {@const v = s ? view(c, s) : null}
          <article class="card">
            <div class="card-head">
              <h3>{c.title}</h3>
              <span class="pill {v?.tone ?? ''}">{v ? v.pill : "Checking…"}</span>
            </div>
            <p>{c.blurb}</p>
            {#if v?.note}
              <p class="small">{v.note}</p>
            {/if}
            {#each s?.warnings ?? [] as w}
              <p class="small warn">{w}</p>
            {/each}
            {#if v?.actions.length}
              <div class="card-actions">
                {#each v.actions as a (a.label)}
                  {#if "href" in a}
                    <a class="{a.kind} button" href={a.href} target="_blank" rel="noopener">{a.label}</a>
                  {:else}
                    <button class={a.kind} disabled={busy !== null} onclick={() => run(c, a)}>
                      {busy === c.key && "command" in a ? "Working…" : a.label}
                    </button>
                  {/if}
                {/each}
              </div>
            {/if}
          </article>
        {/each}
      </div>

      {#if message}
        <p class="note {message.kind}" role="status">{message.text}</p>
      {/if}
{/snippet}

{#snippet partStatus(j: Jurisdiction, p: Part, isMain: boolean)}
  {@const k = key(j, p)}
  {@const what = p.part === "archive" ? "Earlier sessions" : p.label === "All sessions, kept up to date" ? "All sessions" : `${p.label} session`}
  {#if working[k]}
    {@const bar = downloadProgress(working[k])}
    {#if bar}
      <span class="progress">{bar.label}</span>
      <progress class="dl-bar" max="100" value={bar.percent} aria-label={`Downloading ${j.name}`}></progress>
    {:else}
      <span class="progress">{working[k]}</span>
    {/if}
  {:else if k in confirming}
    {what}: {confirming[k] === null
      ? "checking the size…"
      : confirming[k]
        ? `about ${size(confirming[k] ?? 0)}.`
        : "size unknown, may be several GB."}
  {:else if p.cloned}
    {what} · {#if sizeOf(j, p) !== undefined}{size(sizeOf(j, p) ?? 0)}{" · "}{/if}{when(p.updated)}
  {:else if isMain}
    {what}
  {:else}
    {what}{p.part === "archive" ? ", for history and research" : ""}
  {/if}
{/snippet}

{#snippet partActions(j: Jurisdiction, p: Part, isMain: boolean)}
  {@const k = key(j, p)}
  {#if working[k]}
    <span class="spin" aria-label="Working"></span>
  {:else if k in confirming}
    <button class="primary sm" onclick={() => data(j, p, "download")}>Download</button>
    <button class="ghost sm" onclick={() => delete confirming[k]}>Cancel</button>
  {:else if p.cloned}
    {#if isMain}<button class="primary sm" onclick={() => explore(j.code)} aria-label={`Explore ${j.name}'s bills`}>Explore</button>{/if}
    <button class={isMain ? "ghost sm" : "link"} onclick={() => data(j, p, "download")}>Update</button>
    <button class={isMain ? "ghost sm danger" : "link"} onclick={() => data(j, p, "remove")}>Delete</button>
  {:else if isMain && p.part === "current"}
    <button class="primary sm" onclick={() => data(j, p, "download")}>Download</button>
  {:else}
    <button class={isMain ? "primary sm" : "link"} onclick={() => askArchive(j, p)}>Download</button>
  {/if}
{/snippet}

<style>
  /* App surface tokens, built on govbot.css's palette. A theme is a set of these (plus the
     --gb-* colours): the page is one flat colour, panes lift off it with a soft shadow, and
     anything that floats over content (the header's menu) is frosted glass. */
  :global(:root) {
    --app-pane: var(--gb-surface);
    --app-pane-border: var(--gb-border);
    --app-lift: 0 1px 2px rgba(11, 17, 26, 0.06), 0 6px 20px rgba(11, 17, 26, 0.07);
    --app-lift-hover: 0 2px 4px rgba(11, 17, 26, 0.08), 0 12px 32px rgba(11, 17, 26, 0.1);
    /* Tiles and cards sit inside a section's pane on this slightly sunken surface. */
    --app-inset: var(--gb-bg);
    --app-glass: color-mix(in srgb, var(--gb-surface) 60%, transparent);
    --app-glass-border: color-mix(in srgb, var(--gb-text) 10%, transparent);
    --app-glass-blur: blur(24px) saturate(1.6);
  }
  /* Native parts (an open dropdown's list, scrollbars) follow the app's theme, not the OS's. */
  :global(:root[data-theme="light"]) {
    color-scheme: light;
  }
  :global(:root[data-theme="dark"]) {
    color-scheme: dark;
    --app-pane: var(--gb-elevated);
    --app-inset: var(--gb-surface);
    --app-lift: 0 1px 2px rgba(0, 0, 0, 0.4), 0 8px 24px rgba(0, 0, 0, 0.35);
    --app-lift-hover: 0 2px 4px rgba(0, 0, 0, 0.45), 0 14px 36px rgba(0, 0, 0, 0.45);
  }
  @media (prefers-color-scheme: dark) {
    :global(:root:not([data-theme])) {
      --app-pane: var(--gb-elevated);
      --app-inset: var(--gb-surface);
      --app-lift: 0 1px 2px rgba(0, 0, 0, 0.4), 0 8px 24px rgba(0, 0, 0, 0.35);
      --app-lift-hover: 0 2px 4px rgba(0, 0, 0, 0.45), 0 14px 36px rgba(0, 0, 0, 0.45);
    }
  }
  :global(body) {
    margin: 0;
    background: var(--gb-bg);
    color: var(--gb-text);
    font-family: var(--gb-font-sans);
  }
  .app {
    min-height: 100vh;
    display: flex;
    flex-direction: column;
  }
  .top {
    display: flex;
    flex-wrap: wrap; /* a long tab row drops to its own line instead of squeezing the header */
    row-gap: 8px;
    align-items: center;
    justify-content: space-between;
    padding: 14px 28px;
    background: var(--gb-bg);
    position: sticky;
    top: 0;
    z-index: 2;
    transition: background-color 0.2s;
    -webkit-user-select: none;
    user-select: none;
  }
  /* Room for the Mac window buttons, which sit on the header (see isMac). */
  .top.mac {
    padding-left: 100px;
  }
  /* Solid, not glass: page text scrolling under a see-through bar was hard to read. */
  .top.scrolled {
    box-shadow: 0 1px 0 var(--gb-border);
  }
  .hero {
    display: flex;
    align-items: center;
    gap: 24px;
  }
  .mascot {
    width: 150px;
    height: 150px;
    flex: none;
    margin-bottom: 24px;
  }
  @media (max-width: 720px) {
    .mascot {
      display: none;
    }
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 10px;
    font-size: 22px;
    font-weight: 700;
  }
  .about {
    margin: 2.5rem 0 1rem;
    text-align: center;
  }
  .about p {
    margin: 0.15rem 0;
  }
  .version {
    white-space: nowrap;
    font: inherit;
    font-size: 13px;
    border: 0;
    background: none;
    color: var(--gb-text);
    padding: 6px 10px;
    border-radius: var(--gb-radius-pill);
    cursor: pointer;
  }
  .version[aria-disabled="true"] {
    opacity: 0.6;
    cursor: default;
  }
  .version:hover:not([aria-disabled="true"]) {
    background: var(--gb-hover);
  }
  .version.ready {
    background: var(--gb-primary);
    color: var(--gb-on-primary);
    font-weight: 600;
  }
  .version.ready:hover:not([aria-disabled="true"]) {
    background: var(--gb-primary-hi);
  }
  .update {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    flex-wrap: wrap;
    margin: 0 0 8px;
    padding: 14px 18px;
    border-radius: var(--gb-radius-lg);
    border: 1.5px solid var(--gb-primary);
    background: color-mix(in srgb, var(--gb-primary) 10%, var(--app-pane));
    line-height: 1.5;
  }
  .update.warn {
    border-color: var(--gb-amber);
    background: color-mix(in srgb, var(--gb-amber) 10%, var(--app-pane));
  }
  /* For You | Explore | dashboards | +, a segmented switch in the header. */
  .views {
    display: flex;
    /* Sized to its tabs (no shrinking), so the header drops the whole row to its own line when it
       doesn't fit; there, at most the header's width, the tabs wrap instead of running off. */
    flex: 0 0 auto;
    flex-wrap: wrap;
    justify-content: center;
    min-width: 0;
    max-width: 100%;
    margin-inline: auto; /* centered, also when the row has a line to itself */
    gap: 2px;
    padding: 3px;
    border-radius: 22px; /* a pill when one row, still tidy when the tabs wrap */
    background: var(--app-inset);
    border: 1px solid var(--gb-border);
  }
  .views button {
    font: inherit;
    font-size: 14px;
    font-weight: 600;
    color: var(--gb-text-muted);
    background: none;
    border: none;
    border-radius: var(--gb-radius-pill);
    padding: 6px 14px;
    cursor: pointer;
  }
  .views button[aria-current="page"] {
    color: var(--gb-text);
    background: var(--app-pane);
    box-shadow: var(--app-lift);
  }
  .skip {
    position: absolute;
    left: 12px;
    top: -60px;
    z-index: 50;
    padding: 8px 14px;
    background: var(--app-pane);
    color: var(--gb-text);
    border: 2px solid var(--gb-primary);
    border-radius: 10px;
    font-weight: 600;
  }
  .skip:focus {
    top: 8px;
  }
  main:focus {
    outline: none;
  }
  .dtab { display: inline-flex; align-items: center; min-width: 0; }
  .dtab > button { min-width: 0; max-width: 16ch; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .views button:focus-visible, .gear:focus-visible { outline: 2px solid var(--gb-primary); outline-offset: 1px; }
  .views .plus { font-size: 18px; line-height: 1; padding: 4px 12px; }
  .gear {
    display: inline-grid; place-items: center; width: 34px; height: 34px;
    color: var(--gb-text-muted); background: none; border: 1px solid transparent; border-radius: 999px; cursor: pointer;
  }
  .gear:hover { color: var(--gb-text); background: var(--app-inset); }
  .gear[aria-current="page"] { color: var(--gb-text); background: var(--app-pane); border-color: var(--gb-border); }
  /* What Claude can search, under the Data heading, and its Stop / Resume button. */
  .search-line {
    display: flex;
    gap: 12px;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
  }
  .search-line.warn {
    border-color: var(--gb-amber);
  }
  .tile-search {
    font-size: 13px;
    margin-top: 2px;
  }
  .tile-search.ready::before {
    content: "✓ " / ""; /* decoration: the words already say it */
    color: var(--gb-primary);
  }
  .explore-next {
    display: flex;
    gap: 12px;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
  }
  .glass {
    display: flex;
    margin-left: auto; /* right edge, also when it wraps to its own line */
    align-items: center;
    gap: 2px;
    padding: 4px;
    border-radius: var(--gb-radius-pill);
    background: var(--app-glass);
    border: 1px solid var(--app-glass-border);
    box-shadow: var(--app-lift);
    backdrop-filter: var(--app-glass-blur);
    -webkit-backdrop-filter: var(--app-glass-blur);
  }
  /* Phones: row 1 is the brand (left) and the gear + jobs (right); row 2 is the tabs, full width,
     spread evenly and scrolling sideways when there are many dashboards. The "Check for updates"
     button is hidden here (the version is in Settings' About footer). Layout only, by CSS grid
     areas, so the markup order (brand, views, glass) is unchanged. */
  @media (max-width: 600px) {
    .top {
      display: grid;
      grid-template-columns: minmax(0, 1fr) auto;
      grid-template-areas:
        "brand glass"
        "views views";
      align-items: center;
      gap: 8px 8px;
      padding: 10px 12px;
    }
    .brand {
      grid-area: brand;
      min-width: 0;
      font-size: 20px;
    }
    .glass {
      grid-area: glass;
      justify-self: end;
      margin-left: 0;
    }
    .version {
      display: none;
    }
    .views {
      grid-area: views;
      flex-wrap: nowrap;
      justify-content: flex-start;
      width: 100%;
      box-sizing: border-box;
      margin-inline: 0;
      overflow-x: auto;
      overscroll-behavior-x: contain;
      scrollbar-width: none;
    }
    .views::-webkit-scrollbar {
      display: none;
    }
    .views > button,
    .views > .dtab {
      flex: 1 0 auto; /* share the row evenly; never shrink or wrap a label */
      justify-content: center;
      white-space: nowrap;
    }
    .views > .plus {
      flex: 0 0 auto;
    }
  }
  /* Settings > Appearance: the theme picker, a label beside the dropdown. */
  .appearance-h {
    font-size: 20px;
    margin: 0 0 4px;
  }
  .appearance-p {
    margin: 0 0 10px;
  }
  .theme {
    display: inline-flex;
    align-items: center;
    gap: 10px;
    font-size: 14px;
    font-weight: 600;
  }
  .theme select {
    font: inherit;
    font-size: 14px;
    font-weight: 600;
    padding: 6px 10px;
    border-radius: var(--gb-radius-pill);
    border: none;
    background-color: color-mix(in srgb, var(--gb-text) 6%, transparent);
    color: var(--gb-text);
    cursor: pointer;
  }
  /* WebKitGTK paints native selects with the GTK theme and ignores the page's background,
     so in dark mode they came out light on light. Draw them ourselves, chevron included. */
  :global(select) {
    appearance: none;
    -webkit-appearance: none;
    padding-right: 30px !important;
    background-image:
      linear-gradient(45deg, transparent 50%, var(--gb-text-muted, var(--gb-text)) 50%),
      linear-gradient(135deg, var(--gb-text-muted, var(--gb-text)) 50%, transparent 50%);
    background-position:
      right 15px center,
      right 10px center;
    background-size: 5px 5px;
    background-repeat: no-repeat;
  }
  :global(.sr) {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }
  /* The Explorer's pill toggles (Map / List / Bills / Topics / People). */
  :global(.tabs) {
    display: flex;
    gap: 2px;
    padding: 3px;
    border-radius: var(--gb-radius-pill);
    background: var(--app-inset);
    border: 1px solid var(--gb-border);
  }
  :global(.tabs button) {
    font: inherit;
    font-size: 14px;
    font-weight: 600;
    color: var(--gb-text-muted);
    background: none;
    border: none;
    border-radius: var(--gb-radius-pill);
    padding: 6px 16px;
    cursor: pointer;
  }
  :global(.tabs button[aria-pressed="true"]) {
    color: var(--gb-text);
    background: var(--app-pane);
    box-shadow: var(--app-lift);
  }
  /* Each of the three sections is its own pane, numbered, so they read as steps 1, 2, 3. */
  section {
    margin: 20px 0;
    padding: 26px 28px 28px;
    border: 1px solid var(--app-pane-border);
    border-radius: 20px;
    background: var(--app-pane);
    box-shadow: var(--app-lift);
  }
  .step {
    flex: none;
    display: inline-grid;
    place-items: center;
    width: 32px;
    height: 32px;
    border-radius: 50%;
    background: var(--gb-primary);
    color: var(--gb-on-primary);
    font: 700 16px var(--gb-font-sans);
  }
  .section-head {
    display: flex;
    justify-content: space-between;
    align-items: flex-end;
    gap: 16px;
    flex-wrap: wrap;
    margin-bottom: 20px;
  }
  .section-head h2 {
    font-family: var(--gb-font-display);
    font-size: 28px;
    display: flex;
    align-items: center;
    gap: 12px;
  }
  .section-head p {
    margin: 6px 0 0;
    max-width: 640px;
    line-height: 1.5;
  }
  h3 {
    font-size: 19px;
    margin: 0;
  }
  .pill.soon {
    font-family: var(--gb-font-sans);
    border-color: var(--gb-amber);
  }
  main {
    padding: 32px 28px 48px;
    max-width: 980px;
    width: 100%;
    box-sizing: border-box;
    margin: 0 auto;
  }
  h1 {
    font-family: var(--gb-font-display);
    font-size: 34px;
    margin: 0 0 8px;
  }
  h2 {
    font-size: 19px;
    margin: 0;
  }
  .lede {
    margin: 0 0 24px;
    font-size: 16px;
    line-height: 1.5;
  }
  .cards {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(280px, 1fr));
    gap: 16px;
  }
  .card {
    border: 1px solid var(--app-pane-border);
    background: var(--app-inset);
    border-radius: var(--gb-radius-lg);
    padding: 20px;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .card p {
    margin: 0;
  }
  .card-actions {
    margin-top: auto;
    padding-top: 6px;
  }
  .card-head {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 8px;
  }
  :global(.pill) {
    font-size: 13px;
    font-weight: 600;
    padding: 3px 10px;
    border-radius: var(--gb-radius-pill);
    border: 1.5px solid var(--gb-border-strong);
  }
  :global(.pill.on) {
    border-color: var(--gb-primary);
    background: var(--gb-glow-primary);
  }
  :global(.pill.warn) {
    border-color: var(--gb-amber);
  }
  .card-actions {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
  }
  .card-actions > * {
    flex: 1;
  }
  p.warn {
    padding: 8px 10px;
    border-radius: var(--gb-radius);
    border: 1px solid var(--gb-amber);
  }
  :global(.pill.off) {
    border-style: dashed;
  }
  :global(button.primary),
  :global(button.ghost),
  :global(a.button) {
    font: inherit;
    font-weight: 600;
    border-radius: var(--gb-radius-pill);
    padding: 10px 18px;
    cursor: pointer;
    text-align: center;
    text-decoration: none;
  }
  :global(button.primary) {
    background: var(--gb-primary);
    color: var(--gb-on-primary);
    border: 2px solid var(--gb-primary);
  }
  :global(button.ghost),
  :global(a.button) {
    background: transparent;
    color: var(--gb-text);
    border: 2px solid var(--gb-text);
  }
  :global(button.sm) {
    padding: 6px 12px;
    font-size: 14px;
  }
  :global(button.danger:hover) {
    border-color: var(--gb-red);
    color: var(--gb-red);
  }
  /* aria-disabled keeps a busy button focusable (focus doesn't drop to the page) but looks the same. */
  :global(button:disabled),
  :global(button[aria-disabled="true"]) {
    opacity: 0.6;
    cursor: default;
  }
  :global(.note) {
    margin: 18px 0 0;
    padding: 12px 14px;
    border-radius: var(--gb-radius);
    border: 1px solid var(--gb-border-strong);
    white-space: pre-wrap;
    word-break: break-word;
  }
  .states-h {
    margin: 0 0 10px;
  }
  .starter-acts {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
  }
  :global(.note.ok) {
    border-color: var(--gb-primary);
    background: var(--gb-glow-primary);
  }
  :global(.note.error) {
    border-color: var(--gb-red);
  }
  .try {
    margin-top: 24px;
  }
  .prompts {
    list-style: none;
    padding: 0;
    margin: 12px 0;
    display: grid;
    gap: 10px;
  }
  .prompts li {
    display: grid;
    grid-template-columns: 1fr auto;
    align-items: center;
    gap: 4px 14px;
    padding: 12px 12px 12px 16px;
    border: 1px solid var(--app-pane-border);
    border-radius: var(--gb-radius);
    background: var(--app-inset);
  }
  .prompts li.lead {
    border: 1.5px solid var(--gb-primary);
  }
  .prompt-label {
    grid-column: 1 / -1;
    font-size: 13px;
    font-weight: 700;
    color: var(--gb-primary-hi);
  }
  .prompts code {
    font: 14px/1.55 ui-monospace, SFMono-Regular, Menlo, monospace;
    color: var(--gb-text);
    white-space: normal;
  }
  .copy {
    padding: 6px 14px;
    font-size: 13px;
  }
  :global(.small) {
    font-size: 14px;
  }
  .section-head input {
    font: inherit;
    padding: 10px 14px;
    border-radius: var(--gb-radius-pill);
    border: 1.5px solid var(--gb-border-strong);
    background: var(--app-pane);
    color: var(--gb-text);
    min-width: 260px;
  }
  .grid {
    list-style: none;
    padding: 0;
    margin: 0;
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(330px, 100%), 1fr));
    gap: 10px;
    align-items: start;
  }
  .tile {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 12px 14px;
    border: 1px solid var(--app-pane-border);
    border-radius: var(--gb-radius);
    background: var(--app-inset);
    transition: border-color 0.2s;
  }
  .tile:hover {
    border-color: var(--gb-border-strong);
  }
  @media (prefers-reduced-motion: reduce) {
    .tile,
    .tile:hover {
      transition: none;
      transform: none;
    }
  }
  .tile.have {
    border-color: var(--gb-primary);
  }
  .flag {
    width: 36px;
    height: 24px;
    object-fit: cover;
    border-radius: 3px;
    border: 1px solid var(--gb-border);
    flex: none;
  }
  .tile-row {
    display: flex;
    align-items: center;
    gap: 12px;
  }
  .tile-body {
    flex: 1;
    min-width: 0;
  }
  .tile-meta {
    font-size: 13px;
    overflow-wrap: anywhere;
  }
  .other summary {
    font-size: 13px;
    cursor: pointer;
    color: var(--gb-link);
    width: fit-content;
  }
  .other[open] summary {
    margin-bottom: 6px;
  }
  .other .tile-row {
    padding-left: 48px;
  }
  :global(button.link) {
    background: none;
    border: none;
    padding: 0 4px;
    font: inherit;
    font-size: 13px;
    color: var(--gb-link);
    text-decoration: underline;
    cursor: pointer;
  }
  .tile-name {
    font-weight: 600;
  }
  .tile-actions {
    display: flex;
    gap: 6px;
    flex: none;
  }
  /* A download's bar under its status line, in the brand colour on both themes. */
  .dl-bar {
    display: block;
    width: 100%;
    max-width: 260px;
    height: 6px;
    margin-top: 6px;
    border: 0;
    border-radius: 999px;
    overflow: hidden;
    appearance: none;
    background: color-mix(in srgb, var(--gb-primary) 18%, transparent);
    accent-color: var(--gb-primary);
  }
  .dl-bar::-webkit-progress-bar {
    background: color-mix(in srgb, var(--gb-primary) 18%, transparent);
  }
  .dl-bar::-webkit-progress-value {
    background: var(--gb-primary);
    border-radius: 999px;
    transition: width 0.3s ease;
  }
  .dl-bar::-moz-progress-bar {
    background: var(--gb-primary);
  }
  @media (prefers-reduced-motion: reduce) {
    .dl-bar::-webkit-progress-value {
      transition: none;
    }
  }
  :global(.spin) {
    width: 18px;
    height: 18px;
    border-radius: 50%;
    border: 2px solid var(--gb-border-strong);
    border-top-color: var(--gb-primary);
    animation: spin 0.8s linear infinite;
  }
  @keyframes -global-spin {
    to {
      transform: rotate(360deg);
    }
  }
  @media (prefers-reduced-motion: reduce) {
    :global(.spin) {
      animation: none;
    }
  }
  /* The folder bar: one line of path and buttons above the numbered steps. */
  section.folder {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 12px 20px;
    padding: 18px 24px;
  }
  .folder-main {
    min-width: 0;
    flex: 1 1 320px;
  }
  .folder-main h2 {
    font-family: var(--gb-font-display);
    font-size: 18px;
    margin: 0;
  }
  .folder-path {
    margin: 4px 0 2px;
    font-family: ui-monospace, "SF Mono", Menlo, monospace;
    font-size: 16px;
    font-weight: 600;
    overflow-wrap: anywhere;
  }
  .folder-main .small {
    margin: 0;
  }
  .folder-actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
  section.folder .note {
    flex-basis: 100%;
    margin: 0;
  }
  /* Phones: Settings gives every row the full width. The page and card padding shrink, the
     state grid never asks for more than the screen, and each tile's buttons wrap onto their
     own full-width line under the text instead of squeezing it. */
  @media (max-width: 600px) {
    main {
      padding: 20px 14px 40px;
    }
    .section-head h2 {
      font-size: 24px;
    }
    .card {
      padding: 16px 14px;
    }
    .cards {
      grid-template-columns: minmax(0, 1fr);
      gap: 12px;
    }
    .card-head {
      flex-wrap: wrap;
    }
    .grid {
      grid-template-columns: minmax(0, 1fr);
    }
    .tile-row {
      flex-wrap: wrap;
    }
    .tile-body {
      flex: 1 1 0;
    }
    .tile-actions {
      flex: 1 1 100%;
      flex-wrap: wrap;
    }
    .tile-actions :global(button) {
      flex: 1 1 auto;
    }
    .other .tile-row {
      padding-left: 0;
    }
  }
</style>
