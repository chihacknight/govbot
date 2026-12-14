<script lang="ts">
  // An installed dashboard's tab: the sandbox host runs it (src/dashboards/DashboardHost.svelte).
  // `reloads` and `checking` are what the tab menu changed.
  import type { Dashboard } from "./dashboards";
  import DashboardHost from "./dashboards/DashboardHost.svelte";
  import { MINE_KEY, readMine } from "./politicians/mine.ts";
  import { resolvedTheme, settingsFromMine } from "./dashboards/settings.ts";
  let { dash, reloads, checking, theme }: { dash: Dashboard; reloads: number; checking: boolean; theme: string } = $props();
  // Read once per tab open and on every Reload (the page keys this component on reloads).
  const settings = settingsFromMine(readMine(localStorage.getItem(MINE_KEY)));
  const query = matchMedia("(prefers-color-scheme: dark)");
  let dark = $state(query.matches);
  $effect(() => {
    const on = () => (dark = query.matches);
    query.addEventListener("change", on);
    return () => query.removeEventListener("change", on);
  });
</script>

<section aria-labelledby="dash-h">
  <h1 id="dash-h" tabindex="-1" class="sr">{dash.name} (dashboard)</h1>
  <DashboardHost id={dash.id} {settings} theme={resolvedTheme(theme, dark)} {checking} {reloads} />
</section>
