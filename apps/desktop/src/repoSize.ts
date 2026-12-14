// How big a download is, as GitHub says: a repository's packed size in KB (the files on disk come
// to about that much, or more).
//
// Asked politely, because the call is unauthenticated (60 an hour per address) and shared with
// everything else on that address:
//  - one request per repository, kept for the session and, with its time, in localStorage for a day,
//    so reopening the + panel, or a restart, asks nothing;
//  - a refusal (rate limit, offline, any error) is remembered for 15 minutes, so nothing retries in
//    a loop and a limited address is not asked again and again;
//  - at most one request for a catalog's repositories at a time, and none for the second repository
//    once the first failed.
// Unknown: null, and the caller says "can be a large download" instead of guessing. The window may
// reach api.github.com (tauri.conf.json csp); a dashboard never can.

const KEY = "govbot-repo-kb";
const FRESH_MS = 24 * 60 * 60 * 1000;
const COOLDOWN_MS = 15 * 60 * 1000;

type Saved = Record<string, [number, number]>; // repo -> [KB, when]

const session = new Map<string, number>();
const failedAt = new Map<string, number>();
const inFlight = new Map<string, Promise<number | null>>();

export type Env = {
  get?: typeof fetch;
  now?: () => number;
  storage?: Pick<Storage, "getItem" | "setItem"> | null;
};

function load(storage: Env["storage"]): Saved {
  try {
    const v = JSON.parse(storage?.getItem(KEY) ?? "{}");
    return v && typeof v === "object" && !Array.isArray(v) ? v : {};
  } catch {
    return {};
  }
}

function remember(storage: Env["storage"], repo: string, kb: number, now: number) {
  try {
    const saved = load(storage);
    saved[repo] = [kb, now];
    // Keep it small: the newest 200.
    const keep = Object.entries(saved).sort((a, b) => b[1][1] - a[1][1]).slice(0, 200);
    storage?.setItem(KEY, JSON.stringify(Object.fromEntries(keep)));
  } catch {
    // Storage full or off: the session copy still holds.
  }
}

/** KB for one repository, or null. */
async function repoKb(repo: string, env: Required<Pick<Env, "get" | "now">> & { storage: Env["storage"] }): Promise<number | null> {
  const now = env.now();
  const have = session.get(repo);
  if (have !== undefined) return have;
  const saved = load(env.storage)[repo];
  if (Array.isArray(saved) && Number.isFinite(saved[0]) && saved[0] >= 0 && now - saved[1] < FRESH_MS && now >= saved[1]) {
    session.set(repo, saved[0]);
    return saved[0];
  }
  const failed = failedAt.get(repo);
  if (failed !== undefined && now - failed < COOLDOWN_MS && now >= failed) return null;
  const running = inFlight.get(repo);
  if (running) return running;
  const p = (async () => {
    try {
      const r = await env.get(`https://api.github.com/repos/${repo}`);
      const n = r.ok ? Number((await r.json()).size) : NaN;
      if (Number.isFinite(n) && n >= 0) {
        session.set(repo, n);
        remember(env.storage, repo, n, now);
        return n;
      }
    } catch {
      // offline
    }
    failedAt.set(repo, now);
    return null;
  })().finally(() => inFlight.delete(repo));
  inFlight.set(repo, p);
  return p;
}

const stored = (): Env["storage"] => {
  try {
    return typeof localStorage === "undefined" ? null : localStorage;
  } catch {
    return null;
  }
};

/** The packed size of these repositories together, in whole megabytes (at least 1), or null if any is unknown. */
export async function repoMb(repos: string[], env: Env = {}): Promise<number | null> {
  if (!repos.length) return null;
  const e = { get: env.get ?? fetch, now: env.now ?? Date.now, storage: env.storage === undefined ? stored() : env.storage };
  let kb = 0;
  for (const repo of repos) {
    if (!/^[\w.-]+\/[\w.-]+$/.test(repo)) return null;
    const n = await repoKb(repo, e);
    if (n === null) return null; // the rest are not asked
    kb += n;
  }
  return Math.max(1, Math.round(kb / 1024));
}

/** For tests: forget everything asked. */
export function forgetSizes() {
  session.clear();
  failedAt.clear();
  inFlight.clear();
}
