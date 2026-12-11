<script lang="ts" generics="J extends { code: string; name: string; parts: PartInfo[] }">
  // Opens a bill from a `govbot://bill/...` link, from the first launch or from a link
  // clicked while the app is already running. If the part of the state that holds the bill
  // isn't on this computer it asks before downloading anything: a link must never start a
  // large download by itself, so the dialog opens with focus on the dialog, not on Download.
  // The download itself is the page's own (`download`), so it shows progress on Home and
  // the Download buttons there know it is running.
  import { invoke } from "@tauri-apps/api/core";
  import { getCurrent, onOpenUrl } from "@tauri-apps/plugin-deep-link";
  import { onMount, tick } from "svelte";
  import BillPanel from "./BillPanel.svelte";
  import { parseBillLink, planLink, type PartInfo } from "./deepLink.ts";
  import type { BillRef } from "./explorer.ts";

  // The page's own jurisdiction type (J) comes back to it unchanged.
  type Part = J["parts"][number];
  type Props = {
    /** The page's library list (null until it has loaded). */
    items: J[] | null;
    /** Download one part through the page; returns "" or what went wrong. */
    download: (j: J, p: Part) => Promise<string>;
    /** Is anything of this jurisdiction being downloaded or deleted right now? */
    busy: (code: string) => boolean;
    /** True while a bill panel or the offer is on screen: the page behind it goes inert. */
    active?: boolean;
  };
  let { items, download, busy, active = $bindable(false) }: Props = $props();

  let open = $state<BillRef | null>(null);
  let offer = $state<{ bill: BillRef; j: J; part: Part; guess: boolean } | null>(null);
  let working = $state(false);
  let failed = $state("");
  let notice = $state("");
  let dialog = $state<HTMLElement>();
  // What had focus when a link arrived, so closing puts it back there.
  let returnTo: HTMLElement | null = null;
  let seq = 0;
  let queued: string[] | null = null;

  $effect(() => {
    active = open !== null || offer !== null;
  });

  async function restoreFocus() {
    await tick();
    if (!open && !offer) {
      returnTo?.focus();
      returnTo = null;
    }
  }

  // With the verb that agrees with it: "earlier sessions aren't", "current session isn't".
  const partName = (p: Part) => (p.part === "archive" ? "earlier sessions aren't" : "current session isn't");

  async function handle(urls: string[] | null | undefined) {
    const url = urls?.find((u) => u.toLowerCase().startsWith("govbot://"));
    if (!url) return;
    if (working) {
      // A download from an earlier link is running: this link waits for it, the newest wins.
      queued = [url];
      notice = "A download is running. This link opens when it finishes.";
      return;
    }
    const mine = ++seq;
    queued = null; // a link being handled now replaces any that was waiting
    notice = "";
    const bill = parseBillLink(url);
    if (!bill) {
      notice = "That link isn't a Govbot bill link, so nothing was opened.";
      return;
    }
    try {
      const library = items ?? (await invoke<J[]>("library"));
      if (mine !== seq) return; // a newer link arrived while this one was looking
      const j = library.find((x) => x.code === bill.state);
      if (!j) {
        notice = `Govbot has no data for "${bill.state}", so that link can't be opened.`;
        return;
      }
      if (busy(j.code)) {
        notice = `${j.name} is being downloaded or deleted. Open the link again when that has finished.`;
        return;
      }
      const plan = planLink(j.parts, bill.session);
      // Where focus goes back to on close: what had it when the first link showed something,
      // kept while a queued link takes over from the dialog.
      const remember = () => {
        if (returnTo === null && !open && !offer) returnTo = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      };
      failed = "";
      if (plan.open) {
        remember();
        offer = null;
        open = bill;
      } else if (plan.part) {
        remember();
        open = null;
        offer = { bill, j, part: plan.part, guess: plan.guess };
        await tick();
        dialog?.focus(); // not the Download button: an Enter meant for something else must not confirm it
      } else {
        notice = `${j.name} has nothing to download for that link.`;
      }
    } catch (e) {
      notice = `Couldn't open that link: ${String(e)}`;
    }
  }

  async function confirm() {
    if (!offer || working) return;
    const mine = offer;
    working = true;
    failed = "";
    const error = await download(mine.j, mine.part);
    working = false;
    if (error) {
      failed = error.split("\n").slice(-3).join(" ");
      // The waiting link was meant for after this download: drop it, and say so.
      notice = queued ? "The download failed, so the link that was waiting wasn't opened." : "";
      queued = null;
      // The button that had focus was disabled while it ran, which drops focus: put it on the dialog.
      await tick();
      dialog?.focus();
      return;
    }
    if (offer !== mine) return; // closed or replaced while it ran
    offer = null;
    if (queued) {
      const next = queued;
      queued = null;
      notice = "";
      await handle(next);
      await restoreFocus(); // a link that ends in a notice leaves nothing open
    } else {
      open = mine.bill;
    }
  }

  function dismiss() {
    if (working) return;
    offer = null;
    failed = "";
    if (queued) {
      const next = queued;
      queued = null;
      notice = "";
      handle(next).then(restoreFocus);
    } else {
      restoreFocus();
    }
  }

  function closePanel() {
    open = null;
    restoreFocus();
  }

  // Escape closes the dialog; Tab stays between the dialog's controls.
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
      const at = document.activeElement;
      if (e.shiftKey && (at === first || at === dialog)) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && at === last) {
        e.preventDefault();
        first.focus();
      }
    }
  }

  // Escape also clears the notice at the bottom when no dialog or panel has the keyboard.
  function onwindowkeydown(e: KeyboardEvent) {
    if (e.key === "Escape" && notice && !offer && !open) notice = "";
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

<svelte:window onkeydown={onwindowkeydown} />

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
    aria-describedby="offer-body"
    bind:this={dialog}
    {onkeydown}
  >
    <h2 id="offer-title">Download {offer.j.name} to open this bill?</h2>
    <p id="offer-body">
      A link asked for a bill from {offer.j.name}. Its {partName(offer.part)} on this computer yet, and
      Govbot can download {offer.part.part === "archive" ? "them" : "it"}, which can take a few minutes for a large
      state.{offer.guess ? " If the bill isn't there, it may be in another part of the state's data." : ""} Nothing is
      downloaded unless you choose to.
    </p>
    {#if failed}
      <p class="error" role="alert">{offer.j.name} didn't download: {failed}</p>
    {/if}
    <div class="buttons">
      <button class="primary" onclick={confirm} disabled={working}>
        {working ? "Downloading…" : `Download ${offer.j.name}`}
      </button>
      <button class="ghost" onclick={dismiss} disabled={working}>Not now</button>
    </div>
    <span class="sr" role="status">{working ? `Downloading ${offer.j.name}` : ""}</span>
  </div>
{/if}

{#if open}
  <!-- Keyed: a second link while a bill is open must load the new bill, not keep the old one. -->
  {#key `${open.state}/${open.session}/${open.bill}`}
    <BillPanel bill={open} onclose={closePanel} />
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
    max-height: calc(100% - 32px);
    overflow-y: auto;
    padding: 20px 22px;
    background: var(--app-pane);
    color: var(--gb-text);
    box-shadow: var(--app-lift-hover);
    border-radius: 10px;
  }
  .offer:focus-visible {
    outline: 2px solid var(--gb-primary);
    outline-offset: 2px;
  }
  h2 {
    margin: 0 0 8px;
    font-size: 18px;
    line-height: 1.25;
  }
  p {
    margin: 0 0 14px;
  }
  .error {
    color: var(--gb-red);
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
</style>
