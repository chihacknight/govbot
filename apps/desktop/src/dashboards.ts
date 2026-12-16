// The tab bar's dashboards: what the Rust `dashboards_list` command returns, and the screen
// names the shell uses for them (apps/desktop/DASHBOARDS.md has the contract).

export type Dashboard = { id: string; name: string; version: string; description: string; icon: string };
export type Problem = { folder: string; message: string };
export type Listing = { dashboards: Dashboard[]; problems: Problem[] };

/** The shell's own screens. An installed dashboard's screen is `dash:<id>`. */
export type Screen = "home" | "explorer" | "settings" | "add" | `dash:${string}`;

export const dashScreen = (id: string): Screen => `dash:${id}`;

/** The dashboard id a screen shows, or null for the built-in screens. */
export function dashIdOf(screen: string): string | null {
  return screen.startsWith("dash:") ? screen.slice(5) : null;
}

/** Where to be after the list changes: a tab that is gone sends you back to For You. */
export function screenAfterList(screen: Screen, dashboards: Dashboard[]): Screen {
  const id = dashIdOf(screen);
  return id !== null && !dashboards.some((d) => d.id === id) ? "home" : screen;
}

/** A listing from the host, with anything unexpected left out. */
export function readListing(raw: unknown): Listing {
  const r = (raw ?? {}) as Partial<Listing>;
  const dashboards = Array.isArray(r.dashboards)
    ? r.dashboards.filter((d) => d && typeof d.id === "string" && typeof d.name === "string")
    : [];
  const problems = Array.isArray(r.problems) ? r.problems.filter((p) => p && typeof p.folder === "string") : [];
  return { dashboards, problems };
}

/** Next tab for Left/Right (wrapping), Home or End in the header's tab row; null for other keys. */
export function tabMove(key: string, at: number, n: number): number | null {
  if (n <= 0) return null;
  if (key === "ArrowRight") return (at + 1) % n;
  if (key === "ArrowLeft") return at <= 0 ? n - 1 : at - 1;
  if (key === "Home") return 0;
  if (key === "End") return n - 1;
  return null;
}

/** Next index in a menu of `n` items for an arrow, Home or End key; null for any other key. */
export function menuMove(key: string, at: number, n: number): number | null {
  if (n <= 0) return null;
  if (key === "ArrowDown") return (at + 1) % n;
  if (key === "ArrowUp") return at <= 0 ? n - 1 : at - 1;
  if (key === "Home") return 0;
  if (key === "End") return n - 1;
  return null;
}
