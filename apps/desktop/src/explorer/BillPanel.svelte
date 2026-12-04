<script lang="ts">
  // The bill panel: one bill in full, opened from a row of the Explorer's table.
  // Placeholder for piece 4 (built by cli-desktop): keep these props and `onclose`.
  import type { BillRef } from "./explorer";

  type Props = { bill: BillRef; onclose: () => void };
  let { bill, onclose }: Props = $props();
</script>

<aside class="panel" aria-label={`Bill ${bill.id}`}>
  <p>{bill.id} ({bill.session})</p>
  <button class="ghost sm" onclick={onclose}>Close</button>
</aside>

<style>
  .panel {
    position: fixed;
    top: 0;
    right: 0;
    bottom: 0;
    width: min(480px, 100%);
    z-index: 5;
    padding: 20px;
    background: var(--app-pane);
    box-shadow: var(--app-lift-hover);
  }
</style>
