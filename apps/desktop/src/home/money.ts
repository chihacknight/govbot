// The Money row on a member of Congress's scorecard: campaign money this cycle from the FEC
// (the `donors` command, src-tauri/src/donors.rs), and which givers are linked to the person's
// issues by name. Aggregates only: committees and employers, never a person.
//
// "Linked by name" means only that: a PAC or employer whose name holds an issue word (a
// realtors' PAC for Housing). It says nothing about votes, and the drawer lists every name
// counted with the word that matched.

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

/** Words in a giver's name that link it to an issue. A trailing `*` matches any ending.
 *  Matched as whole words, case ignored. Pass 1's own list, made for PAC and employer names
 *  (the bill keywords in actions/govbot/src/issues.rs are made for bill titles). */
export const DONOR_WORDS: Record<string, { words: string[]; not?: string[] }> = {
  housing: { words: ["realtor*", "home builder*", "homebuilder*", "apartment*", "housing", "mortgage*", "landlord*", "real estate", "rental"] },
  schools: { words: ["teacher*", "school*", "education association", "educator*"] },
  policing: { words: ["police", "sheriff*", "fraternal order of police", "law enforcement", "correctional", "corrections officer*", "prison*"] },
  climate: { words: ["solar", "wind energy", "renewable*", "clean energy", "climate", "sierra club", "conservation voters", "petroleum", "oil", "natural gas", "coal", "pipeline*", "nuclear", "electric power", "edison", "energy"] },
  taxes: { words: ["tax*", "accountant*", "cpa*"] },
  health: { words: ["hospital*", "health*", "medical", "physician*", "doctor*", "nurse*", "pharma*", "pharmaceutical*", "pharmacist*", "dental", "dentist*", "clinic*"] },
  transit: { words: ["transit", "railroad*", "railway*", "rail", "trucking", "truck*", "transportation", "airline*", "airport*", "union pacific", "bnsf"] },
  guns: { words: ["rifle", "firearm*", "gun*", "shooting sports", "nra"] },
  abortion: { words: ["planned parenthood", "right to life", "pro-life", "pro-choice", "reproductive", "susan b anthony"] },
  immigration: { words: ["immigra*"] },
  labor: { words: ["union", "workers", "laborers", "teamsters", "afl-cio", "carpenters", "electrical workers", "ibew", "seiu", "afscme", "building trades", "operating engineers", "pipefitters", "plumbers", "ironworkers", "steelworkers", "uaw", "machinists", "brotherhood"], not: ["credit union", "union pacific"] },
  voting: { words: ["voting", "voter*", "election*", "democracy"] },
};

const escape = (w: string) => w.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

/** The word in `name` that links it to `issue`, or null. Issues of one's own use their own
 *  words (the tag's parts, four letters or more). */
export function linkWord(name: string, issue: string): string | null {
  const rule = DONOR_WORDS[issue] ?? { words: issue.split("-").filter((w) => w.length >= 4) };
  const lower = ` ${name.toLowerCase().replace(/[^a-z0-9&'-]+/g, " ")} `;
  if ((rule.not ?? []).some((n) => lower.includes(` ${n} `))) return null;
  for (const w of rule.words) {
    const stem = w.endsWith("*");
    const re = new RegExp(`(^|[^a-z0-9])${escape(stem ? w.slice(0, -1) : w)}${stem ? "[a-z0-9]*" : ""}(?=$|[^a-z0-9])`);
    if (re.test(lower)) return w;
  }
  return null;
}

export type Linked = { issue: string; total: number; givers: { name: string; kind: "PAC" | "employer"; total: number; word: string; url: string | null }[] };

/** For each of the person's issues: the PACs and employers among the top givers whose name
 *  holds an issue word, and what they gave. Issues with none are left out. */
