<script lang="ts">
  // An installed dashboard's tab. For now a placeholder that names it: the sandbox host that
  // runs the dashboard fills this in. `reloads` and `checking` are what the tab menu changed.
  import type { Dashboard } from "./dashboards";
  let { dash, reloads, checking }: { dash: Dashboard; reloads: number; checking: boolean } = $props();
</script>

<section aria-labelledby="dash-h">
  <h1 id="dash-h" tabindex="-1">{dash.name}</h1>
  {#if dash.description}<p class="lede">{dash.description}</p>{/if}
  <p class="note">This dashboard is installed{dash.version ? ` (version ${dash.version})` : ""}. Showing it here is coming next.</p>
  {#if checking}<p class="note" role="status">Check sources is on. It outlines each number and lists data that was never shown with a source. It arrives with the dashboard host.</p>{/if}
  {#if reloads > 0}<p class="sr" role="status">Reloaded {reloads} {reloads === 1 ? "time" : "times"}.</p>{/if}
</section>
