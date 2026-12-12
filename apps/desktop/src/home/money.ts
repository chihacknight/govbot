// The Money row on a member of Congress's scorecard: campaign money this cycle from the FEC
// (the `donors` command, src-tauri/src/donors.rs). Aggregates only: committees and employers,
// never a person. Plain totals and names, no tie to issues (pass 1: a name match reads as a
// claim of influence, and names mislead).

import type { Politician } from "../politicians/audit.ts";
import type { Evidence, SourceSection } from "./sources.ts";

export type Giver = { name: string; total: number; count: number; committee_id?: string; fec_url?: string | null; filings?: string[] };
export type Donors = {
  schema: 1;
  bioguide: string;
  fec_candidate_id: string;
  committee: { id: string; name: string | null; fec_url: string };
  cycle: number;
  fetched_at: number;
  fetched: string;
  source: string;
  totals: { receipts: number | null; individuals: number | null; pacs: number | null; parties: number | null; candidate: number | null; coverage_start: string | null; coverage_end: string | null; last_report: string | null };
  top_pacs: Giver[];
  pacs_read: { rows: number; of: number | null };
  /** How many PACs gave the largest sum (often the legal maximum). Older saved files lack it. */
  pacs_at_top?: number;
  /** The cycle running when this was fetched; `cycle` is the last one with reports when they differ. */
  current_cycle?: number;
  top_employers: Giver[];
  links: { fec_candidate: string; fec_pacs: string; fec_employers: string; opensecrets: string | null };
  /** Set when this is an older saved copy because the FEC couldn't be reached: the reason. */
  stale?: string;
};

/** What `donors` answers when there is nothing to show (FEC limit used up, offline) and no
 *  saved copy: a plain sentence for the row, and the OpenSecrets page when known. */
export type Unavailable = { schema: 1; bioguide: string; unavailable: string; limited: boolean; error: string; links: { opensecrets: string | null } };

export const isUnavailable = (a: Donors | Unavailable): a is Unavailable => "unavailable" in a;

/** The member's OpenSecrets page, else an OpenSecrets search for their name. */
export function openSecretsUrl(a: Donors | Unavailable | null, name: string): string {
  return a?.links.opensecrets ?? `https://www.opensecrets.org/search?q=${encodeURIComponent(name)}`;
}

/** Only members of Congress have FEC campaign committees (state and city money is pass 2). */
export function hasFec(p: Politician): boolean {
  return (p.office === "us_house" || p.office === "us_senate") && /^[A-Z]\d{6}$/.test(p.bioguide ?? "");
}

/** The PAC sentence on the row. When several gave the same largest sum, none of them is "the
 *  top PAC": say how many gave it instead of naming the first alphabetically. */
export function topPacLine(d: Donors): string {
  const top = d.top_pacs[0];
  if (!top) return "";
  const tied = d.pacs_at_top ?? d.top_pacs.filter((g) => g.total === top.total).length;
  const partial = d.pacs_read.of !== null && d.pacs_read.rows < d.pacs_read.of;
  const of = partial ? ` (of the ${d.pacs_read.rows} largest PAC receipts)` : "";
  if (tied <= 1) return `Top PAC: ${top.name}, ${dollars(top.total)}${of}.`;
  return `${partial ? "At least " : ""}${tied} PACs gave the most, ${dollars(top.total)} each${of}.`;
}

/** The share of receipts from PACs, both figures from the FEC's financial summary. */
export function pacShare(d: Donors): number | null {
  const { receipts, pacs } = d.totals;
  return receipts && pacs !== null ? Math.round((pacs / receipts) * 100) : null;
}

const cycleName = (c: number) => `${c - 1}-${c}`;

/** Said when a new cycle has no reports yet and the row shows the last one. */
export function cycleNote(d: Donors): string {
  return d.current_cycle && d.current_cycle !== d.cycle ? `No filings yet for ${cycleName(d.current_cycle)}; showing ${cycleName(d.cycle)}.` : "";
}

/** "$3.9M", "$366.6K", "$950". */
export function dollars(n: number | null | undefined): string {
  if (n === null || n === undefined || !Number.isFinite(n)) return "not reported";
  const a = Math.abs(n);
  if (a >= 1e6) return `$${(n / 1e6).toFixed(1)}M`;
  if (a >= 1e3) return `$${(n / 1e3).toFixed(1)}K`;
  return `$${Math.round(n)}`;
}

const span = (d: Donors) =>
  d.totals.coverage_start && d.totals.coverage_end ? `${d.totals.coverage_start} to ${d.totals.coverage_end}` : `the ${d.cycle - 1}-${d.cycle} cycle`;

/** What the (sources) drawer lists for the Money row. */
export function moneySections(d: Donors): SourceSection[] {
  const t = d.totals;
  const live = `Live data from the FEC (${d.source}), fetched ${d.fetched}. Reports filed through ${t.last_report ?? "the latest report"}.`;
  const notes = [live, ...(cycleNote(d) ? [cycleNote(d)] : []), ...(d.stale ? [`Couldn't refresh: ${d.stale}`] : [])];
  const share = pacShare(d);
  const sections: SourceSection[] = [
    {
      heading: "Raised this cycle",
      value: dollars(t.receipts),
      formula: `Total receipts of the candidate's campaign committees (the FEC's financial summary; the principal one is ${d.committee.name ?? "unnamed"}, ${d.committee.id}), ${span(d)}: ${dollars(t.individuals)} from individuals, ${dollars(t.pacs)} from PACs, ${dollars(t.parties)} from party committees, ${dollars(t.candidate)} from the candidate.`,
      notes,
      evidence: [
        { text: `FEC candidate ${d.fec_candidate_id}: financial summary`, url: d.links.fec_candidate },
        { text: `Campaign committee ${d.committee.id}`, url: d.committee.fec_url },
      ],
    },
    {
      heading: "Share from PACs",
      value: share === null ? null : `${share}%`,
      formula: `${dollars(t.pacs)} from PACs ÷ ${dollars(t.receipts)} total receipts, both from the FEC's financial summary above (complete, not a sample).`,
      evidence: [{ text: `FEC candidate ${d.fec_candidate_id}: financial summary`, url: d.links.fec_candidate }],
    },
    {
      heading: "Top PACs",
      value: dollars(t.pacs),
      formula: `Contributions from other political committees (FEC Form 3, line 11C) to the principal committee, added up by committee. Read the ${d.pacs_read.rows} largest of ${d.pacs_read.of ?? "?"} receipts${d.pacs_read.of !== null && d.pacs_read.rows < d.pacs_read.of ? ", so these totals are a lower bound" : ""}.`,
      evidence: d.top_pacs.map((g): Evidence => ({ text: `${g.name}: ${dollars(g.total)} in ${g.count} contribution${g.count === 1 ? "" : "s"}`, url: g.filings?.[0] ?? g.fec_url ?? undefined })),
      empty: "No PAC contributions reported this cycle.",
    },
    {
      heading: "Top employers of individual donors",
      formula: "The FEC's sums of itemized contributions to the principal committee by the employer donors wrote down. Retired, self-employed and not employed are left out; one firm's spellings are added up. No donor's name is shown.",
      evidence: d.top_employers.map((g): Evidence => ({ text: `${g.name}: ${dollars(g.total)} from ${g.count} contribution${g.count === 1 ? "" : "s"}`, url: d.links.fec_employers })),
      empty: "No employers reported this cycle.",
    },
  ];
  return sections;
}
