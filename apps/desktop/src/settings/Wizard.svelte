<script lang="ts">
  // The first run: Settings as four steps instead of the long page. 1) where you live, 2) the
  // issues you care about, 3) the data (For You's own progress steps, from you.svelte.ts: the
  // state, Congress, Chicago's council for a Chicago ward, campaign money, finding the bills on
  // the issues), 4) Connect Claude, optional. Leaving step 2 saves the setup and starts the work;
  // it keeps going if the person moves on. Afterwards Settings is the normal page.
  import { onMount, tick, type Snippet } from "svelte";
  import JourneyPanel from "../home/JourneyPanel.svelte";
  import { chipText, ownOf, sameIssues, sameWhere, type Mine } from "../politicians/mine.ts";
  import { applySetup, retrySetup, you, type PendingWard } from "./you.svelte.ts";
  import WhereEditor from "./WhereEditor.svelte";
  import IssuePicker from "./IssuePicker.svelte";

  type Props = {
    jurisdictions: { code: string; name: string }[];
    /** Govbot is connected to Claude already. */
    connected: boolean;
    /** The Connect Claude cards (the page's own). */
    claude: Snippet;
    /** Finished (or skipped the last step): go to For You. */
    onfinish: () => void;
    /** "Set up later": the normal Settings page, For You asks again. */
    onlater: () => void;
  };
  let { jurisdictions, connected, claude, onfinish, onlater }: Props = $props();
  const nameOf = (code: string) => jurisdictions.find((j) => j.code === code)?.name ?? code.toUpperCase();

  const STEPS = ["Where you live", "Issues you care about", "Download your data", "Connect Claude"] as const;
  let step = $state(1);
  let heading: HTMLElement | null = $state(null);

  let draft = $state<Mine>({ state: "", lower: "", upper: "", cd: "", issues: [] });
  let pending = $state<PendingWard | null>(null);
  let ward = $state({ note: "", nearLine: false });
  let blocker = $state("");

  async function to(n: number) {
    step = n;
    await tick();
    window.scrollTo(0, 0);
    heading?.focus({ preventScroll: true });
  }
  /** The setup handed over last: going back and on again without a change doesn't start over. */
  let applied: Mine | null = null;
  function start() {
    const setup: Mine = { state: draft.state, lower: draft.lower, upper: draft.upper, cd: draft.cd, issues: [...draft.issues] };
    if (draft.ward) setup.ward = draft.ward;
    const words = ownOf(draft);
    if (Object.keys(words).length) setup.own = words;
    if (applied && sameWhere(applied, setup) && sameIssues(applied, setup) && (you.getting || you.mine)) return;
    applied = setup;
    you.wardNote = ward.note;
    you.wardNearLine = ward.nearLine;
    applySetup(setup, pending);
  }
  /** Why Next can't go on yet ("" when it can). Next stays focusable (aria-disabled) and says it. */
  const why = $derived(step === 1 ? blocker : step === 2 && !draft.issues.length ? "Choose at least one issue." : "");
  function next() {
    if (why) return;
    if (step === 2) start();
    void to(step + 1);
  }
  // Opened (a first run, or For You's button): focus the step's heading, so it is read out.
  onMount(() => {
    requestAnimationFrame(() => heading?.focus({ preventScroll: true }));
  });

  const ready = $derived(!!you.mine && !you.getting);
  const summary = $derived(
    [nameOf(draft.state), draft.lower && `House ${draft.lower}`, draft.upper && `Senate ${draft.upper}`, draft.cd && `U.S. House ${draft.cd}`, (you.mine?.ward ?? draft.ward) && `Ward ${you.mine?.ward ?? draft.ward}`, draft.issues.map(chipText).join(", ")]
      .filter(Boolean)
      .join(" · "),
  );
</script>

