<script lang="ts" module>
  let instances = 0;
</script>

<script lang="ts">
  // The "(sources)" button and the drawer it opens: for each number, how it was worked out
  // and every item counted, each linked to the official record and to the govbot data file it
  // was read from. Reused by every part of Home that shows a number.
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { tick } from "svelte";
  import head from "../../assets/govbot-head-32.png";
  import Credit from "../credits/Credit.svelte";
  import type { CreditKind } from "../credits/credits.ts";
  import { commitGone, fileUrl, linkLabel, officialLink, type SourceSection } from "./sources.ts";

  let {
    title,
    sections,
    version = "",
    label = "(sources)",
    credit,
    onclosed,
  }: {
    /** What the drawer is about, e.g. "Margaret Croke's scorecard". */
    title: string;
    sections: SourceSection[];
    /** The rules the numbers follow, named in the drawer (e.g. "scorecard.v1"). */
    version?: string;
    label?: string;
    /** Who gathered the data behind these numbers: a quiet "Powered by" line at the foot. */
    credit?: CreditKind | CreditKind[];
    /** Called when the drawer closes (the dashboard host backs off on it). */
    onclosed?: () => void;
  } = $props();

  const FEW = 25;
  let dialog: HTMLDialogElement | null = $state(null);
  let open = $state(false);
  let all = $state(new Set<number>());
  // What a section's action said after it ran, by section.
  let said = $state<Record<number, string>>({});

  const uid = `src${++instances}`;
  /** Open the drawer at one section (its heading focused), e.g. from a card's row: by the
   *  section's id ("area:housing"), so it lands on that section whatever comes before it. */
  export async function showAt(id: string) {
    await show();
    const i = Math.max(0, sections.findIndex((s) => s.id === id));
    const h = document.getElementById(`${uid}-${i}`);
    h?.scrollIntoView({ block: "start" });
    h?.focus();
  }
  // repo@commit -> gone from GitHub: its file links point at HEAD instead.
  let gone = $state(new Set<string>());
  // Whatever opened the drawer (this button or a card row's): focus goes back there on close.
  let opener: HTMLElement | null = null;
  // The content renders first, then the dialog opens: showModal focuses its first control, which
  // must exist by then (else the first open focuses an empty, unnamed dialog).
  async function show() {
    said = {};
    opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    all = new Set();
    open = true;
    await tick();
    dialog?.showModal();
    const cites = new Map(sections.flatMap((s) => s.evidence).filter((e) => e.citation?.commit).map((e) => [`${e.citation!.repo}@${e.citation!.commit}`, e.citation!]));
    for (const [key, c] of cites) {
      void commitGone(c).then((g) => {
        if (g && !gone.has(key)) gone = new Set([...gone, key]);
      });
    }
  }
  function close() {
    dialog?.close();
  }
  function closed() {
    open = false;
    opener?.focus();
    opener = null;
    onclosed?.();
  }
  export function isOpen(): boolean {
    return open;
  }
  // A click on the dimmed backdrop lands on the dialog itself, outside its box: close.
  function backdrop(e: MouseEvent) {
    if (e.target !== dialog || !dialog) return;
    const r = dialog.getBoundingClientRect();
    if (e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom) close();
  }
  function keys(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      close();
    }
  }
  function go(url: string | null) {
    if (url) void openUrl(url);
  }
</script>

<!-- The name starts with the visible words ("(sources)", "(see all in sources)") so voice control
     finds it by what it says; the hidden rest says what for. -->
<button class="sources-btn" type="button" onclick={show} aria-haspopup="dialog">
  <img src={head} alt="" width="16" height="16" />
  <span>{label}</span><span class="sr"> for {title}</span>
</button>

