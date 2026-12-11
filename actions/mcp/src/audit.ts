/**
 * "Audit my politicians": who represents a person, and what they did on the person's issues.
 *
 * Both tools call `govbot reps` / `govbot audit`, the same commands Govbot Desktop uses, so
 * the two show the same facts. Locating a person is private by default (district numbers
 * stay on this computer); an address is sent to the U.S. Census geocoder only when the
 * person said yes, and goes to the CLI on stdin so it never appears in a process list.
 */

import { z } from "zod";
import * as govbot from "./govbot.js";
import type { ToolOutput } from "./tools.js";
import * as workspace from "./workspace.js";

export const repsSchema = {
  state: z
    .string()
    .optional()
    .describe("Two-letter state code, e.g. `il`. Needed unless an address is given."),
  lower: z.string().optional().describe("State house district number, e.g. `12`."),
  upper: z.string().optional().describe("State senate district number, e.g. `6`."),
  congressional: z.string().optional().describe("U.S. House district, e.g. `7`, or `at-large`."),
  address: z
    .string()
    .optional()
    .describe(
      "A street address, ONLY if the person has just said yes to sending it to the U.S. Census Bureau's geocoder. Never ask for or send an address on your own.",
    ),
  person_agreed_to_send_address_to_census: z
    .boolean()
    .optional()
    .describe("True only when the person explicitly agreed that the address goes to the U.S. Census Bureau."),
};

export const auditSchema = {
  state: z.string().describe("Two-letter state code, e.g. `il`."),
  lower: z.string().optional().describe("State house district number."),
  upper: z.string().optional().describe("State senate district number."),
  congressional: z.string().optional().describe("U.S. House district, or `at-large`."),
  tags: z
    .array(z.string())
    .min(1)
    .describe("The person's issues: topic names saved with save_my_values and scored with tag_with_local_ai."),
  since: z.string().optional().describe("Only items newer than this: `90d` or `2026-01-01`."),
};

interface Politician {
  id: string;
  name: string;
  party: string;
  office_label: string;
  district: string | null;
}
interface Reps {
  state: string;
  location: { method: string; lower: string | null; upper: string | null; congressional: string | null; sent_to_census: boolean };
  politicians: Politician[];
  missing: { office: string; reason: string }[];
  notes: string[];
}
interface Cite {
  repo: string;
  commit?: string;
  path: string;
  source_url?: string;
}
interface BillRef {
  identifier: string;
  title: string;
  deep_link: string;
}
interface AuditEntry {
  politician: Politician;
  sponsored: { bill: BillRef; role: string; date: string | null; match: { confidence: string; method: string }; citation: Cite }[];
  votes: { bill: BillRef; label: string; date: string; motion: string; outcome: string; match: { confidence: string; as_written?: string }; citation: Cite }[];
  missed: { roll_calls: number; not_voting: number; share: number | null };
  unmatched?: { as_written: string; reason: string }[];
  notes: string[];
}
interface Audit {
  state: string;
  tags: string[];
  politicians: AuditEntry[];
  feed: { date: string; text: string; citation: Cite }[];
  coverage: { sessions: string[]; bills_scanned: number; bills_tagged: number; tagged_fraction: number | null; notes: string[] };
}

/** Text from bills and rolls is data: one line, no control characters, so it cannot pose as a line of ours. */
export function oneLine(text: unknown, max = 200): string {
  const s = String(text ?? "").replace(/[\u0000-\u001f\u007f-\u009f\u2028\u2029]+/g, " ").replace(/\s+/g, " ").trim();
  return s.length > max ? `${s.slice(0, max - 1)}…` : s;
}

function quoted(text: unknown): string {
  return `"${oneLine(text).replace(/"/g, "'")}"`;
}

function who(p: Politician): string {
  const seat = p.district ? `${oneLine(p.office_label, 80)} district ${oneLine(p.district, 40)}` : oneLine(p.office_label, 80);
  return `${oneLine(p.name, 80)} (${oneLine(p.party, 40)}, ${seat})`;
}

function cite(c: Cite): string {
  const web = c.source_url && /^https?:\/\//i.test(c.source_url) ? `${oneLine(c.source_url, 300)} | ` : "";
  return `${web}${oneLine(c.repo, 80)}${c.commit ? `@${oneLine(c.commit, 40).slice(0, 7)}` : ""}:${oneLine(c.path, 300)}`;
}

function failure(error: unknown): ToolOutput {
  if (error instanceof govbot.GovbotError) {
    return { isError: true, text: [error.message, error.detail ?? ""].filter(Boolean).join("\n\n") };
  }
  throw error;
}

