// One place for who did the hard data work, so every screen credits them the same way.
// Open States and DataMade have no published logo terms, so the credit is text only.

export type CreditKind = "states" | "chicago" | "execOrders" | "money";

export type Credit = {
  /** "Powered by" or a plain lead, shown before the links. */
  lead: string;
  /** Linked names, in order. */
  links: { text: string; url: string }[];
  /** Plain text after the links (the original government source). */
  tail: string;
};

export const CREDITS: Record<CreditKind, Credit> = {
  states: {
    lead: "Powered by",
    links: [{ text: "Open States", url: "https://openstates.org" }],
    tail: "state and congressional data, gathered from each legislature's own site and Congress.gov.",
  },
  chicago: {
    lead: "Powered by",
    links: [
      { text: "DataMade", url: "https://datamade.us" },
      { text: "Councilmatic", url: "https://chicago.councilmatic.org" },
    ],
    tail: "Chicago City Council data, from the City Clerk's records.",
  },
  execOrders: {
    lead: "Executive orders from the",
    links: [{ text: "Federal Register", url: "https://www.federalregister.gov" }],
    tail: "",
  },
  money: {
    lead: "Campaign money: straight from the",
    links: [{ text: "FEC (fec.gov)", url: "https://www.fec.gov" }],
    tail: "",
  },
};

/** The credit as plain text, for tests and aria labels. */
export function creditText(k: CreditKind): string {
  const c = CREDITS[k];
  const names = c.links.map((l) => l.text).join(" (") + ")".repeat(c.links.length - 1);
  return `${c.lead} ${names}${c.tail ? " " + c.tail : ""}`;
}
