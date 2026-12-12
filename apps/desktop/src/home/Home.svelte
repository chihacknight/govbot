<script lang="ts">
  // Home: "Audit your politicians". The shell other pieces mount into, top to bottom:
  // the Connect banner, where you live, your issues, your politicians' scorecards, recommended
  // bill updates and executive orders. A piece that isn't built yet shows a labeled
  // placeholder (below); whoever builds it replaces its <Placeholder> with the component and
  // keeps the props named in the label. Until the address input (Where) and the scorecards
  // exist, the existing My Politicians flow stands in for the first four sections.
  import ConnectBanner from "./ConnectBanner.svelte";
  import Placeholder from "./Placeholder.svelte";
  import MyPoliticians from "../politicians/MyPoliticians.svelte";
  import { byOffice, type Audit } from "../politicians/audit.ts";
  import type { BillRef } from "../explorer/explorer.ts";
  import Scorecard from "./Scorecard.svelte";
  import Recommended from "./Recommended.svelte";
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
</script>

<ConnectBanner connected={claude} {onconnect} />

<!-- Stands in for "Where do you live?", the issue chips and the dashboard until they are built here. -->
<MyPoliticians {jurisdictions} {download} {progress} {claude}>
  {#snippet dashboard(audit: Audit, issues: string[], open: (b: BillRef) => void)}
    <!-- startRanking only queues work (in a microtask), so reading it here is safe; an unread
         {@const} would never run. -->
    {@const grades = (startRanking(audit, issues), grade(audit, issues, ranking.chambers))}
    <div class="scorecards">
      {#each [...audit.politicians].sort(byOffice) as p (p.politician.id)}
        <Scorecard politician={p.politician} {grades} ranking={ranking.pending.includes(p.politician.office)} rankError={ranking.failed[p.politician.office] ?? ""} />
      {/each}
    </div>
    <Recommended {audit} {issues} {open} />
  {/snippet}
</MyPoliticians>
<Placeholder name="Executive orders" owner="p2p" props="ExecOrders issues" />

<style>
  .scorecards {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(380px, 1fr));
    gap: 16px;
    margin: 12px 0 24px;
  }
</style>
