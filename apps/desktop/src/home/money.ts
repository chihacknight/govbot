// The Money row on a member of Congress's scorecard: campaign money this cycle from the FEC
// (the `donors` command, src-tauri/src/catalogs/donors.rs). Aggregates only: committees and employers,
// never a person. Plain totals and names, no tie to issues (pass 1: a name match reads as a
// claim of influence, and names mislead).

import type { Politician } from "../politicians/audit.ts";
import type { Evidence, SourceSection } from "./sources.ts";

export type Giver = { name: string; total: number; count: number; committee_id?: string; fec_url?: string | null; filings?: string[]; no_employer?: boolean };
export type Donors = {
  schema: 1;
  /** 2: givers from the FEC's sums by committee. Older saved copies (itemized PAC rows) lack it. */
  shape?: number;
  bioguide: string;
  fec_candidate_id: string;
  committee: { id: string; name: string | null; fec_url: string };
  cycle: number;
  /** Why this cycle: the current one, the member's last election, or the one before. */
  cycle_reason?: "current" | "last_election" | "previous";
  fetched_at: number;
  fetched: string;
  source: string;
  totals: { receipts: number | null; individuals: number | null; pacs: number | null; parties: number | null; candidate: number | null; coverage_start: string | null; coverage_end: string | null; last_report: string | null };
  top_pacs: Giver[];
  pacs_read: { rows: number; of: number | null };
  /** How many committees gave the largest sum (often the legal maximum). */
  pacs_at_top?: number;
  top_employers: Giver[];
  employers_read?: { rows: number; of: number | null };
  /** The cycle running when this was fetched, and what it holds so far. */
  current_cycle?: number;
  current_receipts?: number | null;
  links: { fec_candidate: string; fec_pacs: string; fec_employers: string; fec_individuals?: string; opensecrets: string | null };
  /** Set when this is an older saved copy because the FEC couldn't be reached: the reason. */
  stale?: string;
};

/** What `donors` answers when there is nothing to show (FEC limit used up, offline) and no
 *  saved copy: a plain sentence for the row, and the OpenSecrets page when known. */
export type Unavailable = { schema: 1; bioguide: string; unavailable: string; limited: boolean; retry_at?: number | null; error: string; links: { opensecrets: string | null } };

export const isUnavailable = (a: Donors | Unavailable): a is Unavailable => "unavailable" in a;

/** The member's OpenSecrets page, else an OpenSecrets search for their name. */
export function openSecretsUrl(a: Donors | Unavailable | null, name: string): string {
  return a?.links.opensecrets ?? `https://www.opensecrets.org/search?q=${encodeURIComponent(name)}`;
}

/** Only members of Congress have FEC campaign committees (state and city money is pass 2). */
export function hasFec(p: Politician): boolean {
  return (p.office === "us_house" || p.office === "us_senate") && /^[A-Z]\d{6}$/.test(p.bioguide ?? "");
}

/** Which employer names the list comes from: all of them, or the largest few. */
export function employersRead(r: { rows: number; of: number | null }): string {
  return r.of !== null && r.rows >= r.of ? `all ${r.of} employer names` : `the ${r.rows} largest of ${r.of ?? "?"} employer names`;
}

/** Said over the committee list when several gave the same largest sum: then none of them is
 *  "the top", and the five listed are a pick among equals. */
export function tieNote(d: Donors): string {
  const top = d.top_pacs[0];
  const tied = d.pacs_at_top ?? 0;
  if (!top || tied <= 1) return "";
  // Some gifts unread (the demo key reads one page): a committee's other gifts may be among them.
  const some = d.pacs_read.of !== null && d.pacs_read.rows < d.pacs_read.of ? "At least " : "";
  return `${some}${tied} committees gave ${dollars(top.total)} each, the most${tied > d.top_pacs.length ? `; ${d.top_pacs.length} are listed` : ""}.`;
}

const share = (part: number | null, whole: number | null) => (whole && part !== null ? Math.round((part / whole) * 100) : null);

/** The share of receipts from PACs, both figures from the FEC's financial summary. */
export const pacShare = (d: Donors) => share(d.totals.pacs, d.totals.receipts);
/** The share from individuals, likewise. */
export const individualShare = (d: Donors) => share(d.totals.individuals, d.totals.receipts);

export const cycleName = (c: number) => `${c - 1}-${c}`;

