<script lang="ts">
  // "Export CSV": saves the rows it is given, in the order given, to a file the person
  // picks. The window builds the text (csv.ts); the write_csv command only writes it.
  import { invoke } from "@tauri-apps/api/core";
  import { save } from "@tauri-apps/plugin-dialog";
  import { thousands, type Row } from "./explorer.ts";
  import { toCsv, fileName } from "./csv.ts";

  /** `rows` is a function so a long list is only built when the button is used. */
  type Props = { rows: () => Row[]; count: number; name: string[]; disabled?: boolean };
  let { rows, count, name, disabled = false }: Props = $props();

  let busy = $state(false);
  let message = $state<{ kind: "ok" | "error"; text: string } | null>(null);

  async function exportCsv() {
    message = null;
    busy = true;
    try {
      const path = await save({
        title: "Export bills as CSV",
        defaultPath: fileName(name),
        filters: [{ name: "CSV", extensions: ["csv"] }],
      });
      if (!path) return; // cancelled
      await invoke("write_csv", { path, contents: toCsv(rows()) });
      message = { kind: "ok", text: `Saved ${thousands(count)} ${count === 1 ? "bill" : "bills"} to ${path}.` };
    } catch (e) {
      message = { kind: "error", text: String(e) };
    } finally {
      busy = false;
    }
  }
</script>

<button class="ghost sm" onclick={exportCsv} disabled={disabled || busy || count === 0}>
  {busy ? "Saving…" : "Export CSV"}
</button>
<!-- Always mounted, so a screen reader announces the text when it changes. -->
<span class={message?.kind === "error" ? "msg error" : "msg"} role={message?.kind === "error" ? "alert" : "status"}>
  {message?.text ?? ""}
</span>

<style>
  .msg {
    font-size: 12.5px;
    margin-left: 8px;
  }
  .error {
    color: var(--gb-red);
  }
</style>
