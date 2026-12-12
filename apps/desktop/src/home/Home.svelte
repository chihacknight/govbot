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
<MyPoliticians {jurisdictions} {download} {progress} {claude} />

<Placeholder name="Scorecards" owner="explorer" props="Scorecard politician audited grades; Sources drawer" />
<Placeholder name="Recommended bill updates" owner="explorer" props="Recommended audit issues" />
<Placeholder name="Executive orders" owner="p2p" props="ExecOrders issues" />
