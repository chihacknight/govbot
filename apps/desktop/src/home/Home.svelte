<script lang="ts">
  // Home: "Audit your politicians". The shell other pieces mount into, top to bottom:
  // the Connect banner, where you live, your issues, your politicians' scorecards, the executive
  // branch (no grades: what the records show they did), recommended
  // bill updates, executive orders and how your issues are found. Until the address input
  // (Where) exists, the existing My Politicians flow stands in for the first sections and hands
  // its audit and issues to the dashboard below.
  import Credit from "../credits/Credit.svelte";
  import DashboardHost from "../dashboards/DashboardHost.svelte"; // DASHTEST (Windows probe only)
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
    download: (code: string) => Promise<string>;
    progress: (code: string) => string | undefined;
    claude: boolean;
    onconnect: () => void;
  };
  let { jurisdictions, download, progress, claude, onconnect }: Props = $props();

  /** A card's issue rows hand their tagging to Claude for the bills the card counts. */
  function improveFor(audit: Audit, office: string) {
    const where = billsPlace(office, audit.state, jurisdictions.find((j) => j.code === audit.state)?.name ?? audit.state.toUpperCase());
    return (slug: string) => improveIssue({ slug, ...where, claude });
  }
</script>

<DashboardHost id="security-test" manifest={{ id: "security-test", name: "Sandbox check", entry: "index.html", catalogs: [{ id: "legislation-il", required: true }], listens: ["issues"] }} settings={{ issues: [{ slug: "housing", label: "Housing" }] }} theme="light" catalogs={async () => [{ id: "legislation-il", installed: true, modified: "2026-12-01", fetched_at: null, types: ["bills"] }]} query={async () => ({ total: 3, catalog: { id: "legislation-il", modified: "2026-12-01", fetched_at: null }, rows: [1, 2, 3].map((n) => ({ identifier: `HB${n}`, title: `Housing bill ${n}`, _source: { repo: "il-104th", commit: "abc1234", path: `country:us/state:il/sessions/104th/bills/HB${n}/metadata.json`, source_url: `https://ilga.gov/HB${n}` } })) })} /><!-- DASHTEST -->
<ConnectBanner connected={claude} {onconnect} />

<!-- Stands in for "Where do you live?", the issue chips and the dashboard until they are built here. -->
<MyPoliticians {jurisdictions} {download} {progress} {claude}>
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
