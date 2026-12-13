// The (sources) for Home's first numbers, the coverage line ("N bills on your issues, out of M
// checked, X% of them scored"): how each is counted and the tag file each count came from
// (`govbot audit`'s `coverage.read`). Pure, so `npm test` covers it.

import type { Audit } from "../politicians/audit.ts";
import { issueLabel } from "./scorecard.ts";
import type { SourceSection } from "./sources.ts";

const n = (x: number) => x.toLocaleString("en-US");

/** "Illinois 104th", "Congress 119", "Chicago City Council 2023-2027". */
export function sessionName(session: string, nameOf: (code: string) => string): string {
  const [code, ...rest] = session.split("/");
  const place = code === "usa" ? "Congress" : code === "chi" ? "Chicago City Council" : nameOf(code);
  return `${place} ${rest.join("/")}`.trim();
}

export function coverageSections(c: Audit["coverage"], nameOf: (code: string) => string): SourceSection[] {
  const read = c.read ?? [];
  const sessions = [...new Set(read.map((r) => r.session))];
  const perSession = sessions.map((s) => read.find((r) => r.session === s)!);
  const notes = read.length ? [] : ["This audit was made by an older govbot that doesn't list its tag files; update the app and look again to see them."];
  if (c.unscored?.length) notes.push(`Not scored yet, so not counted: ${c.unscored.map((u) => `${issueLabel(u.tag)} in ${sessionName(u.session, nameOf)}`).join(", ")}.`);
  return [
    {
      id: "tagged",
      heading: "Bills on your issues",
      value: n(c.bills_tagged),
      formula: "Each bill that a tag file for one of your issues scores at or above that issue's threshold, counted once even when it is on several issues. These are the only bills the scorecards read.",
      evidence: read.map((r) => ({ text: `${sessionName(r.session, nameOf)}, ${issueLabel(r.tag)}: ${n(r.on_issue)} bills on the issue (tag file ${r.file})` })),
      notes,
      empty: "No tag file was read.",
    },
    {
      id: "checked",
      heading: "Bills checked",
      value: n(c.bills_scanned),
      formula: "Every bill folder in each downloaded session that has a tag file for at least one of your issues.",
      evidence: perSession.map((r) => ({ text: `${sessionName(r.session, nameOf)}: ${n(r.bills)} bills` })),
      empty: "No session was read.",
    },
    {
      id: "scored",
      heading: "Scored for your issues so far",
      value: c.tagged_fraction === null ? "Not known" : `${Math.round(c.tagged_fraction * 100)}%`,
      formula: "For each issue, the bills its tag files say were scored, out of the bills in those sessions. The issue with the lowest share decides, so one finished issue can't make the rest look done. Unknown while an issue has a session not scored yet.",
      evidence: read.map((r) => ({ text: `${sessionName(r.session, nameOf)}, ${issueLabel(r.tag)}: ${n(r.scored)} of ${n(r.bills)} scored (tag file ${r.file})` })),
      empty: "No tag file was read.",
    },
  ];
}
