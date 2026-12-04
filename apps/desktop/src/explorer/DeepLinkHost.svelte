<script lang="ts">
  // Opens a bill from a `govbot://bill/...` link, from the first launch or from a link
  // clicked while the app is already running. If the bill's state isn't on this computer it
  // asks before downloading anything: a link must never start a large download by itself.
  import { invoke } from "@tauri-apps/api/core";
  import { getCurrent, onOpenUrl } from "@tauri-apps/plugin-deep-link";
  import { onMount, tick } from "svelte";
  import BillPanel from "./BillPanel.svelte";
  import { parseBillLink } from "./deepLink.ts";
  import type { BillRef } from "./explorer.ts";

  type Part = { part: "current" | "archive"; cloned: boolean };
  type Jurisdiction = { code: string; name: string; parts: Part[] };
  // `refresh` lets the page re-read its library after a download made here.
  type Props = { refresh?: () => void };
  let { refresh }: Props = $props();

  let open = $state<BillRef | null>(null);
  let offer = $state<{ bill: BillRef; name: string } | null>(null);
  let working = $state(false);
  let notice = $state("");
  let downloadButton = $state<HTMLButtonElement>();
  let dialog = $state<HTMLElement>();

  async function handle(urls: string[] | null | undefined) {
    const url = urls?.find((u) => u.toLowerCase().startsWith("govbot://"));
    if (!url) return;
    notice = "";
    const bill = parseBillLink(url);
    if (!bill) {
      notice = "That link isn't a Govbot bill link, so nothing was opened.";
      return;
    }
    try {
      const library = await invoke<Jurisdiction[]>("library");
      const j = library.find((x) => x.code === bill.state);
      if (!j) {
        notice = `Govbot has no data for "${bill.state}", so that link can't be opened.`;
        return;
      }
      if (j.parts.some((p) => p.cloned)) {
        offer = null;
        open = bill;
      } else {
        open = null;
        offer = { bill, name: j.name };
        await tick();
        downloadButton?.focus();
      }
    } catch (e) {
      notice = `Couldn't open that link: ${String(e)}`;
    }
  }

  async function download() {
    if (!offer || working) return;
    const { bill, name } = offer;
    working = true;
    notice = "";
    try {
      await invoke("download", { code: bill.state, part: "current" });
      refresh?.();
      offer = null;
      open = bill;
    } catch (e) {
      notice = `${name} didn't download: ${String(e).split("\n").slice(-3).join(" ")}`;
    } finally {
      working = false;
    }
  }

  function dismiss() {
    if (!working) offer = null;
  }

  // Escape closes; Tab stays between the two buttons.
  function onkeydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      dismiss();
    } else if (e.key === "Tab" && dialog) {
      const items = [...dialog.querySelectorAll<HTMLElement>("button:not([disabled])")];
      if (!items.length) return;
      const first = items[0];
      const last = items[items.length - 1];
      if (e.shiftKey && document.activeElement === first) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && document.activeElement === last) {
        e.preventDefault();
        first.focus();
      }
    }
  }

  onMount(() => {
    // Not running inside Tauri (a plain browser during development): nothing to listen to.
    if (!("__TAURI_INTERNALS__" in window)) return;
    getCurrent().then(handle).catch(() => {});
    let stop: (() => void) | undefined;
    onOpenUrl(handle)
      .then((f) => (stop = f))
      .catch(() => {});
    return () => stop?.();
  });
</script>

{#if notice}
  <div class="notice" role="alert">
    <span>{notice}</span>
    <button class="ghost sm" onclick={() => (notice = "")}>Dismiss</button>
  </div>
{/if}

{#if offer}
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
  <div class="scrim" onclick={dismiss}></div>
  <div
    class="offer"
    role="dialog"
    tabindex="-1"
    aria-modal="true"
    aria-labelledby="offer-title"
    bind:this={dialog}
    {onkeydown}
  >
    <h2 id="offer-title">Download {offer.name} to open this bill?</h2>
    <p>
      The link is for {offer.bill.bill} ({offer.name}), and {offer.name} isn't on this computer yet. Govbot
      can download its current session, which can take a few minutes for a large state.
    </p>
    <div class="buttons">
      <button class="primary" bind:this={downloadButton} onclick={download} disabled={working}>
        {working ? "Downloading…" : `Download ${offer.name}`}
      </button>
      <button class="ghost" onclick={dismiss} disabled={working}>Not now</button>
    </div>
    <span class="sr" role="status">{working ? `Downloading ${offer.name}` : ""}</span>
  </div>
{/if}

{#if open}
  <!-- Keyed: a second link while a bill is open must load the new bill, not keep the old one. -->
  {#key `${open.state}/${open.session}/${open.bill}`}
    <BillPanel bill={open} onclose={() => (open = null)} />
  {/key}
{/if}

<style>
  .scrim {
    position: fixed;
    inset: 0;
    z-index: 6;
    background: color-mix(in srgb, #000 28%, transparent);
  }
  .offer {
    position: fixed;
    z-index: 7;
    top: 50%;
    left: 50%;
    transform: translate(-50%, -50%);
    width: min(440px, calc(100% - 32px));
    padding: 20px 22px;
    background: var(--app-pane);
    color: var(--gb-text);
    box-shadow: var(--app-lift-hover);
    border-radius: 10px;
  }
  h2 {
    margin: 0 0 8px;
    font-size: 18px;
    line-height: 1.25;
  }
  p {
    margin: 0 0 14px;
  }
  .buttons {
    display: flex;
    gap: 10px;
    flex-wrap: wrap;
  }
  .notice {
    position: fixed;
    z-index: 8;
    left: 50%;
    bottom: 20px;
    transform: translateX(-50%);
    display: flex;
    align-items: center;
    gap: 12px;
    max-width: min(560px, calc(100% - 32px));
    padding: 10px 14px;
    background: var(--app-pane);
    color: var(--gb-red);
    box-shadow: var(--app-lift-hover);
    border-radius: 8px;
  }
  .sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip: rect(0 0 0 0);
  }
</style>
