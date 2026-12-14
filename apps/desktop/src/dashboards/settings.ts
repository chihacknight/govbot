// What the bridge's `settings` carries, from what For You saved on this computer (`Mine`): the
// state and its districts as OCD ids, and the chosen issues by slug and label. Never the address
// (it isn't saved) and never the words a person typed to define an issue of their own.

import { issueLabel, type Mine } from "../politicians/mine.ts";
import type { Settings, Theme } from "./bridge.ts";

export function settingsFromMine(m: Mine | null): Settings {
  if (!m?.state) return {};
  const st = m.state.toLowerCase();
  const base = `ocd-division/country:us/state:${st}`;
  const districts: { ocd: string; kind: string; name: string }[] = [];
  if (m.lower) districts.push({ ocd: `${base}/sldl:${m.lower}`, kind: "sldl", name: `State House district ${m.lower}` });
  if (m.upper) districts.push({ ocd: `${base}/sldu:${m.upper}`, kind: "sldu", name: `State Senate district ${m.upper}` });
  if (m.cd) districts.push({ ocd: `${base}/cd:${m.cd}`, kind: "cd", name: `U.S. House district ${m.cd}` });
  if (m.ward && st === "il") districts.push({ ocd: `${base}/place:chicago/ward:${m.ward}`, kind: "ward", name: `Chicago ward ${m.ward}` });
  return {
    location: { state: st, districts },
    issues: (m.issues ?? []).map((slug) => ({ slug, label: issueLabel(slug) })),
  };
}

/** The app's theme setting as a dashboard sees it: "system" becomes what the OS shows. */
export function resolvedTheme(setting: string, prefersDark: boolean): Theme {
  if (setting === "light" || setting === "dark") return setting;
  return prefersDark ? "dark" : "light";
}
