<script lang="ts">
  // A "(sources)" button for Explore's numbers (map and list counts, the Bills total, the Topics
  // counts): the same drawer Home uses. What it lists comes from the catalog the Explorer already
  // read (kept in catalogStore), so it asks nothing new once a tab has loaded.
  import { untrack } from "svelte";
  import Sources from "../home/Sources.svelte";
  import type { SourceSection } from "../home/sources.ts";
  import { loadRows, metaFor } from "./catalogStore.ts";
  import type { Place } from "./explorer.ts";
  import { countSections, topicSections } from "./sourcing.ts";
  import { issueLabel } from "../politicians/mine.ts";

  let { places, folder, what, title }: { places: Place[]; folder: string; what: "counts" | "topics"; title: string } = $props();
  let sections = $state.raw<SourceSection[]>([]);
  let call = 0;

  $effect(() => {
    const list = places.map((p) => ({ ...p }));
    const dir = folder;
    untrack(() => void load(list, dir));
  });

  async function load(list: Place[], dir: string) {
    const mine = ++call;
    await loadRows(dir, list).catch(() => null);
    if (mine !== call) return;
    const meta = (code: string) => {
      const p = list.find((x) => x.code === code);
      return p ? metaFor(dir, p) : undefined;
    };
    sections = what === "counts" ? countSections(list, meta) : topicSections(list, meta, (t) => (issueLabel(t) !== t ? issueLabel(t) : t.charAt(0).toUpperCase() + t.slice(1).replace(/-/g, " ")));
  }
</script>

{#if sections.length}
  <Sources {title} {sections} credit={[...(places.some((p) => p.code !== "chi") ? ["states" as const] : []), ...(places.some((p) => p.code === "chi") ? ["chicago" as const] : [])]} />
{/if}
