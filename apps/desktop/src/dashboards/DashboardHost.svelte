<script lang="ts">
  // One installed dashboard: its sandboxed frame, the bridge it talks to and its Sources drawer
  // (DASHBOARDS.md section 3). The frame has allow-scripts only: no same origin, no forms, no
  // popups, no top navigation, and its page CSP allows no network. Everything it gets comes
  // through `bridge.ts`, which checks every message. The manifest is read here, from Rust
  // (`dashboard_manifest`, bounded and checked), never taken from whoever listed the tab.
  // The tab's menu owns "Check sources" and "Reload": pass them as `checking` and `reloads`.
  //
  // Each load of the page is a generation: a new frame element, a new ledger, a fresh token. An
  // answer to a page that is gone (reloaded, or another dashboard now) is dropped.
  import { onDestroy, tick, untrack } from "svelte";
  import Sources from "../home/Sources.svelte";
  import { createBridge, effectiveManifest, FRAME_ORIGIN, Ledger, sectionsFor, type HostDeps, type Manifest, type Settings, type Theme } from "./bridge.ts";
  import { frameUrl, listCatalogs, queryCatalog, readManifest } from "./catalogs.ts";

  type Full = Manifest & { entry: string };

  let {
    id,
    settings,
    theme,
    checking = false,
    reloads = 0,
    manifest: given = undefined,
    catalogs = listCatalogs,
    query = queryCatalog,
    url = frameUrl,
  }: {
    id: string;
    settings: Settings;
    theme: Theme;
    /** The tab menu's "Check sources". */
    checking?: boolean;
    /** Bumped by the tab menu's "Reload". */
    reloads?: number;
    /** Tests only: a manifest instead of Rust's read. */
    manifest?: Full;
    catalogs?: HostDeps["catalogs"];
    /** Always called with this dashboard's id, so the catalog layer checks its manifest too. */
    query?: (dashboard: string, catalog: string, request: Parameters<HostDeps["query"]>[1], issues: string[]) => ReturnType<HostDeps["query"]>;
    /** The frame's URL: the entry page with a one-time token from Rust. */
    url?: (id: string, entry: string) => Promise<string>;
  } = $props();

  let manifest = $state<Full | null>(null);
  let frame: HTMLIFrameElement | null = $state(null);
  let wrap: HTMLDivElement | null = $state(null);
  let failButton: HTMLButtonElement | null = $state(null);
  let height = $state(600);
  // Bumped on every `show` and `query`, so the drawer and the lists follow the ledger.
  let shownTick = $state(0);
  let rowsTick = $state(0);
  // The page's generation: bumped by every start(), it keys the frame element.
  let gen = $state(0);
  // The frame loads its entry once, by a URL with a one-time token. A second load means the page
  // navigated itself (Rust refused the page, and the window allows no other site); its bridge is
  // cut off.
  let loads = 0;
  let left = $state(false);
  // Empty until Rust hands over the URL; the frame exists only while there is one.
  let src = $state("");
  let failed = $state<string | null>(null);
  let sources: Sources | null = $state(null);
  let ledger = $state.raw(new Ledger());
  // After a Reload from this component, focus goes to the frame's box (not into the page, which
  // would count as entering it) and the change is announced.
  let focusOnLoad = false;
  let status = $state("");
  // open-sources: only right after a click in the frame, never over an open drawer, and less
  // often each time the person closes a drawer the dashboard opened. A click anywhere in the app
  // also gives this window activation for 5 s (WebKit and Chromium), so activation counts for the
  // frame only once the person has entered it (clicked into it, or Tabbed in) since their last
  // input in the app itself. Focus put back by the app (the drawer closing) is not entering.
  const ACTIVATION_MS = 5000;
  let lastAppInput = 0;
  let lastWasTab = false;
  let lastEntry = 0;
  let dashOpened = false;
  let nextOpen = 0;
  let lastClose = 0;
  // After the drawer closes, a page that keeps the activation alive must wait this long to reopen it.
  // Fixed, not growing: a person checking one source after another is never held up for seconds.
  const COOLDOWN_MS = 1000;
  // resize: at most once a frame.
  let wanted = 0;
  let raf = 0;

  const name = $derived(manifest?.name ?? id);
  const NONE: Full = { id: "", name: "", entry: "", catalogs: [] };
  const bridge = $derived(
    createBridge(
      {
        manifest: manifest ? effectiveManifest(manifest) : NONE,
        catalogs,
        query: (catalog, request, issues) => query(id, catalog, request, issues),
        settings: () => settings,
        theme: () => theme,
        openSources,
        resize: (h) => {
          wanted = h;
          if (!raf) raf = requestAnimationFrame(() => ((raf = 0), (height = Math.max(120, wanted))));
        },
      },
      ledger,
    ),
  );
  const sections = $derived.by(() => {
    void shownTick;
    return sectionsFor(ledger, ledger.shown.keys());
  });
  const unshown = $derived.by(() => {
    void shownTick;
    void rowsTick;
    return checking ? ledger.unshown() : [];
  });
  const unsourced = $derived.by(() => {
    void shownTick;
    return checking ? ledger.unsourced() : [];
  });

  function openSources(ref: string): boolean {
    // The person clicked in the dashboard just now: focus is in the frame and the click's
    // activation reaches this window (WebKit and WebView2 both pass it up from a frame).
    const now = Date.now();
    const inFrame = !!frame && document.activeElement === frame;
    const fromFrame = lastEntry > lastAppInput || now - lastAppInput >= ACTIVATION_MS;
    const active = navigator.userActivation?.isActive ?? true;
    if (!inFrame || !fromFrame || !active || sources?.isOpen() || now < nextOpen) return false;
    dashOpened = true;
    // The drawer gives focus back to whatever had it: make that the frame's box, so the next
    // click into the page counts as entering it again (and a returned focus is no click).
    wrap?.focus({ preventScroll: true });
    void sources?.showAt(`show:${ref}`);
    return true;
  }
  // Input events in the app's own document; a click or key inside the frame never reaches these.
  function appInput(e: Event) {
    lastAppInput = Date.now();
    lastWasTab = e instanceof KeyboardEvent && e.key === "Tab";
  }
  // The window loses focus when it moves into the frame. Right after an app click or key other
  // than Tab, that is the app moving focus (the drawer's close returns it to the frame).
  function windowBlur() {
    setTimeout(() => {
      if (!frame || document.activeElement !== frame) return;
      if (lastWasTab || Date.now() - lastAppInput > 100) lastEntry = Date.now();
    });
  }
  function drawerClosed() {
    if (!dashOpened) return;
    dashOpened = false;
    lastClose = Date.now();
    nextOpen = lastClose + COOLDOWN_MS;
  }

  function post(msg: unknown) {
    // "*" because the frame's origin is opaque; `frame.contentWindow` is the only window it
    // can reach, and it can only ever hold this dashboard's page.
    if (!left) frame?.contentWindow?.postMessage(msg, "*");
  }

  async function onMessage(e: MessageEvent) {
    const asker = frame?.contentWindow;
    if (left || !manifest || !asker || e.source !== asker || e.origin !== FRAME_ORIGIN) return;
    const my = gen;
    const b = bridge;
    const type = (e.data as { type?: unknown } | null)?.type;
    const reply = await b.handle(e.data);
    // The page that asked may be gone by now (Reload, another dashboard in this tab): its answer
    // goes nowhere, and never to the page that replaced it.
    if (!reply || my !== gen || left || frame?.contentWindow !== asker) return;
    if (type === "show") shownTick++;
    if (type === "query") rowsTick++;
    asker.postMessage(reply, "*");
  }

  function onLoad(my: number) {
    if (my !== gen) return;
    loads++;
    if (loads > 1) {
      // Take the frame away altogether: whatever page it reached goes with it.
      left = true;
      src = "";
      return;
    }
    // Events the page may have missed while it loaded.
    post(bridge.themeEvent());
    const ev = bridge.settingsEvent();
    if (ev) post(ev);
    if (checking) post(bridge.checkEvent(true));
    if (focusOnLoad) {
      focusOnLoad = false;
      wrap?.focus();
      status = `${name} reloaded.`;
    }
  }

  async function start() {
    const my = ++gen;
    loads = 0;
    left = false;
    failed = null;
    src = "";
    height = 600;
    if (raf) cancelAnimationFrame(raf);
    raf = 0;
    ledger = new Ledger();
    dashOpened = false;
    nextOpen = 0;
    lastClose = 0;
    try {
      const m = given ?? (await readManifest(id));
      if (my !== gen) return;
      manifest = m;
      const u = await url(id, m.entry);
      if (my !== gen) return;
      src = u;
    } catch (e) {
      // Rust's reasons are plain sentences without paths; anything else isn't shown.
      if (my !== gen) return;
      failed = typeof e === "string" ? e.slice(0, 200) : "";
      status = "";
      if (focusOnLoad) {
        // A Reload that failed again: focus stays on the failure's own Reload button.
        focusOnLoad = false;
        await tick();
        failButton?.focus();
      }
    }
  }
  async function reload() {
    focusOnLoad = true;
    status = `Reloading ${name}.`;
    await start();
  }

  // Load (again) for another dashboard, or when the tab menu says Reload.
  $effect(() => {
    void id;
    void reloads;
    untrack(() => void start());
  });
  $effect(() => {
    window.addEventListener("message", onMessage);
    window.addEventListener("pointerdown", appInput, true);
    window.addEventListener("keydown", appInput, true);
    window.addEventListener("blur", windowBlur);
    return () => {
      window.removeEventListener("message", onMessage);
      window.removeEventListener("pointerdown", appInput, true);
      window.removeEventListener("keydown", appInput, true);
      window.removeEventListener("blur", windowBlur);
    };
  });
  // Settings and theme changes go to the page as events (settings only if it listens).
  $effect(() => {
    void settings;
    const ev = untrack(() => bridge.settingsEvent());
    if (ev) untrack(() => post(ev));
  });
  $effect(() => {
    void theme;
    untrack(() => post(bridge.themeEvent()));
  });
  $effect(() => {
    const on = checking;
    untrack(() => post(bridge.checkEvent(on)));
  });
  onDestroy(() => {
    left = true;
    if (raf) cancelAnimationFrame(raf);
  });