export function linkIssues(d: Donors, issues: string[]): Linked[] {
  const out: Linked[] = [];
  for (const issue of issues) {
    const givers: Linked["givers"] = [];
    for (const [kind, list, url] of [
      ["PAC", d.top_pacs, (g: Giver) => g.fec_url ?? null],
      ["employer", d.top_employers, () => d.links.fec_employers],
    ] as const) {
      for (const g of list) {
        const word = linkWord(g.name, issue);
        if (word) givers.push({ name: g.name, kind, total: g.total, word, url: url(g) });
      }
    }
    if (givers.length) out.push({ issue, total: givers.reduce((s, g) => s + g.total, 0), givers });
  }
  return out;
}

/** The PAC sentence on the row. When several gave the same largest sum, none of them is "the
 *  top PAC": say how many gave it instead of naming the first alphabetically. */
export function topPacLine(d: Donors): string {
  const top = d.top_pacs[0];
  if (!top) return "";
  const tied = d.pacs_at_top ?? d.top_pacs.filter((g) => g.total === top.total).length;
  if (tied <= 1) return `Top PAC: ${top.name} (${dollars(top.total)}).`;
  const some = d.pacs_read.of !== null && d.pacs_read.rows < d.pacs_read.of ? "At least " : "";
  return `${some}${tied} PACs gave the most, ${dollars(top.total)} each.`;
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
export function moneySections(d: Donors, issues: string[], label: (issue: string) => string): SourceSection[] {
  const t = d.totals;
  const live = `Live data from the FEC (${d.source}), fetched ${d.fetched}. Reports filed through ${t.last_report ?? "the latest report"}.`;
  const notes = [live, ...(d.stale ? [`Couldn't refresh: ${d.stale}`] : [])];
  const sections: SourceSection[] = [
    {
      heading: "Raised this cycle",
      value: dollars(t.receipts),
      formula: `Total receipts of ${d.committee.name ?? "the campaign committee"} (${d.committee.id}), ${span(d)}: ${dollars(t.individuals)} from individuals, ${dollars(t.pacs)} from PACs, ${dollars(t.parties)} from party committees, ${dollars(t.candidate)} from the candidate.`,
      notes,
      evidence: [
        { text: `FEC candidate ${d.fec_candidate_id}: financial summary`, url: d.links.fec_candidate },
        { text: `Campaign committee ${d.committee.id}`, url: d.committee.fec_url },
      ],
    },
    {
      heading: "Top PACs",
      value: dollars(t.pacs),
      formula: `Contributions from other political committees (FEC Form 3, line 11C), added up by committee. Read the ${d.pacs_read.rows} largest of ${d.pacs_read.of ?? "?"} receipts.`,
      evidence: d.top_pacs.map((g): Evidence => ({ text: `${g.name}: ${dollars(g.total)} in ${g.count} contribution${g.count === 1 ? "" : "s"}`, url: g.filings?.[0] ?? g.fec_url ?? undefined })),
      empty: "No PAC contributions reported this cycle.",
    },
    {
      heading: "Top employers of individual donors",
      formula: "The FEC's sums of itemized contributions by the employer donors wrote down. Retired, self-employed and not employed are left out; one firm's spellings are added up. No donor's name is shown.",
      evidence: d.top_employers.map((g): Evidence => ({ text: `${g.name}: ${dollars(g.total)} from ${g.count} contribution${g.count === 1 ? "" : "s"}`, url: d.links.fec_employers })),
      empty: "No employers reported this cycle.",
    },
  ];
  for (const l of linkIssues(d, issues)) {
    sections.push({
      heading: `Linked by name to ${label(l.issue)}`,
      value: dollars(l.total),
      formula: "Givers among the top PACs and employers above whose name holds a word for this issue. A link by name only: it says nothing about how anyone voted.",
      evidence: l.givers.map((g) => ({ text: `${g.name} (${g.kind}): ${dollars(g.total)}, matched "${g.word.replace("*", "")}"`, url: g.url ?? undefined })),
    });
  }
  return sections;
}
