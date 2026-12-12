<script lang="ts">
  // A labeled stand-in for a Home section that another piece of work will fill in.
  type Props = { name: string; owner: string; props: string };
  let { name, owner, props }: Props = $props();
</script>

<section class="ph" aria-label="{name} (coming)">
  <h2>{name}</h2>
  <p>Coming soon. Built by {owner}; mounts here with: <code>{props}</code>.</p>
</section>

<style>
  .ph {
    margin: 1rem 0;
    padding: 0.8rem 1rem;
    border: 1px dashed var(--border, #9aa4ad);
    border-radius: 8px;
    opacity: 0.8;
  }
  h2 { margin: 0 0 0.2rem; font-size: 1.05rem; }
  p { margin: 0; font-size: 0.9rem; }
</style>