<section class="wizard" aria-labelledby="wizard-h">
  <p class="count" aria-hidden="true">Step {step} of {STEPS.length}</p>
  <ol class="steps" aria-label="Setup steps">
    {#each STEPS as name, i (name)}
      <li class:done={i + 1 < step} class:now={i + 1 === step} aria-current={i + 1 === step ? "step" : undefined}>
        <span class="dot" aria-hidden="true">{i + 1 < step ? "✓" : i + 1}</span>
        <span class="name">{name}</span>
      </li>
    {/each}
  </ol>
  <div class="bar" aria-hidden="true"><span style:width={`${(step / STEPS.length) * 100}%`}></span></div>

  <h1 id="wizard-h" bind:this={heading} tabindex="-1"><span class="sr">Step {step} of {STEPS.length}: </span>{STEPS[step - 1]}</h1>

  {#if step === 1}
    <p class="lede">Govbot shows what the people who represent you did. It needs your districts, not your address.</p>
    <WhereEditor {jurisdictions} bind:draft bind:pending bind:ward bind:blocker saved={null} startOpen={!draft.state} level={2} />
    <p class="small">Your address is never stored. Govbot keeps your state and districts, your issues, and the bills it found, all on this computer.</p>
  {:else if step === 2}
    <p class="lede">Choose a few, or add one in your own words. Govbot finds the bills about them on your computer.</p>
    <IssuePicker bind:issues={draft.issues} bind:own={draft.own} />
  {:else if step === 3}
    <p class="lede">
      Govbot downloads {nameOf(draft.state)}'s current session and who holds each seat, then finds the bills on your issues: a few
      minutes. Finding them happens on this computer; the first time, Govbot also downloads the model it uses for that (about 90 MB).
      Congress{draft.ward || pending ? ", Chicago's City Council" : ""} and campaign money follow. You can go on while it works.
    </p>
    <p class="summary"><strong>{summary}</strong></p>
    {#if you.wardNote && !you.mine?.ward}<p class="small">{you.wardNote}</p>{/if}
    <JourneyPanel defs={you.defs} />
    {#if you.error}
      <p class="error" role="alert">Didn't finish: {you.error}</p>
      <button class="ghost sm" onclick={retrySetup}>Try again</button>
    {/if}
    <p class={ready && !you.error ? "note ok" : "sr"} role="status">{ready && !you.error ? "Your politicians are ready. Anything still listed above keeps going in the background." : ""}</p>
  {:else}
    <p class="lede">Optional. Connect Govbot to Claude Code or Claude Desktop to ask about bills, votes and your legislators in plain words. You can do this later in Settings.</p>
    {@render claude()}
  {/if}

  <div class="actions">
    {#if step === 1}
      <button class="link" onclick={onlater}>Set up later</button>
    {:else}
      <button class="ghost" onclick={() => to(step - 1)}>Back</button>
    {/if}
    <span class="grow"></span>
    {#if step === 1}
      <button class="primary" aria-disabled={!!why} aria-describedby="wizard-why" onclick={next}>Next</button>
    {:else if step === 2}
      <button class="primary" aria-disabled={!!why} aria-describedby="wizard-why" onclick={next}>Next: download your data</button>
    {:else if step === 3}
      <button class="primary" onclick={next}>{ready ? "Next" : "Next (the download keeps going)"}</button>
    {:else}
      {#if !connected}<button class="ghost" onclick={onfinish}>Skip</button>{/if}
      <button class="primary" onclick={onfinish}>Finish: go to For You</button>
    {/if}
  </div>
  <p class="why" id="wizard-why" role="status">{why}</p>
</section>

<style>
  .wizard {
    max-width: 860px;
    margin: 8px auto 24px;
    background: var(--app-pane);
    border: 1px solid var(--app-pane-border);
    border-radius: var(--gb-radius-lg, 16px);
    box-shadow: var(--app-lift);
    padding: 22px 24px;
  }
  h1 {
    margin: 10px 0 8px;
    font-size: 26px;
  }
  h1:focus {
    outline: none;
  }
  .count {
    margin: 0 0 8px;
    font-size: 13px;
    font-weight: 700;
    color: var(--gb-text-muted);
  }
  .steps {
    list-style: none;
    margin: 0 0 10px;
    padding: 0;
    display: flex;
    gap: 6px 18px;
    flex-wrap: wrap;
  }
  .steps li {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 13px;
    color: var(--gb-text-muted);
  }
  .steps li.now {
    color: var(--gb-text);
    font-weight: 700;
  }
  .dot {
    display: inline-grid;
    place-items: center;
    width: 22px;
    height: 22px;
    border-radius: 50%;
    border: 1.5px solid var(--gb-border-strong);
    font-size: 12px;
    font-weight: 700;
  }
  .now .dot,
  .done .dot {
    background: var(--gb-primary);
    border-color: var(--gb-primary);
    color: var(--gb-on-primary, #fff);
  }
  .bar {
    height: 4px;
    border-radius: 2px;
    background: var(--app-inset);
    overflow: hidden;
  }
  .bar span {
    display: block;
    height: 100%;
    background: var(--gb-primary);
    transition: width 0.2s;
  }
  @media (prefers-reduced-motion: reduce) {
    .bar span {
      transition: none;
    }
  }
  .lede {
    margin: 0 0 16px;
    color: var(--gb-text-muted);
  }
  .summary {
    margin: 0 0 8px;
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px;
    margin-top: 22px;
  }
  .grow {
    flex: 1;
  }
  .why {
    min-height: 1.4em;
    margin: 8px 0 0;
    text-align: right;
    font-size: 13px;
    color: var(--gb-text-muted);
  }
  .link {
    font: inherit;
    font-size: 14px;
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
  /* Phones: only the step being done is named; the dots say where it is. */
  @media (max-width: 600px) {
    .wizard {
      padding: 16px 14px;
      margin-top: 0;
    }
    .steps li:not(.now) .name {
      display: none;
    }
    h1 {
      font-size: 22px;
    }
    /* Full width on its own line, after Back/Skip: drawn in the order it is tabbed. */
    .actions .primary {
      flex: 1 1 100%;
    }
    .grow {
      display: none;
    }
  }
</style>
