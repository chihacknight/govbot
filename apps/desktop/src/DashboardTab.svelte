<script lang="ts">
  // An installed dashboard's tab: the sandbox host runs it (src/dashboards/DashboardHost.svelte).
  // `reloads` and `checking` are what the tab menu changed.
  import type { Dashboard } from "./dashboards";
  import DashboardHost from "./dashboards/DashboardHost.svelte";
  import { resolvedTheme, settingsFromMine } from "./dashboards/settings.ts";
  import { you } from "./settings/you.svelte.ts";
  let { dash, reloads, checking, theme }: { dash: Dashboard; reloads: number; checking: boolean; theme: string } = $props();
  // Settings > You, live: a saved change sends the dashboard a `settings` event (DashboardHost).
  // Compared as text, so a save that changes neither (a new "last viewed") sends nothing.
  const sent = $derived(JSON.stringify(settingsFromMine(you.mine)));
  const settings = $derived(JSON.parse(sent));
  const query = matchMedia("(prefers-color-scheme: dark)");
  let dark = $state(query.matches);
  $effect(() => {
    const on = () => (dark = query.matches);
    query.addEventListener("change", on);
    return () => query.removeEventListener("change", on);
  });
</script>

<section aria-labelledby="dash-h">
  <h1 id="dash-h" tabindex="-1" class="sr">{dash.name}</h1>
  <DashboardHost id={dash.id} {settings} theme={resolvedTheme(theme, dark)} {checking} {reloads} />
</section>
