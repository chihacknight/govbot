// The audit's coverage notes in plain words. govbot says, per issue and session, '"lgbtq" has
// not been scored for CHI 2023-2027 yet, ...'; the screen says it once per place, as a person
// would ("Chicago council matters aren't sorted by your issues yet"), with what to do: sort them.

import { chipText } from "../politicians/mine.ts";

export type PlainNote = { text: string; sort?: string };

const UNSCORED = /^"(.+?)" has not been scored for (.+?) (\S+) yet/;

/** Each note once, in plain words; `sort` names the place a "Sort them now" would sort
 *  (a jurisdiction code: "chi", "usa", "il"). `nameOf`: a code's name ("Illinois"). */
export function plainNotes(notes: string[], nameOf: (code: string) => string): PlainNote[] {
  const out: PlainNote[] = [];
  const unsorted = new Map<string, Set<string>>();
  for (const n of notes) {
    const m = UNSCORED.exec(n);
    if (!m) {
      out.push({ text: n });
      continue;
    }
    const code = m[2] === "Congress" ? "usa" : m[2].toLowerCase();
    if (!unsorted.has(code)) unsorted.set(code, new Set());
    unsorted.get(code)!.add(m[1]);
  }
  for (const [code, issues] of unsorted) {
    const what = code === "chi" ? "Chicago council matters" : code === "usa" ? "Congress's bills" : `${nameOf(code)}'s bills`;
    const some = issues.size === 1 ? `one of your issues (${chipText([...issues][0])})` : "your issues";
    out.push({ text: `${what} aren't sorted by ${some} yet, so they aren't counted on the cards. Sorting them happens on this computer and takes a few minutes.`, sort: code });
  }
  return out;
}
