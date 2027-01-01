// Is a typed address worth the Chicago data download? The ward map ships in that 100 MB file, so
// before it is here we guess from what we have, and say so plainly either way: the point (kept in
// memory only) against a box round Chicago, and the city the person typed, if they typed one.
// The box takes in some inner suburbs (Oak Park, Cicero, south Evanston); after the download a
// point with no ward there is told "This address isn't in a Chicago ward."

export const IN_CHICAGO = "You're in Chicago. We'll download the Chicago City Council data and find your ward in a moment.";
export const MAYBE_CHICAGO = "This address may be in Chicago. We'll download the Chicago City Council data and check your ward in a moment.";
export const NOT_CHICAGO = "This address isn't in Chicago, so there is no Chicago ward.";
export const NO_WARD = "This address isn't in a Chicago ward.";

const BOX = { south: 41.64, north: 42.03, west: -87.94, east: -87.52 };
export const inChicagoBox = (p: { lat: number; lon: number }) => p.lat >= BOX.south && p.lat <= BOX.north && p.lon >= BOX.west && p.lon <= BOX.east;

/** The city typed after the street ("1060 W Addison St, Chicago, IL 60613" gives "chicago"), lower
 *  case; "" when no city was typed (a street and a zip). */
export function typedCity(address: string): string {
  const parts = address.split(",").map((s) => s.trim()).filter(Boolean);
  const at = parts.findIndex((s, i) => i > 0 && /^(il|illinois)\b/i.test(s));
  if (at > 1) return parts[at - 1].toLowerCase();
  // "…, Evanston IL 60201": the state in the same part as the city.
  const last = parts.at(-1) ?? "";
  const m = /^(.*?)\s+(?:il|illinois)\b/i.exec(last);
  return parts.length > 1 && m && m[1] && !/^\d/.test(m[1]) ? m[1].toLowerCase() : "";
}

/** Towns beside Chicago that sit inside the box: typed, they are believed (no 100 MB download). */
const SUBURBS = new Set(["evanston", "oak park", "cicero", "skokie", "berwyn", "forest park", "river forest", "lincolnwood", "norridge", "harwood heights", "elmwood park", "stickney", "burbank", "bridgeview", "oak lawn", "evergreen park", "blue island", "calumet city", "harvey", "riverdale", "dolton", "lyons", "niles", "morton grove", "rosemont", "schiller park", "franklin park", "melrose park", "maywood", "bellwood"]);

/** What to do about the ward when the map isn't here: `download` (says the line to show), or
 *  no download (the line says why there is no Chicago ward). A typed "Chicago" downloads. Any
 *  other typed city inside the box that isn't a known neighbouring town (a neighbourhood such
 *  as "Hyde Park", a typo such as "Chciago") is asked politely and downloads too. */
export function wardPlan(address: string, point: { lat: number; lon: number }): { download: boolean; line: string } {
  const city = typedCity(address);
  if (city === "chicago") return { download: true, line: IN_CHICAGO };
  if (city && SUBURBS.has(city)) return { download: false, line: NOT_CHICAGO };
  return inChicagoBox(point) ? { download: true, line: MAYBE_CHICAGO } : { download: false, line: NOT_CHICAGO };
}
