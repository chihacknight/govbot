<script lang="ts">
  // The + tab: make a dashboard with Claude, or browse ready-made ones. UI only for now.
  let idea = $state("");
  let said = $state("");
</script>

<section aria-labelledby="add-h">
  <h1 id="add-h" tabindex="-1">Add a dashboard</h1>

  <section aria-labelledby="create-h" class="part">
    <h2 id="create-h">Create your own</h2>
    <p class="small">Say what you want to see. Claude builds it from the data on this computer, with a source for every number.</p>
    <form onsubmit={(e) => { e.preventDefault(); if (idea.trim()) said = "Creating dashboards is coming soon."; }}>
      <label for="idea">What should it show?</label>
      <textarea id="idea" rows="3" bind:value={idea} placeholder="For example: how my state rep voted on housing bills"></textarea>
      <button class="primary" type="submit" disabled={!idea.trim()}>Create</button>
    </form>
    <p role="status" class={said ? "note" : "sr"}>{said}</p>
  </section>

  <section aria-labelledby="browse-h" class="part">
    <h2 id="browse-h">Browse</h2>
    <ul class="list" aria-label="Dashboards you can add"></ul>
    <p class="small">Nothing to browse yet.</p>
  </section>
</section>

<style>
  .part { margin-top: 24px; max-width: 640px; }
  form { display: flex; flex-direction: column; gap: 8px; align-items: flex-start; }
  label { font-weight: 600; }
  textarea {
    width: 100%; font: inherit; color: var(--gb-text); background: var(--app-pane);
    border: 1px solid var(--gb-border); border-radius: 10px; padding: 10px 12px; resize: vertical;
  }
  .list { list-style: none; padding: 0; margin: 0; }
</style>
