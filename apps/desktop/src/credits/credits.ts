// One place for who did the hard data work, so every screen credits them the same way.
// Logos for the linked names live in Credit.svelte (keyed by url), so this file stays plain for tests.

export type CreditKind = "states" | "chicago" | "execOrders" | "money" | "portal" | "census";

export type Credit = {
  /** "Powered by" or a plain lead, shown before the links. */
  lead: string;
  /** Linked names, in order. */
  links: { text: string; url: string }[];
  /** Plain text after the links (the original government source). */
  tail: string;
  /** The short, visible form ("badge"): its lead, and the link text when it differs. */
  badge: { lead: string; text?: string };
};

export const CREDITS: Record<CreditKind, Credit> = {
  states: {
    lead: "Powered by",
    links: [{ text: "Open States", url: "https://openstates.org" }],
    tail: "state and congressional data, gathered from each legislature's own site and Congress.gov.",
    badge: { lead: "Powered by" },
  },
  chicago: {
    lead: "Powered by",
    links: [
      { text: "DataMade", url: "https://datamade.us" },
      { text: "Councilmatic", url: "https://chicago.councilmatic.org" },
    ],
    tail: "Chicago City Council data, from the City Clerk's eLMS.",
    badge: { lead: "Powered by" },
  },
  execOrders: {
    lead: "Executive orders from the",
    links: [{ text: "Federal Register", url: "https://www.federalregister.gov" }],
    tail: "",
    badge: { lead: "From the" },
  },
  money: {
    lead: "Campaign money: straight from the",
    links: [{ text: "FEC (fec.gov)", url: "https://www.fec.gov" }],
    tail: "",
    badge: { lead: "From", text: "FEC.gov" },
  },
  portal: {
    lead: "Chicago ward map from the",
    links: [{ text: "City of Chicago Data Portal", url: "https://data.cityofchicago.org" }],
    tail: "",
    badge: { lead: "Ward map from the" },
  },
  census: {
    lead: "State map shapes and the address lookup from the",
    links: [{ text: "U.S. Census Bureau", url: "https://www.census.gov" }],
    tail: "",
    badge: { lead: "From the" },
  },
};

/** The credit as plain text, for tests and aria labels. */
export function creditText(k: CreditKind): string {
  const c = CREDITS[k];
  const names = c.links.map((l) => l.text).join(" (") + ")".repeat(c.links.length - 1);
  return `${c.lead} ${names}${c.tail ? ": " + c.tail : ""}`;
}

/** The badge as plain text, e.g. "Powered by DataMade (Councilmatic)", "From FEC.gov". */
export function badgeText(k: CreditKind): string {
  const c = CREDITS[k];
  const names = c.links.map((l, i) => (i === 0 && c.badge.text ? c.badge.text : l.text));
  return `${c.badge.lead} ${names[0]}${names.length > 1 ? ` (${names.slice(1).join(", ")})` : ""}`;
}

/** Which credit a catalog gets, by its id: a state's legislation (and Congress) is Open States',
 *  and the other catalogs are each credited to who they come from. One place, so Settings and
 *  the Add confirmation never differ. */
export function creditKindOfCatalog(id: string): CreditKind | null {
  if (id.startsWith("legislation-")) return "states";
  return ({ "chi-council": "chicago", "federal-executive-orders": "execOrders", "fec-donors": "money" } as Record<string, CreditKind>)[id] ?? null;
}

/** Every credit a catalog gets: its data's gatherer first, then who else its files come from
 *  (the Chicago zip also carries the ward map, which is the City's Data Portal's). */
export function creditKindsOfCatalog(id: string): CreditKind[] {
  const k = creditKindOfCatalog(id);
  if (!k) return [];
  return id === "chi-council" ? [k, "portal"] : [k];
}

/** Who gathered it, as a phrase after "from": "Open States", "the Federal Register", "FEC.gov". */
export function creditSource(k: CreditKind): string {
  const c = CREDITS[k];
  return `${/ the$/.test(c.badge.lead) ? "the " : ""}${c.badge.text ?? c.links[0].text}`;
}
