<script lang="ts">
  // Settings: a key of one's own for the FEC's API, for the Money rows on Home. Without one the
  // app uses the FEC's shared demo key: as few as 10 calls before a wait of hours (3 or 4 per member of Congress). The key is
  // saved by the app (~/.govbot/fec-key), never shown back here and never put in a URL or log.
  import { invoke } from "@tauri-apps/api/core";
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { onMount } from "svelte";
  import { fecKey, fetchMoneyAgain, readFecKey } from "./fec.svelte.ts";

  const SIGNUP = "https://api.data.gov/signup/";

  const saved = $derived(fecKey.saved === true);
  let typed = $state("");
  let busy = $state(false);
  let message = $state("");

  onMount(() => void readFecKey());

  async function set(key: string) {
    busy = true;
    message = "";
    try {
      await invoke("fec_key_set", { key });
      fecKey.saved = key.trim() !== "";
      if (fecKey.saved) fetchMoneyAgain();
      typed = "";
      message = fecKey.saved ? "Saved. Money rows now use your key." : "Removed. Money rows use the FEC's demo key.";
    } catch (e) {
      message = String(e);
    } finally {
      busy = false;
    }
  }
</script>

<div class="fec-key">
  <h2 id="fec-key-h">FEC data key</h2>
  <p>
    {saved ? "Your own key is saved." : "Using the FEC's shared demo key, shared by everyone on your internet connection: sometimes only 10 requests, then a wait of hours. Each member of Congress takes 3 or 4."}
    A free key from <button class="link" type="button" onclick={() => void openUrl(SIGNUP)}>api.data.gov ↗</button> allows 1,000 an hour.
  </p>
  <form
    onsubmit={(e) => {
      e.preventDefault();
      if (typed.trim()) void set(typed);
    }}
  >
    <label for="fec-key-input" class="visually-hidden">api.data.gov key</label>
    <input id="fec-key-input" type="password" autocomplete="off" spellcheck="false" placeholder={saved ? "Replace with a new key" : "Paste your key"} bind:value={typed} disabled={busy} />
    <button type="submit" disabled={busy || !typed.trim()}>Save</button>
    {#if saved}<button type="button" disabled={busy} onclick={() => void set("")}>Remove</button>{/if}
  </form>
  {#if message}<p class="message" role="status">{message}</p>{/if}
</div>

<style>
  .fec-key h2 {
    margin: 0 0 4px;
    font-size: 20px;
  }
  .fec-key p {
    margin: 0 0 8px;
    font-size: 14px;
    color: var(--gb-text-2);
  }
  form {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
  }
  input {
    flex: 1;
    min-width: 220px;
    font: inherit;
    padding: 6px 10px;
    border: 1px solid var(--gb-border-strong);
    border-radius: var(--gb-radius, 8px);
    background: var(--gb-surface);
    color: var(--gb-text);
  }
  .link {
    background: none;
    border: 0;
    padding: 0;
    font: inherit;
    color: var(--gb-link);
    cursor: pointer;
    text-decoration: underline;
  }
  .visually-hidden {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
    white-space: nowrap;
  }
</style>