</script>

<div class="dash-host">
  <!-- Only with something sourced to show, and only while a page is running. -->
  {#if sections.length && failed === null && !left}
    <div class="bar">
      <Sources bind:this={sources} title={name} {sections} label="(sources)" onclosed={drawerClosed} />
    </div>
  {/if}
  <p class="sr" role="status">{status}</p>
  {#if manifest?.settings_withheld && manifest.listens?.length}
    <p class="withheld">Govbot doesn't share your districts or issues with dashboards from outside Govbot on this computer yet.</p>
  {/if}

  {#if failed !== null}
    <div class="left" role="alert">
      <p>{name} didn't open.{failed ? ` ${failed}` : ""}</p>
      <button type="button" class="ghost" bind:this={failButton} onclick={reload}>Try again</button>
    </div>
  {:else if left}
    <div class="left" role="alert">
      <p>{name} tried to leave its own page, so Govbot stopped it.</p>
      <button type="button" class="ghost" onclick={reload}>Try again</button>
    </div>
  {:else if src}
    <div class="frame" bind:this={wrap} tabindex="-1" role="group" aria-label={`Dashboard: ${name}`}>
    {#key gen}
      {@const my = gen}
      <iframe
        bind:this={frame}
        sandbox="allow-scripts"
        allow="camera 'none'; microphone 'none'; geolocation 'none'; clipboard-read 'none'; clipboard-write 'none'; display-capture 'none'; usb 'none'; serial 'none'; hid 'none'; bluetooth 'none'"
        referrerpolicy="no-referrer"
        title={`Dashboard: ${name}`}
        {src}
        style:height={`${height}px`}
        style:color-scheme={theme}
        onload={() => onLoad(my)}
      ></iframe>
    {/key}
    </div>
  {/if}

  {#if checking}
    <section class="unshown" aria-labelledby="dash-unshown-h">
      {#if unshown.length}
        <h2 id="dash-unshown-h">{unshown.length} {unshown.length === 1 ? "record" : "records"} given to this dashboard but never shown with a source</h2>
        <!-- A list that scrolls must take focus, or a keyboard can't scroll it (WCAG 2.1.1). -->
        <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
        <div class="scroll" role="region" tabindex="0" aria-label="Records never shown, a list you can scroll">
          <ul>
            {#each unshown.slice(0, 200) as r (r._id)}
              <li><span class="cat">{r.catalog}</span> {r.text}</li>
            {/each}
          </ul>
        </div>
        {#if unshown.length > 200}<p class="more">And {unshown.length - 200} more.</p>{/if}
      {:else}
        <h2 id="dash-unshown-h">Every record this dashboard was given is behind a number or row it showed with a source.</h2>
      {/if}
      {#if unsourced.length}
        <p>{unsourced.length} shown {unsourced.length === 1 ? "record has" : "records have"} no source Govbot can read:</p>
        <ul>
          {#each unsourced.slice(0, 50) as r (r._id)}
            <li><span class="cat">{r.catalog}</span> {r.text}</li>
          {/each}
        </ul>
      {/if}
    </section>
  {/if}
</div>

<style>
  .dash-host {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .bar {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 16px;
    font-size: 13px;
  }
  .frame:focus-visible {
    outline: 2px solid var(--gb-primary);
    outline-offset: 2px;
  }
  iframe {
    display: block;
    width: 100%;
    border: 0;
    background: var(--gb-surface);
    border-radius: var(--gb-radius);
  }
  .left {
    padding: 16px;
    border: 1px solid var(--gb-border);
    border-radius: var(--gb-radius);
  }
  .unshown {
    font-size: 13px;
    padding: 8px 12px;
    border: 1px solid var(--gb-border);
    border-radius: var(--gb-radius);
  }
  .unshown h2 {
    font-size: 14px;
    margin: 4px 0 8px;
  }
  .unshown ul {
    list-style: none;
    padding: 0;
    margin: 0;
  }
  .scroll {
    max-height: 240px;
    overflow-y: auto;
  }
  .unshown li {
    padding: 4px 0;
    border-top: 1px solid var(--gb-border);
  }
  .cat {
    color: var(--gb-text-2);
    margin-right: 6px;
  }
  .more {
    color: var(--gb-text-2);
  }
  .withheld {
    font-size: 13px;
    color: var(--gb-text-2);
    margin: 0;
  }
  .sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
    white-space: nowrap;
  }
</style>