/** Said when the row shows another cycle than the current one, and why. */
export function cycleNote(d: Donors): string {
  if (!d.current_cycle || d.current_cycle === d.cycle) return "";
  if (d.cycle_reason === "last_election")
    return `${cycleName(d.current_cycle)} so far: ${dollars(d.current_receipts ?? 0)}. Showing ${cycleName(d.cycle)}, their last election.`;
  return `No filings yet for ${cycleName(d.current_cycle)}; showing ${cycleName(d.cycle)}.`;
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

/** The drawer's section ids, which each part of the row opens (`Sources.showAt`). */
export const SECTION = { raised: "money:raised", share: "money:share", pacs: "money:pacs", employers: "money:employers", individuals: "money:individuals" } as const;

const gifts = (n: number) => `${n} gift${n === 1 ? "" : "s"}`;

/** What the (sources) drawer lists for the Money row. */
export function moneySections(d: Donors): SourceSection[] {
  const t = d.totals;
  const cycle = cycleName(d.cycle);
  const live = `Live data from the FEC (${d.source}), fetched ${d.fetched}. Reports filed through ${t.last_report ?? "the latest report"}.`;
  const notes = [live, ...(cycleNote(d) ? [cycleNote(d)] : []), ...(d.stale ? [`Couldn't refresh: ${d.stale}`] : [])];
  const pacsRead = d.pacs_read.of !== null && d.pacs_read.rows < d.pacs_read.of ? ` Read the ${d.pacs_read.rows} largest of ${d.pacs_read.of} gifts.` : "";
  const emp = d.employers_read;
  const empRead = emp ? ` Read ${employersRead(emp)}.` : "";
  const individuals = d.links.fec_individuals ?? d.links.fec_employers;
  return [
    {
      id: SECTION.raised,
      heading: `Raised in ${cycle}`,
      value: dollars(t.receipts),
      formula: `Total receipts of the candidate's campaign committees (the FEC's financial summary; the principal one is ${d.committee.name ?? "unnamed"}, ${d.committee.id}), ${span(d)}: ${dollars(t.individuals)} from individuals, ${dollars(t.pacs)} from PACs, ${dollars(t.parties)} from party committees, ${dollars(t.candidate)} from the candidate.`,
      notes,
      evidence: [
        { text: `FEC candidate ${d.fec_candidate_id}: financial summary`, url: d.links.fec_candidate },
        { text: `Campaign committee ${d.committee.id}`, url: d.committee.fec_url },
      ],
    },
    {
      id: SECTION.share,
      heading: "Share from PACs and from individuals",
      value: pacShare(d) === null ? null : `${pacShare(d)}% PACs, ${individualShare(d) ?? "?"}% individuals`,
      formula: `${dollars(t.pacs)} from PACs ÷ ${dollars(t.receipts)}, and ${dollars(t.individuals)} from individuals ÷ ${dollars(t.receipts)}, all from the FEC's financial summary above (complete, not a sample).`,
      evidence: [{ text: `FEC candidate ${d.fec_candidate_id}: financial summary`, url: d.links.fec_candidate }],
    },
    {
      id: SECTION.pacs,
      heading: "Top PACs",
      value: dollars(t.pacs),
      formula: d.shape === 2
        ? `What each committee reported giving the principal committee in ${cycle} (the FEC's sums of their disbursements). An older saved copy: it can include joint fundraisers and conduits.`
        : `Gifts from PACs and other political committees to the principal committee in ${cycle} (FEC Form 3, line 11C: the line the ${dollars(t.pacs)} PAC total adds up), summed by committee. Transfers from joint fundraisers and conduits such as ActBlue are on other lines, so they aren't here.${pacsRead}`,
      notes: tieNote(d) ? [tieNote(d)] : undefined,
      evidence: d.top_pacs.slice(0, 5).map((g): Evidence => ({ text: `${g.name}: ${dollars(g.total)} in ${gifts(g.count)}`, url: g.filings?.[0] ?? g.fec_url ?? undefined })),
      empty: `No committee gave in ${cycle}.`,
    },
    {
      id: SECTION.employers,
      heading: "Top employers of individual donors",
      formula: `The FEC's sums, by the employer donors wrote down, of itemized gifts from individuals (over $200 in a cycle) to the principal committee in ${cycle}. Smaller gifts aren't itemized and have no employer.${empRead} Names that say nothing (blank, NULL, information requested) are left out; retired, self-employed and not employed are one line; one firm's spellings are added up.`,
      evidence: d.top_employers.slice(0, 5).map((g): Evidence => ({ text: `${g.name}: ${dollars(g.total)} from ${gifts(g.count)}`, url: d.links.fec_employers })),
      empty: `No employers reported in ${cycle}.`,
    },
    {
      id: SECTION.individuals,
      heading: "Individual donors",
      formula: "Govbot doesn't show donors' names: federal law limits using them. The FEC lists each itemized gift on its own site.",
      evidence: [{ text: `The FEC's list of individual gifts to ${d.committee.id}, ${cycle}`, url: individuals }],
    },
  ];
}