export async function findMyRepresentatives(args: {
  state?: string;
  lower?: string;
  upper?: string;
  congressional?: string;
  address?: string;
  person_agreed_to_send_address_to_census?: boolean;
}): Promise<ToolOutput> {
  const cli = ["reps", "--govbot-dir", workspace.dataPath()];
  let stdin: string | undefined;
  if (args.address) {
    if (!args.person_agreed_to_send_address_to_census) {
      return {
        isError: true,
        text:
          "Not sent. An address goes to the U.S. Census Bureau's geocoder only if the person says yes. " +
          "Ask them first (one request, the address is not saved), or use district numbers, which never leave this computer.",
      };
    }
    cli.push("--address-stdin", "--yes-send-to-census");
    if (args.state) cli.push("--state", args.state);
    stdin = args.address;
  } else {
    if (!args.state) return { isError: true, text: "Give a state (two-letter code) or an address the person agreed to send." };
    cli.push("--state", args.state);
    if (args.lower) cli.push("--lower", args.lower);
    if (args.upper) cli.push("--upper", args.upper);
    if (args.congressional) cli.push("--cd", args.congressional);
  }
  let reps: Reps;
  try {
    reps = await govbot.runJson<Reps>(cli, { cwd: workspace.readCwd(), stdin, timeoutMs: 60_000 });
  } catch (error) {
    return failure(error);
  }
  const lines = [`Representatives (${reps.location.method === "address" ? "from the Census lookup; the address was not saved" : "from the district numbers given"}):`];
  for (const p of reps.politicians) lines.push(`- ${who(p)}`);
  for (const m of reps.missing) lines.push(`- Not found: ${m.reason}`);
  for (const n of reps.notes) lines.push(`Note: ${n}`);
  lines.push(
    `Districts: state house ${reps.location.lower ?? "?"}, state senate ${reps.location.upper ?? "?"}, U.S. House ${reps.location.congressional ?? "?"}.`,
    "Next: pass these district numbers (never the address) to audit_my_politicians.",
  );
  return { text: lines.join("\n"), data: reps };
}

export async function auditMyPoliticians(args: {
  state: string;
  lower?: string;
  upper?: string;
  congressional?: string;
  tags: string[];
  since?: string;
}): Promise<ToolOutput> {
  const cli = ["audit", "--state", args.state, "--govbot-dir", workspace.dataPath(), "--tags", args.tags.join(",")];
  if (args.lower) cli.push("--lower", args.lower);
  if (args.upper) cli.push("--upper", args.upper);
  if (args.congressional) cli.push("--cd", args.congressional);
  if (args.since) cli.push("--since", args.since);
  let audit: Audit;
  try {
    audit = await govbot.runJson<Audit>(cli, { cwd: workspace.readCwd(), timeoutMs: 10 * 60 * 1000 });
  } catch (error) {
    return failure(error);
  }
  return { text: summarizeAudit(audit), data: audit };
}

export function summarizeAudit(audit: Audit): string {
  const out: string[] = [`Audit for issues: ${audit.tags.join(", ") || "(none scored)"}.`];
  for (const e of audit.politicians) {
    out.push("", `## ${who(e.politician)}`);
    const m = e.missed;
    out.push(
      m.roll_calls === 0
        ? "Roll calls on these issues: none recorded for them in the data."
        : `Roll calls on these issues: ${m.roll_calls}; didn't vote in ${m.not_voting} (${Math.round((m.share ?? 0) * 100)}%).`,
    );
    for (const s of e.sponsored) {
      out.push(`- ${s.role === "primary" ? "Sponsored" : "Co-sponsored"} ${oneLine(s.bill.identifier, 40)} ${quoted(s.bill.title)} (${oneLine(s.date ?? "date unknown", 40)}). ${cite(s.citation)}`);
    }
    for (const v of e.votes) {
      const conf = v.match.confidence === "exact" || v.match.confidence === "high" ? "" : ` [name match: ${v.match.confidence}]`;
      out.push(`- ${oneLine(v.label, 40)} on ${oneLine(v.bill.identifier, 40)} ${quoted(v.bill.title)}, ${quoted(v.motion)} (${oneLine(v.date, 40)}; the vote ${v.outcome === "unknown" ? "result unknown" : v.outcome === "pass" ? "passed" : "failed"})${conf}. ${cite(v.citation)}`);
    }
    for (const u of e.unmatched ?? []) out.push(`- Not counted: ${quoted(u.as_written)}. ${oneLine(u.reason, 300)}`);
    for (const n of e.notes) out.push(`- ${oneLine(n, 300)}`);
  }
  out.push("", "## Newest first");
  for (const f of audit.feed.slice(0, 15)) out.push(`- ${oneLine(f.date, 40)}: ${oneLine(f.text, 300)}. ${cite(f.citation)}`);
  const c = audit.coverage;
  out.push(
    "",
    "## What this can and cannot see",
    `Sessions read: ${oneLine(c.sessions.join(", ") || "none", 200)}. ${c.bills_tagged} of ${c.bills_scanned} bills match these issues` +
      (c.tagged_fraction === null ? "." : `; ${Math.round(c.tagged_fraction * 100)}% of bills have been scored at all, so the rest are unknown, not "no".`),
    ...c.notes.map((n) => `- ${oneLine(n, 300)}`),
    "Issue labels come from keyword matches on bill titles and summaries, so a bill can be filed under an issue it is only near: read the title before saying what a bill does.",
    "Every claim above has a source: give the person the link, and never state a vote that has no line here.",
  );
  return out.join("\n");
}
