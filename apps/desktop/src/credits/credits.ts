// One place for who did the hard data work, so every screen credits them the same way.
// Logos for the linked names live in Credit.svelte (keyed by url), so this file stays plain for tests.

export type CreditKind = "states" | "chicago" | "execOrders" | "money";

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
