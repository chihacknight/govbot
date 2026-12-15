// What the Explorer's "(sources)" drawers list: where each count came from. Built from what the
// catalog already says about a place (its data repositories at their commits, and how many bills
// were checked for each topic), shown in the same drawer Home uses. Kept free of Svelte so
// `npm test` can run it.
import { repoUrl, type SourceSection } from "../home/sources.ts";
import type { CatalogJurisdiction, Place } from "./explorer.ts";

const n = (x: number) => x.toLocaleString("en-US");
const credit = "The bills come from Open States, which gathers them from each legislature's own site and Congress.gov.";
const chiCredit = "The bills come from DataMade's Councilmatic, which gathers Chicago City Council data from the City Clerk's eLMS.";
/** Chicago's data is not an Open States repository, and its repository has no page to link to. */
const isChi = (code: string) => code === "chi";

/** One section per place: its bill count, and each data repository (at the commit that was read)
 *  the count was added up from. */
export function countSections(places: Place[], meta: (code: string) => CatalogJurisdiction | undefined): SourceSection[] {
  return places.map((p) => {
    const j = meta(p.code);
    const repos = j?.repos ?? [];
    return {
      heading: p.name,
      value: repos.length ? `${n(repos.reduce((a, r) => a + r.bills, 0))} bills` : undefined,
      formula: "Every bill in the data repositories below, read from this computer.",
      evidence: repos.map((r) => ({ text: `${r.repo}${r.commit ? ` @ ${r.commit}` : ""}: ${n(r.bills)} bills`, url: isChi(p.code) ? undefined : repoUrl(r.repo, r.commit) })),
      empty: "Not read yet.",
      notes: [isChi(p.code) ? chiCredit : credit],
    };
  });
}

const title = (t: string) => t.charAt(0).toUpperCase() + t.slice(1).replace(/-/g, " ");

/** How topics are decided and what was checked, then per topic: each place and session with its
 *  bills and how many of them were checked for that topic. */
export function topicSections(places: Place[], meta: (code: string) => CatalogJurisdiction | undefined, label: (t: string) => string = title): SourceSection[] {
  const per = new Map<string, { text: string }[]>();
  for (const p of places) {
    for (const t of meta(p.code)?.topics ?? []) {
      const list = per.get(t.topic) ?? [];
      for (const s of t.sessions) {
        list.push({ text: `${p.name}, ${s.session}: ${n(s.bills)} bills${s.scored === null ? ", not checked for this topic" : `, ${n(s.scored)} checked`}` });
      }
      per.set(t.topic, list);
    }
  }
  return [
    {
      heading: "How topics are decided",
      formula:
        "Govbot checks each bill's title, subjects and summary against the topic's keywords and a short description, on this computer, and keeps the bills that score high enough. A bill can be under more than one topic, so it is counted under each. Only bills that were checked for a topic are counted.",
      evidence: [],
      notes: ["It can miss bills and include a wrong one."],
    },
    ...[...per].map(([topic, evidence]) => ({ heading: label(topic), evidence })),
  ];
}
