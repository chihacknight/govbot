<script lang="ts">
  // An installed dashboard's tab. For now a placeholder that names it: the sandbox host that
  // runs the dashboard fills this in. `checking` is the tab menu's Check sources toggle.
  import type { Dashboard } from "./dashboards";
  let { dash, checking }: { dash: Dashboard; checking: boolean } = $props();
</script>

<section aria-labelledby="dash-h">
  <h1 id="dash-h" tabindex="-1">{dash.name}</h1>
  {#if dash.description}<p class="lede">{dash.description}</p>{/if}
  <p class="note">This dashboard is installed{dash.version ? ` (version ${dash.version})` : ""}. Showing it here is coming next.</p>
  {#if checking}<p class="note">Check sources is marked on. When the dashboard host arrives it will outline each number and list data that was never shown with a source.</p>{/if}
</section>
