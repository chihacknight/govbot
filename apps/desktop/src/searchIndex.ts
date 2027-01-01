// What the Data section says about search: whether Claude can search each downloaded
// state's bill text, and what the background index job is doing. The facts come from the
// `index_status` command (src-tauri/src/index_job.rs): `govbot index status` plus what only
// the app knows (it runs the job, the person paused it, the job's latest line).

/** One repo's bills index, as `govbot index status` reports it (IndexState in the CLI). */
export type RepoIndex = {
  index: "ready" | "outdated" | "missing" | "unreadable";
  bills?: number;
  passages?: number;
  vectors?: { done: number; docs: number } | null;
};

export type IndexStatus = {
  cli: {
    running: boolean;
    repos: { repo: string; jurisdiction: string | null; bills: RepoIndex }[];
  } | null;
  app_running: boolean;
  paused: boolean;
  line: string;
  failed: string | null;
  error: string | null;
};

/** ready: words and meaning. words: words now, meaning partly or not yet. no: not searchable. */
export type Searchable = { state: "ready" | "words" | "no" | "broken"; text: string };

/** Whether a repo needs a meaning index: one with no passages (no bill text) has nothing to embed. */
const hasText = (r: RepoIndex) => (r.passages ?? 0) > 0;

/** One jurisdiction's search state, from all of its downloaded repos; null when none is listed. */
export function searchableFor(status: IndexStatus | null, code: string): Searchable | null {
  const repos = (status?.cli?.repos ?? []).filter((r) => r.jurisdiction === code).map((r) => r.bills);
  if (!repos.length) return null;
  if (repos.some((r) => r.index === "unreadable")) return { state: "broken", text: "Search index can't be read" };
  if (repos.some((r) => r.index === "missing")) return { state: "no", text: "Not searchable by Claude yet" };
  const withText = repos.filter(hasText);
  if (!withText.length) return { state: "ready", text: "No bill text to search yet" };
  const docs = withText.reduce((n, r) => n + (r.vectors?.docs ?? 0), 0);
  const done = withText.reduce((n, r) => n + (r.vectors?.done ?? 0), 0);
  const allDone = withText.every((r) => r.vectors && r.vectors.docs > 0 && r.vectors.done >= r.vectors.docs);
  const outdated = repos.some((r) => r.index === "outdated") ? "; newest bills not yet" : "";
  if (allDone) return { state: "ready", text: `Searchable by Claude${outdated}` };
  // Search uses meaning only once it is finished (a part would rank its own bills first).
  const meaning = done > 0 && docs > 0 ? `; by meaning when finished (${percent(done, docs)})` : "";
  return { state: "words", text: `Searchable by words${meaning}${outdated}` };
}

/** Floor, never 0% for some or 100% for not all (as the MCP server's percent()). */
export function percent(part: number, whole: number): string {
  const value = Math.floor((part / whole) * 100);
  if (value === 0 && part > 0) return "under 1%";
  return `${Math.min(value, 99)}%`;
}

/**
 * The job's latest stderr line in words. `govbot index bills` prints
 * "Indexing bill text in il-legislation...", "  il-legislation: built (…)" and, every 30 s,
 * "  il-legislation vectors: 1200 of 314275 (0%), 81/s, about 64 min left".
 */
export function describeLine(line: string, nameOf: (repo: string) => string): string {
  const vectors = line.match(/^\s*(\S+) vectors: [\d,]+ of [\d,]+ \((\d+)%\), [\d.]+\/s, about (\d+) min left/);
  if (vectors) {
    const [, repo, pct, min] = vectors;
    const left = min === "0" ? "almost done" : `about ${min} min left`;
    return `${nameOf(repo!)}: understanding meaning, ${pct}% (${left})`;
  }
  const keywords = line.match(/^Indexing bill text in (\S+?)\.*$/);
  if (keywords) return `${nameOf(keywords[1]!)}: reading the bills`;
  if (line === "Starting…") return line;
  return "Working…";
}

/**
 * `text` changes only when the state does (started, paused, finished, failed), so the window
 * can announce it to screen readers; `detail` is the moving progress ("Illinois: understanding
 * meaning, 41%"), shown beside it but never announced, or a long build would be read out on
 * every tick for hours.
 */
export type Summary = { text: string; detail: string; action: "stop" | "resume" | null; tone: "" | "warn" };

/**
 * The one line under the Data heading, and its button. `names` gives a jurisdiction's
 * name from its code; nothing downloaded gives null (no line at all).
 */
export function summarize(status: IndexStatus | null, names: (code: string) => string): Summary | null {
  if (!status) return null;
  if (status.error) return { text: `Couldn't check whether Claude can search the bills: ${status.error}`, detail: "", action: null, tone: "warn" };
  const repos = status.cli?.repos ?? [];
  if (!repos.length) return null;
  const nameOf = (repo: string) => {
    const code = repos.find((r) => r.repo === repo)?.jurisdiction;
    return code ? names(code) : repo;
  };
  if (status.app_running) {
    return { text: "Making bills searchable for Claude.", detail: describeLine(status.line, nameOf), action: "stop", tone: "" };
  }
  if (status.cli?.running) {
    return { text: "Making bills searchable for Claude (started outside this app).", detail: "", action: null, tone: "" };
  }
  const codes = [...new Set(repos.map((r) => r.jurisdiction).filter((c): c is string => !!c))];
  const pending = codes.filter((c) => searchableFor(status, c)?.state !== "ready");
  if (status.paused) {
    return {
      text: pending.length ? "Making bills searchable is paused." : "Making bills searchable is paused; everything downloaded is searchable.",
      detail: "",
      action: "resume",
      tone: "",
    };
  }
  if (status.failed) {
    return { text: `Making bills searchable stopped with an error: ${status.failed.split("\n").at(-1)}`, detail: "", action: "resume", tone: "warn" };
  }
  if (!pending.length) return { text: "Claude can search the text of every downloaded bill.", detail: "", action: null, tone: "" };
  return { text: `Not searchable yet: ${pending.map(names).join(", ")}.`, detail: "", action: "resume", tone: "" };
}
