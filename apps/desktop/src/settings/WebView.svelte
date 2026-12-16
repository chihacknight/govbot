<script lang="ts">
  // Settings: Web view. Off by default. On, the app serves this same window to a browser at the
  // address shown (src-tauri/src/web.rs): this computer only, unless the app was started with a
  // network address (--host / GOVBOT_WEB_HOST). Turning it off closes the address. The switch is
  // remembered across restarts. In the browser itself this section only says so:
  // the switch belongs to whoever runs Govbot (window or headless).
  import { onMount } from "svelte";
  import { invoke, isWeb } from "../transport.ts";

  type WebStatus = { on: boolean; url: string | null; listening: string | null; on_network: boolean; error: string | null };

  let status = $state<WebStatus | null>(null);
  let busy = $state(false);
  let message = $state("");

  onMount(() => {
    if (isWeb) return;
    invoke<WebStatus>("web_view_status")
      .then((s) => (status = s))
      .catch((e) => (message = String(e)));
  });

  async function toggle() {
    if (!status) return;
    busy = true;
    message = "";
    try {
      status = await invoke<WebStatus>("web_view_set", { on: !status.on });
    } catch (e) {
      message = String(e);
    } finally {
      busy = false;
    }
  }

  async function copy() {
    if (!status?.url) return;
    try {
      await navigator.clipboard.writeText(status.url);
      message = "Copied.";
    } catch {
      message = "Couldn't copy: select the address and copy it.";
    }
  }
</script>

<div class="web-view">
  <h2 id="web-view-h">Web view</h2>
  {#if isWeb}
    <p>You're using Govbot in a browser. Whoever runs Govbot on its computer controls this: from Settings in the Govbot window, or by stopping the server if it runs without a window.</p>
  {:else}
    <p>Open Govbot in a web browser, with the same data and settings.</p>
    <div class="row">
      <label class="switch">
        <input type="checkbox" role="switch" checked={status?.on ?? false} disabled={busy || !status} onchange={toggle} />
        <span>{status?.on ? "On" : "Off"}</span>
      </label>
    </div>
    {#if status?.on && status.url}
      <div class="row">
        <label for="web-view-url" class="visually-hidden">Web view address</label>
        <input id="web-view-url" class="url" readonly value={status.url} onfocus={(e) => (e.currentTarget as HTMLInputElement).select()} />
        <button type="button" onclick={copy}>Copy</button>
      </div>
      {#if status.on_network}
        <p>Anyone on your network can open this while it's on.</p>
      {/if}
    {/if}
    {#if status?.error}<p class="warn" role="alert">{status.error}</p>{/if}
    {#if message}<p class="message" role="status">{message}</p>{/if}
  {/if}
</div>

<style>
  .web-view h2 {
    margin: 0 0 4px;
    font-size: 20px;
  }
  .web-view p {
    margin: 0 0 8px;
    font-size: 14px;
    color: var(--gb-text-2);
  }
  .row {
    display: flex;
    gap: 8px;
    align-items: center;
    flex-wrap: wrap;
    margin-bottom: 8px;
  }
  .switch {
    display: inline-flex;
    gap: 8px;
    align-items: center;
    font-size: 14px;
  }
  .url {
    flex: 1;
    min-width: 260px;
    font: 13px ui-monospace, monospace;
    padding: 6px 10px;
    border: 1px solid var(--gb-border-strong);
    border-radius: var(--gb-radius, 8px);
    background: var(--gb-surface);
    color: var(--gb-text);
  }
  .warn {
    color: var(--gb-red);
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
