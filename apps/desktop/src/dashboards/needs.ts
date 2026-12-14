// "Needs: ...": the required catalogs a dashboard is missing on this computer (the
// `dashboard_needs` command, src-tauri/src/catalogs.rs), and "Request a catalog". Plain logic,
// tested by tests/needs.test.mjs; Needs.svelte draws it.

/** One missing catalog. `install` is what the Install button adds, or null when the person
 *  has to choose (Explore before any state is downloaded or chosen). */
export type Need = { id: string; title: string; install: string | null };

/** The heading: "Needs: Illinois legislation and U.S. Congress legislation". */
export function needsLine(needs: Need[]): string {
  const t = needs.map((n) => n.title);
  const list = t.length <= 1 ? t.join("") : `${t.slice(0, -1).join(", ")} and ${t[t.length - 1]}`;
  return `Needs: ${list}`;
}

/** The job key a catalog's install runs under (src-tauri jobs), to show it is on its way. */
export function installKey(id: string): (key: string) => boolean {
  if (id === "chi-council") return (k) => k === "download:chi:current";
  if (id.startsWith("legislation-")) {
    const code = id.slice("legislation-".length);
    return (k) => k.startsWith(`download:${code}:`);
  }
  if (id === "federal-executive-orders") return (k) => k === "exec_orders";
  if (id === "fec-donors") return (k) => k.startsWith("fec:");
  return (k) => k === `catalog:${id}`;
}

export const ISSUES_URL = "https://github.com/chihacknight/govbot/issues/new";

/** A new GitHub issue asking for a catalog, filled in with questions and which app and tab it
 *  came from. Nothing about the person: no place, no issues, no folder. */
export function requestCatalogUrl(from: { tab: string; version: string | null }): string {
  const body = [
    "**What data would you like to see?** (for example: votes of the Evanston City Council)",
    "",
    "",
    "**Where does it come from?** (a link to the source, if you know one)",
    "",
    "",
    "**What would you use it for?**",
    "",
    "",
    "---",
    `Asked from Govbot Desktop${from.version ? ` ${from.version}` : ""}, ${from.tab}.`,
  ].join("\n");
  const q = new URLSearchParams({ template: "catalog-request.md", title: "Catalog request: ", body });
  return `${ISSUES_URL}?${q}`;
}
