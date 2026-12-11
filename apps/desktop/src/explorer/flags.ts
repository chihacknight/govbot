// Each jurisdiction's flag, from the website's own files (bundled at build time). Home's
// Data tiles and the Explorer's state headings both use this. `flagFile` (explorer.ts)
// decides the file name, so `npm test` covers it without Vite.
import { flagFile } from "./explorer.ts";

const files = import.meta.glob("../../../../docs/src/dashboard/flags/*.{png,svg}", {
  eager: true,
  query: "?url",
  import: "default",
}) as Record<string, string>;

/** The flag's URL, or undefined when the site has none for this code. */
export const flagFor = (code: string): string | undefined => files[`../../../../docs/src/dashboard/flags/${flagFile(code)}`];
