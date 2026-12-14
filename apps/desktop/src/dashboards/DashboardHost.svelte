<script lang="ts">
  // One installed dashboard: its sandboxed frame, the bridge it talks to and its Sources drawer
  // (DASHBOARDS.md section 3). The frame has allow-scripts only: no same origin, no forms, no
  // popups, no top navigation, and its page CSP allows no network. Everything it gets comes
  // through `bridge.ts`, which checks every message. The manifest is read here, from Rust
  // (`dashboard_manifest`, bounded and checked), never taken from whoever listed the tab.
  // The tab's menu owns "Check sources" and "Reload": pass them as `checking` and `reloads`.
  import { onDestroy, untrack } from "svelte";
  import Sources from "../home/Sources.svelte";
  import { createBridge, FRAME_ORIGIN, ledgerFor, sectionsFor, type HostDeps, type Manifest, type Settings, type Theme } from "./bridge.ts";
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
    query?: (dashboard: string, catalog: string, request: Parameters<HostDeps["query"]>[1]) => ReturnType<HostDeps["query"]>;
    /** The frame's URL: the entry page with a one-time token from Rust. */
    url?: (id: string, entry: string) => Promise<string>;
  } = $props();

  let manifest = $state<Full | null>(null);
  let frame: HTMLIFrameElement | null = $state(null);
  let height = $state(600);
  // Bumped on every `show`, so the drawer and the unshown list follow the ledger.
  let shownTick = $state(0);
  let rowsTick = $state(0);
  // The frame loads its entry once, by a URL with a one-time token. A second load means the page
  // navigated itself (Rust refused the page, and the window allows no other site); its bridge is
  // cut off.
  let loads = 0;
  let left = $state(false);
  // Empty until Rust hands over the URL; the frame exists only while there is one.
  let src = $state("");
  let failed = $state("");
  let sources: Sources | null = $state(null);
  let lastOpen = 0;

  const ledger = $derived(ledgerFor(id));
  const NONE: Full = { id: "", name: "", entry: "", catalogs: [] };
  const bridge = $derived(
    createBridge(
      {
        manifest: manifest ?? NONE,
        catalogs,
        query: (catalog, request) => query(id, catalog, request),
        settings: () => settings,
        theme: () => theme,
        openSources: (ref) => {
          // A dashboard can't pop the drawer in a loop: at most once a second.
          const now = Date.now();
          if (now - lastOpen < 1000) return;
          lastOpen = now;
          void sources?.showAt(`show:${ref}`);
        },
        resize: (h) => (height = Math.max(120, h)),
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

  function post(msg: unknown) {
    // "*" because the frame's origin is opaque; `frame.contentWindow` is the only window it
    // can reach, and it can only ever hold a govbot-dash page.
    if (!left) frame?.contentWindow?.postMessage(msg, "*");
  }

  async function onMessage(e: MessageEvent) {
    if (left || !manifest || !frame || e.source !== frame.contentWindow || e.origin !== FRAME_ORIGIN) return;
    const type = (e.data as { type?: unknown } | null)?.type;
    const reply = await bridge.handle(e.data);
    if (!reply) return;
    if (type === "show") shownTick++;
    if (type === "query") rowsTick++;
    post(reply);
  }

  function onLoad() {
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
  }

  async function start() {
    loads = 0;
    left = false;
    failed = "";
    src = "";
    try {
      const m = given ?? (await readManifest(id));
      manifest = m;
      src = await url(id, m.entry);
    } catch (e) {
      failed = String(e);
    }
  }
  const reload = start;

  // Load (again) for another dashboard, or when the tab menu says Reload.
  $effect(() => {
    void id;
    void reloads;
    untrack(() => void start());
  });
  $effect(() => {
    window.addEventListener("message", onMessage);
    return () => window.removeEventListener("message", onMessage);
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
  onDestroy(() => (left = true));
</script>

<div class="dash-host">
  <div class="bar">
    <Sources bind:this={sources} title={manifest?.name ?? id} {sections} label="(sources)" />
  </div>

  {#if failed}
    <p class="left" role="alert">Govbot couldn't open {manifest?.name ?? id}: {failed}</p>
  {/if}
  {#if left}
    <div class="left" role="alert">
      <p>This dashboard tried to leave its own page, so Govbot stopped it.</p>
      <button type="button" onclick={reload}>Reload {manifest?.name ?? id}</button>
    </div>
  {/if}
  {#if src && !left}
    <iframe
      bind:this={frame}
      sandbox="allow-scripts"
      allow="camera 'none'; microphone 'none'; geolocation 'none'; clipboard-read 'none'; clipboard-write 'none'; display-capture 'none'; usb 'none'; serial 'none'; hid 'none'; bluetooth 'none'"
      referrerpolicy="no-referrer"
      title={manifest?.name ?? id}
      {src}
      style:height={`${height}px`}
      onload={onLoad}
    ></iframe>
  {/if}

  {#if checking}
    <section class="unshown" aria-label="Records shown without a source">
      {#if unshown.length}
        <h3>{unshown.length} {unshown.length === 1 ? "record" : "records"} given to this dashboard but never shown with a source</h3>
        <ul>
          {#each unshown.slice(0, 200) as r (r._id)}
            <li><span class="cat">{r.catalog}</span> {r.text}</li>
          {/each}
        </ul>
        {#if unshown.length > 200}<p class="more">And {unshown.length - 200} more.</p>{/if}
      {:else}
        <p>Every record this dashboard was given is behind a number or row it showed with a source.</p>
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
  iframe {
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
  .unshown h3 {
    font-size: 14px;
    margin: 4px 0 8px;
  }
  .unshown ul {
    list-style: none;
    padding: 0;
    margin: 0;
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
</style>