<dialog bind:this={dialog} class="sources" aria-labelledby={`${uid}-h`} onclose={closed} onclick={backdrop} onkeydown={keys}>
  {#if open}
    <header>
      <h2 id={`${uid}-h`}><img src={head} alt="" width="20" height="20" /> Sources: {title}</h2>
      <button class="close" type="button" onclick={close} aria-label={`Close sources for ${title}`}><span aria-hidden="true">✕</span> Close</button>
    </header>
    {#if version}<p class="rules">Worked out with Govbot's {version} rules, from data on this computer.</p>{/if}
    {#each sections as s, i (s.heading + i)}
      <section>
        <h3 id={`${uid}-${i}`} tabindex="-1">
          {s.heading}
          {#if s.letter}<span class="letter">{s.letter}</span>{/if}
          {#if s.value}<span class="value">{s.value}</span>{/if}
        </h3>
        {#if s.formula}<p class="formula">{s.formula}</p>{/if}
        {#each s.notes ?? [] as n (n)}<p class="note">{n}</p>{/each}
        {#if s.action}
          {@const a = s.action}
          <div class="action">
            {#if a.hint}<p class="hint">{a.hint}</p>{/if}
            <button class="act" type="button" aria-label={a.aria} onclick={async () => (said = { ...said, [i]: await a.run() })}>{a.label}</button>
            <span class="said" role="status">{said[i] ?? ""}</span>
          </div>
        {/if}
        {#if s.evidence.length}
          <ul>
            {#each all.has(i) ? s.evidence : s.evidence.slice(0, FEW) as e, j (j)}
              {@const official = officialLink(e)}
              {@const moved = !!e.citation && gone.has(`${e.citation.repo}@${e.citation.commit}`)}
              {@const file = fileUrl(e.citation, moved)}
              <li>
                <span>{e.text}</span>
                {#if official || file}
                  <span class="links">
                    {#if official}<button class="link" type="button" onclick={() => go(official.url)} title={official.url}>{linkLabel(official)} ↗</button>{/if}
                    {#if file}<button class="link" type="button" onclick={() => go(file)} title={moved ? `The data has changed since this was read (at ${e.citation?.commit}); this opens the file as it is now.` : undefined}>{moved ? "Govbot data file (github.com; data has since changed) ↗" : "Govbot data file (github.com) ↗"}</button>{/if}
                  </span>
                {/if}
              </li>
            {/each}
          </ul>
          {#if s.evidence.length > FEW && !all.has(i)}
            <button class="link" type="button" onclick={() => (all = new Set([...all, i]))}>Show all {s.evidence.length}</button>
          {/if}
        {:else if s.empty}
          <p class="note">{s.empty}</p>
        {/if}
      </section>
    {/each}
    {#if credit}<footer class="credit-foot">{#each [credit].flat() as k (k)}<Credit kind={k} />{/each}</footer>{/if}
  {/if}
</dialog>

<style>
  .sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
    white-space: nowrap;
  }
  .credit-foot {
    margin-top: 16px;
    padding-top: 8px;
    border-top: 1px solid color-mix(in srgb, currentColor 18%, transparent);
  }
  .sources-btn {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    background: none;
    border: 0;
    padding: 2px 4px;
    color: var(--gb-link);
    font: inherit;
    font-size: 13px;
    cursor: pointer;
    border-radius: var(--gb-radius);
  }
  h3:focus {
    outline: none;
  }
  h3:focus-visible {
    outline: 2px solid var(--gb-primary);
    outline-offset: 2px;
  }
  .sources-btn:hover span {
    text-decoration: underline;
  }
  .sources {
    margin: 0 0 0 auto;
    height: 100vh;
    max-height: 100vh;
    width: min(560px, 100vw);
    border: 0;
    border-left: 1px solid var(--gb-border);
    padding: 20px 24px;
    background: var(--gb-elevated, var(--gb-surface));
    color: var(--gb-text);
    box-shadow: var(--gb-shadow);
    overflow-y: auto;
  }
  .sources::backdrop {
    background: rgb(0 0 0 / 0.35);
  }
  /* Pinned while the drawer scrolls, so Close is always in reach. */
  header {
    position: sticky;
    top: -20px;
    z-index: 1;
    margin: -20px -24px 0;
    padding: 14px 24px;
    background: var(--gb-elevated, var(--gb-surface));
    border-bottom: 1px solid var(--gb-border);
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
  }
  .close {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font: inherit;
    font-size: 13px;
    font-weight: 600;
    padding: 5px 14px;
    border-radius: var(--gb-radius-pill);
    border: 1.5px solid var(--gb-text);
    background: none;
    color: var(--gb-text);
    cursor: pointer;
  }
  .close:hover {
    background: var(--gb-hover);
  }
  .close:focus-visible {
    outline: 2px solid var(--gb-primary);
    outline-offset: 2px;
  }
  h2 {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 18px;
    margin: 0;
  }
  h3 {
    scroll-margin-top: 72px;
    display: flex;
    align-items: baseline;
    gap: 10px;
    font-size: 15px;
    margin: 18px 0 4px;
  }
  .letter {
    font-weight: 700;
    font-size: 16px;
  }
  .value,
  .rules,
  .note {
    color: var(--gb-text-2);
    font-size: 13px;
  }
  .formula {
    font-size: 13px;
    margin: 4px 0;
    padding: 6px 8px;
    background: var(--gb-surface-2);
    border-radius: var(--gb-radius);
  }
  ul {
    list-style: none;
    padding: 0;
    margin: 6px 0;
  }
  li {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 6px 0;
    border-top: 1px solid var(--gb-border);
    font-size: 13px;
  }
  .links {
    display: flex;
    gap: 12px;
  }
  .action {
    margin: 6px 0;
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 12px;
  }
  .hint {
    flex-basis: 100%;
    margin: 0;
    font-size: 13px;
    color: var(--gb-text-2);
  }
  .said {
    font-size: 13px;
  }
  .act {
    font: inherit;
    font-size: 13px;
    font-weight: 600;
    padding: 4px 12px;
    border-radius: var(--gb-radius-pill);
    border: 1.5px solid var(--gb-text);
    background: none;
    color: var(--gb-text);
    cursor: pointer;
  }
  .act:hover {
    background: var(--gb-hover);
  }
  .link {
    background: none;
    border: 0;
    padding: 0;
    color: var(--gb-link);
    font: inherit;
    font-size: 12px;
    text-decoration: underline;
    cursor: pointer;
  }
</style>
