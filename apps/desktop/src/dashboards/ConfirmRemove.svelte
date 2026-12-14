<script lang="ts">
  // "Remove <name>?" before a dashboard's folder is deleted. Enter and Escape both keep it: focus
  // starts on "Keep it", and only a deliberate move to "Remove" (Tab or a click) deletes.
  import { onMount } from "svelte";
  let { name, answer }: { name: string; answer: (yes: boolean) => void } = $props();
  let dialog: HTMLDialogElement | null = $state(null);
  let keep: HTMLButtonElement | null = $state(null);
  onMount(() => {
    dialog?.showModal();
    keep?.focus();
  });
</script>

<dialog bind:this={dialog} aria-labelledby="rm-h" aria-describedby="rm-d" oncancel={(e) => { e.preventDefault(); answer(false); }}>
  <h2 id="rm-h">Remove {name} (dashboard)?</h2>
  <p id="rm-d">Its folder is deleted from this computer. The data it showed is not touched.</p>
  <div class="acts">
    <button type="button" class="primary" bind:this={keep} onclick={() => answer(false)}>Keep it</button>
    <button type="button" class="ghost" onclick={() => answer(true)}>Remove</button>
  </div>
</dialog>

<style>
  dialog {
    width: min(420px, calc(100vw - 32px));
    box-sizing: border-box;
    padding: 20px 22px;
    color: var(--gb-text);
    background: var(--app-pane, var(--gb-surface));
    border: 1px solid var(--gb-border);
    border-radius: 14px;
    box-shadow: var(--app-lift);
  }
  dialog::backdrop {
    background: rgb(0 0 0 / 0.35);
  }
  h2,
  p {
    overflow-wrap: anywhere;
  }
  h2 {
    margin: 0 0 8px;
    font-size: 20px;
  }
  p {
    margin: 0 0 16px;
  }
  .acts {
    display: flex;
    gap: 8px;
    justify-content: flex-end;
  }
</style>
