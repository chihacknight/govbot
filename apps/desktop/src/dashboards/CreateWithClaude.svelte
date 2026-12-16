<script lang="ts">
  // The + panel's "Create your own": what to see, then Build with Claude Code (the app makes the
  // folder and opens claude in a terminal there) or Copy prompt for Claude Desktop (Claude uses
  // the govbot MCP dashboard tools). Mounted in the + panel (AddDashboard.svelte); logic and
  // words in create.ts.
  import { tick } from "svelte";
  import { invoke, isWeb } from "../transport.ts";
  import { builtLine, claudeDesktopPrompt, copiedLine, idFor, MAX_NAME, nameProblem } from "./create.ts";

  let { taken = [] }: { taken?: string[] } = $props();

  let name = $state("");
  let request = $state("");
  let busy = $state(false);
  let message = $state("");
  let fallback = $state("");

  const problem = $derived(nameProblem(name));
  const ready = $derived(name.trim() !== "" && request.trim() !== "" && !problem);
  const id = $derived(idFor(name, taken));

  async function buildWithClaudeCode() {
    busy = true;
    message = "";
    fallback = "";
    try {
      const folder = await invoke<string>("dashboard_build_with_claude_code", { id, name: name.trim(), request });
      message = builtLine(folder);
    } catch (e) {
      message = String(e);
    } finally {
      busy = false;
    }
  }

  async function copyPrompt() {
    const text = claudeDesktopPrompt({ name, request });
    let copied = true;
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      copied = false; // WebKitGTK can refuse the clipboard
    }
    fallback = copied ? "" : text;
    message = copiedLine(copied);
    if (!copied) {
      await tick();
      fallbackEl?.focus();
      fallbackEl?.select();
    }
  }

  let fallbackEl = $state<HTMLTextAreaElement | null>(null);
</script>

<div class="create">
  <h2 id="create-own-h">Create your own</h2>
  <p>Say what you want to see. Claude builds it from the data on this computer, with a source for every number.</p>
  <label for="create-own-name">Name</label>
  <input id="create-own-name" type="text" maxlength={MAX_NAME} placeholder="Housing votes" aria-describedby={problem ? "create-own-name-problem" : undefined} aria-invalid={problem ? "true" : undefined} bind:value={name} readonly={busy} />
  {#if problem}<p id="create-own-name-problem" class="hint" role="alert">{problem}</p>{/if}
  <label for="create-own-request">What do you want to see?</label>
  <textarea id="create-own-request" rows="4" aria-describedby="create-own-private" placeholder="How my state representative voted on housing bills this session." bind:value={request} readonly={busy}></textarea>
  <p id="create-own-private" class="hint">Your words are saved on this computer, in a hidden folder beside the dashboard, for Claude to read. Leave out anything private, like your address.</p>
  <div class="actions">
    <!-- Opens a terminal on the computer running Govbot: the window only, not the web view. -->
    {#if !isWeb}
    <button type="button" aria-disabled={busy || !ready} aria-describedby={!ready && !busy && !problem ? "create-own-why-off" : undefined} class="primary" onclick={() => { if (!busy && ready) void buildWithClaudeCode(); }}>Build with Claude Code</button>
    {/if}
    <button type="button" aria-disabled={busy || !ready} aria-describedby={!ready && !busy && !problem ? "create-own-why-off" : undefined} class="ghost" onclick={() => { if (!busy && ready) void copyPrompt(); }}>Copy prompt for Claude Desktop</button>
  </div>
  {#if !ready && !busy && !problem}<p id="create-own-why-off" class="hint">Give it a name and say what you want to see, then pick one.</p>{/if}
  <p class="message" role="status">{message}</p>
  {#if fallback}
    <label for="create-own-fallback" class="visually-hidden">Prompt for Claude Desktop</label>
    <textarea id="create-own-fallback" rows="8" readonly value={fallback} bind:this={fallbackEl}></textarea>
  {/if}
</div>

<style>
  .create h2 {
    margin: 0 0 4px;
    font-size: 20px;
  }
  .create p {
    margin: 0 0 8px;
    font-size: 14px;
    color: var(--gb-text-2);
  }
  label {
    display: block;
    margin: 8px 0 4px;
    font-size: 14px;
    font-weight: 600;
  }
  input,
  textarea {
    box-sizing: border-box;
    width: 100%;
    font: inherit;
    padding: 6px 10px;
    border: 1px solid var(--gb-border-strong);
    border-radius: var(--gb-radius, 8px);
    background: var(--gb-surface);
    color: var(--gb-text);
  }
  .actions {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
    margin-top: 10px;
  }
  .hint {
    margin-top: 10px;
  }
  .actions button[aria-disabled="true"] {
    opacity: 0.55;
    cursor: not-allowed;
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
