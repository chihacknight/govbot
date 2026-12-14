<script lang="ts">
  // The + tab: make a dashboard with Claude, or browse ready-made ones.
  import type { Problem } from "./dashboards";
  import CreateWithClaude from "./dashboards/CreateWithClaude.svelte";
  let { problems = [], taken = [] }: { problems?: Problem[]; taken?: string[] } = $props();
</script>

<section aria-labelledby="add-h">
  <h1 id="add-h" tabindex="-1">Add a dashboard</h1>

  <section aria-labelledby="create-own-h" class="part">
    <CreateWithClaude {taken} />
  </section>

  <section aria-labelledby="browse-h" class="part">
    <h2 id="browse-h">Browse</h2>
    <p class="small">Nothing to browse yet.</p>
  </section>

  {#if problems.length}
    <section aria-labelledby="problems-h" class="part">
      <h2 id="problems-h">Dashboards that can't be used</h2>
      <ul class="list">
        {#each problems as p (p.folder)}<li><b>{p.folder}</b>: {p.message}</li>{/each}
      </ul>
    </section>
  {/if}
</section>

<style>
  .part { margin-top: 24px; max-width: 640px; }
  .list { list-style: none; padding: 0; margin: 0; }
</style>
