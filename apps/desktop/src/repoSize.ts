// How big a download is, as GitHub says: a repository's packed size in KB (the files on disk come
// to about that much, or more). One request per repository, kept for the session so a list that
// shows the same catalog on several cards asks once. Offline, rate-limited or unknown: null, and the
// caller says nothing about size instead of guessing. The window may reach api.github.com
// (tauri.conf.json csp); a dashboard never can.

const known = new Map<string, number | null>();

/** The packed size of these repositories together, in whole megabytes (at least 1), or null if any is unknown. */
export async function repoMb(repos: string[], get: typeof fetch = fetch): Promise<number | null> {
  if (!repos.length) return null;
  let kb = 0;
  for (const repo of repos) {
    if (!/^[\w.-]+\/[\w.-]+$/.test(repo)) return null;
    if (!known.has(repo)) {
      try {
        const r = await get(`https://api.github.com/repos/${repo}`);
        const n = r.ok ? Number((await r.json()).size) : NaN;
        // Only a real answer is kept: a failure may be a moment's rate limit.
        if (Number.isFinite(n) && n >= 0) known.set(repo, n);
        else return null;
      } catch {
        return null;
      }
    }
    kb += known.get(repo) ?? 0;
  }
  return Math.max(1, Math.round(kb / 1024));
}

/** For tests: forget what was asked. */
export const forgetSizes = () => known.clear();
