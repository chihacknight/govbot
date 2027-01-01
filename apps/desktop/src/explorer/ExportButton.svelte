<script lang="ts">
  // "Export CSV": saves the rows it is given, in the order given, to a file the person
  // picks. The window builds the text (csv.ts); the export_csv command opens the save dialog
  // itself and writes only where the person chose, so the window never names a path.
  import { invoke, isWeb } from "../transport.ts";
  import { thousands, type Row } from "./explorer.ts";
  import { toCsv, fileName } from "./csv.ts";

  /** `rows` is a function so a long list is only built when the button is used. */
  type Props = { rows: () => Row[]; count: number; name: string[] };
  let { rows, count, name }: Props = $props();

  let busy = $state(false);
  let ok = $state("");
  let failed = $state("");

  // New results: the old "Saved N bills" no longer describes them.
  $effect(() => {
    count;
    name.join("\u0000");
    ok = "";
    failed = "";
  });

  async function exportCsv() {
    ok = "";
    failed = "";
    busy = true;
    try {
      if (isWeb) {
        // The web view: the browser saves the file itself (export_csv's dialog is the window's).
        const a = document.createElement("a");
        a.href = URL.createObjectURL(new Blob([toCsv(rows())], { type: "text/csv" }));
        a.download = fileName(name);
        a.click();
        setTimeout(() => URL.revokeObjectURL(a.href), 10_000);
        ok = `Saved ${thousands(count)} ${count === 1 ? "bill" : "bills"} to your downloads.`;
        return;
      }
      const path = await invoke<string | null>("export_csv", { name: fileName(name), contents: toCsv(rows()) });
      if (path) ok = `Saved ${thousands(count)} ${count === 1 ? "bill" : "bills"} to ${path}.`; // null: cancelled
    } catch (e) {
      failed = String(e);
    } finally {
      busy = false;
    }
  }
</script>

<button class="ghost sm" onclick={exportCsv} disabled={busy || count === 0}>
  {busy ? "Saving…" : "Export CSV"}
</button>
<!-- Both always mounted, so a screen reader announces the text when it is filled in. -->
<span class="msg" role="status">{ok}</span>
<span class="msg error" role="alert">{failed}</span>

<style>
  .msg {
    font-size: 12.5px;
    margin-left: 8px;
  }
  .error {
    color: var(--gb-red);
  }
</style>
