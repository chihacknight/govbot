<script lang="ts">
  // Home: "Audit your politicians". The shell other pieces mount into, top to bottom:
  // the Connect banner, a line naming where you live and your issues (chosen in Settings > You),
  // your politicians' scorecards, the executive branch (no grades: what the records show they
  // did), recommended bill updates, executive orders and how your issues are found. The My
  // Politicians flow does the setup's work and hands its audit and issues to the dashboard below.
  import Credit from "../credits/Credit.svelte";
  import { improveIssue } from "./improve.ts";
  import { billsPlace } from "./improveTagging.ts";
  import ConnectBanner from "./ConnectBanner.svelte";
  import MyPoliticians from "../politicians/MyPoliticians.svelte";
  import { byOffice, type Audit } from "../politicians/audit.ts";
  import type { BillRef } from "../explorer/explorer.ts";
  import Scorecard from "./Scorecard.svelte";
  import Recommended from "./Recommended.svelte";
  import ExecOrders from "./ExecOrders.svelte";
  import Executives from "./Executives.svelte";
  import ImproveTagging from "./ImproveTagging.svelte";
  import Money from "./Money.svelte";
  import { fetchMoney } from "./fec.svelte.ts";
  import { hasFec } from "./money.ts";
  import { grade } from "./scorecard.ts";
  import { rankAgainstChambers, ranking } from "./chambers.svelte.ts";

  // The chamber-wide ranking starts (in the background) once per look; the cards show first.
  let ranked: Audit | null = null;
  function startRanking(audit: Audit, issues: string[]): null {
    if (ranked !== audit) {
      ranked = audit;
      queueMicrotask(() => rankAgainstChambers(audit, issues));
    }
    return null;
  }

  // Campaign money for the members of Congress, fetched once in the background as soon as
  // they are known (the same list again does nothing; see fec.svelte.ts).
  function startMoney(audit: Audit): null {
    const members = audit.politicians.map((p) => p.politician).filter(hasFec).map((p) => ({ bioguide: p.bioguide!, chamber: p.office, state: p.state }));
    queueMicrotask(() => fetchMoney(members));
    return null;
  }

  /** Where the person lives: districts only, the address itself is never kept. */
  export type HomeDistricts = { state: string; lower: string; upper: string; cd: string; ward?: string; point?: { lat: number; lon: number } };

  type Props = {
    jurisdictions: { code: string; name: string; have: boolean }[];
    /** The Data list has been read (or failed): `jurisdictions` says what is downloaded. */
    listed?: boolean;
    download: (code: string) => Promise<string>;
    progress: (code: string) => string | undefined;
    claude: boolean;
    onconnect: () => void;
    /** Open Settings > You, where the place and issues are chosen. */
    toSettings: () => void;
  };
  let { jurisdictions, listed = true, download, progress, claude, onconnect, toSettings }: Props = $props();

  /** A card's issue rows hand their tagging to Claude for the bills the card counts. */
  function improveFor(audit: Audit, office: string) {
    const where = billsPlace(office, audit.state, jurisdictions.find((j) => j.code === audit.state)?.name ?? audit.state.toUpperCase());
    return (slug: string) => improveIssue({ slug, ...where, claude });
  }
</script>

<ConnectBanner connected={claude} {onconnect} />

<!-- The setup's work and the dashboard; where you live and your issues are chosen in Settings > You. -->
<MyPoliticians {jurisdictions} {listed} {download} {progress} {claude} {toSettings}>
  {#snippet dashboard(audit: Audit, issues: string[], open: (b: BillRef) => void)}
    <!-- startRanking only queues work (in a microtask), so reading it here is safe; an unread
         {@const} would never run. -->
    {@const grades = (startRanking(audit, issues), startMoney(audit), grade(audit, issues, ranking.chambers, jurisdictions.find((j) => j.code === audit.state)?.name))}
    {@const sorted = [...audit.politicians].sort(byOffice)}
    {@const council = sorted.filter((p) => p.politician.office === "alderperson")}
    {#each [...new Set(Object.values(grades).map((g) => g.billsOnly).filter(Boolean))] as line (line)}
      <p class="bills-only" role="note">{line}</p>
    {/each}
    <h2 class="group">Your legislators</h2>
    <Credit kind="states" badge />
    <div class="scorecards">
      {#each sorted.filter((p) => p.politician.office !== "alderperson") as p (p.politician.id)}
        <Scorecard politician={p.politician} {grades} ranking={ranking.pending.includes(p.politician.office)} rankError={ranking.failed[p.politician.office] ?? ""} improve={improveFor(audit, p.politician.office)}>
          {#snippet money()}<Money politician={p.politician} />{/snippet}
        </Scorecard>
      {/each}
    </div>
    {#if council.length}
      <h2 class="group">Chicago City Council</h2>
      <Credit kind="chicago" badge />
      <div class="scorecards">
        {#each council as p (p.politician.id)}
          <Scorecard politician={p.politician} {grades} ranking={false} rankError="" />
        {/each}
      </div>
    {/if}
    <Executives executives={audit.executives} {issues} stateName={jurisdictions.find((j) => j.code === audit.state)?.name ?? audit.state.toUpperCase()} />
    <Recommended {audit} {issues} {open} />
    <ExecOrders {issues} />
    <ImproveTagging {issues} code={audit.state} stateName={jurisdictions.find((j) => j.code === audit.state)?.name ?? audit.state.toUpperCase()} {claude} />
  {/snippet}
</MyPoliticians>

<style>
  .group {
    margin: 8px 0 0;
    font-size: 20px;
  }
  .scorecards {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(380px, 1fr));
    gap: 16px;
    margin: 12px 0 24px;
  }
  .bills-only {
    margin: 0 0 12px;
    padding: 10px 14px;
    border-radius: 10px;
    border: 1px solid var(--gb-border);
    font-size: 14px;
  }
</style>
