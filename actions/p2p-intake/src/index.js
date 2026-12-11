// govbot P2P intake: a Cloudflare Worker in front of one R2 bucket.
//
// Volunteers never get write access to GitHub. They send a signed result here; this Worker only
// stores what a delegated key signed, and the publisher's land job (govbot contribute land) does
// every real check before anything is committed. Design: /mnt/ops/reports/p2p/design.md.
//
//   GET  /v1/work            the publisher-signed work list (put in the bucket by the publisher)
//   POST /v1/results         a signed result envelope (DSSE, ed25519, at most 64 KB); stored at
//                            results/<job>/<signer key id>/<sha>.json if the signer is delegated the job
//                            in the current work list, never overwritten, at most RESULTS_PER_KEY per
//                            signer and job. Returns where to PUT the blob.
//   PUT  /v1/blobs/<sha256>  the result tarball; only for a declared result, exact size, and R2
//                            checks the sha256 itself (put's sha256 option) so a wrong body fails.
//   GET  /v1/results?job=ID[&cursor=C]  (Bearer LAND_TOKEN) list results, a page at a time
//   GET  /v1/results/<job>/<keyid>/<sha256>.json, GET /v1/blobs/<sha256>  (Bearer LAND_TOKEN) fetch them
//
// Bindings (wrangler.toml): BUCKET (R2). Vars: PUBLISHER_KEYS (JSON array of "ed25519:<b64>"),
// MAX_BLOB_BYTES. Secret: LAND_TOKEN.

const TYPE_WORK = "application/vnd.govbot.work+json";
const TYPE_RESULT = "application/vnd.govbot.result+json";
const WORK_KEY = "work/work.signed.json";
const enc = new TextEncoder();

const json = (body, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });

const b64 = (s) => Uint8Array.from(atob(s), (c) => c.charCodeAt(0));
const hex = (buf) => [...new Uint8Array(buf)].map((b) => b.toString(16).padStart(2, "0")).join("");

function pae(type, payload) {
  const head = enc.encode(`DSSEv1 ${enc.encode(type).length} ${type} ${payload.length} `);
  const out = new Uint8Array(head.length + payload.length);
  out.set(head);
  out.set(payload, head.length);
  return out;
}

// Verify a DSSE envelope against public keys ("ed25519:<b64>"); returns the payload object.
async function verifyEnvelope(env, type, publicKeys) {
  if (!env || env.payloadType !== type || typeof env.payload !== "string" || !Array.isArray(env.signatures)) {
    throw new Error("not a " + type + " envelope");
  }
  const payload = b64(env.payload);
  const msg = pae(type, payload);
  // As govbot's signing::verify: try every signature; a bad one never hides a good one.
  let bad = false;
  for (const pk of publicKeys) {
    if (typeof pk !== "string" || !pk.startsWith("ed25519:")) continue;
    const raw = b64(pk.slice(8));
    const keyid = hex(await crypto.subtle.digest("SHA-256", raw));
    const key = await crypto.subtle.importKey("raw", raw, { name: "Ed25519" }, false, ["verify"]);
    for (const sig of env.signatures.filter((s) => s && s.keyid === keyid)) {
      let ok = false;
      try {
        ok = await crypto.subtle.verify("Ed25519", key, b64(sig.sig), msg);
      } catch {
        ok = false;
      }
      if (ok) return { payload: JSON.parse(new TextDecoder().decode(payload)), keyid };
      bad = true;
    }
  }
  throw new Error(bad ? "bad signature" : "no signature from a trusted key");
}

async function currentWork(e) {
  const obj = await e.BUCKET.get(WORK_KEY);
  if (!obj) throw new Error("no work list published");
  const { payload } = await verifyEnvelope(await obj.json(), TYPE_WORK, JSON.parse(e.PUBLISHER_KEYS));
  if (payload.subject !== "work") throw new Error("not a work list");
  if (new Date(payload.expires_at) <= new Date()) throw new Error("work list expired");
  return payload;
}

const SHA = /^[0-9a-f]{64}$/;
const SAFE = /^[A-Za-z0-9][A-Za-z0-9._-]{0,80}$/;

function authed(req, e) {
  const want = e.LAND_TOKEN;
  if (!want) return false;
  const a = enc.encode(req.headers.get("authorization") || "");
  const b = enc.encode(`Bearer ${want}`);
  return a.byteLength === b.byteLength && crypto.subtle.timingSafeEqual(a, b);
}

const MAX_ENVELOPE = 64 * 1024;

// The body, refusing anything without a Content-Length or longer than `max` bytes before reading it.
async function smallBody(req, max) {
  const len = Number(req.headers.get("content-length"));
  if (!Number.isInteger(len) || len <= 0) return { error: json({ error: "Content-Length required" }, 411) };
  if (len > max) return { error: json({ error: `at most ${max} bytes` }, 413) };
  const buf = await req.arrayBuffer();
  if (buf.byteLength > max) return { error: json({ error: `at most ${max} bytes` }, 413) };
  return { text: new TextDecoder().decode(buf) };
}

export default {
  async fetch(req, e) {
    const url = new URL(req.url);
    const p = url.pathname;
    try {
      if (req.method === "GET" && p === "/v1/work") {
        const obj = await e.BUCKET.get(WORK_KEY);
        return obj ? new Response(obj.body, { headers: { "content-type": "application/json" } }) : json({ error: "no work list" }, 404);
      }

      if (req.method === "POST" && p === "/v1/results") {
        const body = await smallBody(req, MAX_ENVELOPE);
        if (body.error) return body.error;
        const text = body.text;
        const work = await currentWork(e);
        // Which job the result claims decides whose keys may have signed it; nothing else is
        // trusted before the signature checks out.
        const claimed = JSON.parse(atob(JSON.parse(text).payload));
        const job = (work.jobs || []).find((j) => j.id === claimed.job_id);
        if (!job) return json({ error: "job not in the current work list" }, 403);
        let verified;
        try {
          verified = await verifyEnvelope(JSON.parse(text), TYPE_RESULT, job.delegates || []);
        } catch (err) {
          return json({ error: String(err.message) }, 403);
        }
        const m = verified.payload;
        // What was verified must be what routed it: the same job, and the signer it names.
        if (m.job_id !== job.id || typeof m.worker_key !== "string" || !SAFE.test(job.id)) return json({ error: "bad manifest" }, 400);
        const named = hex(await crypto.subtle.digest("SHA-256", b64(m.worker_key.replace(/^ed25519:/, ""))));
        if (named !== verified.keyid || !SHA.test(m.tarball_sha256)) return json({ error: "bad manifest" }, 400);
        const max = Number(e.MAX_BLOB_BYTES || 100_000_000);
        if (!(m.tarball_bytes > 0 && m.tarball_bytes <= max)) return json({ error: `tarball must be 1..${max} bytes` }, 413);
        const prefix = `results/${job.id}/${verified.keyid}/`;
        const key = `${prefix}${m.tarball_sha256}.json`;
        if (!(await e.BUCKET.head(key))) {
          // A cap per signer and job, so one delegate can't fill the bucket or bury the others.
          // List-then-put: parallel POSTs from one key can pass the cap by a few. Acceptable: the WAF
          // rate rule (README step 7) bounds how many arrive at once, and each needs a delegated key.
          const cap = Number(e.RESULTS_PER_KEY || 20);
          const mine = await e.BUCKET.list({ prefix, limit: cap });
          if (mine.objects.length >= cap) return json({ error: `at most ${cap} results per key for a job` }, 429);
          // Never overwrite: a second put of the same key is a no-op.
          await e.BUCKET.put(key, text, { httpMetadata: { contentType: "application/json" }, onlyIf: { etagDoesNotMatch: "*" } });
        }
        if (!(await e.BUCKET.head(`blobs/${m.tarball_sha256}.tgz`))) {
          await e.BUCKET.put(`pending/${m.tarball_sha256}`, JSON.stringify({ job: job.id, bytes: m.tarball_bytes }));
        }
        return json({ stored: key, upload: `/v1/blobs/${m.tarball_sha256}` });
      }

      const blob = p.match(/^\/v1\/blobs\/([0-9a-f]{64})$/);
      if (req.method === "PUT" && blob) {
        const sha = blob[1];
        if (await e.BUCKET.head(`blobs/${sha}.tgz`)) return json({ stored: `blobs/${sha}.tgz`, existed: true });
        const pending = await e.BUCKET.get(`pending/${sha}`);
        if (!pending) return json({ error: "no signed result declares this blob" }, 403);
        const { bytes } = await pending.json();
        if (Number(req.headers.get("content-length")) !== bytes) return json({ error: `expected ${bytes} bytes` }, 400);
        try {
          // R2 hashes the body itself and refuses the put if it is not this sha256.
          await e.BUCKET.put(`blobs/${sha}.tgz`, req.body, { sha256: sha });
        } catch (err) {
          return json({ error: "body does not match its sha256" }, 400);
        }
        await e.BUCKET.delete(`pending/${sha}`);
        return json({ stored: `blobs/${sha}.tgz` });
      }

      // Land side: read access for the publisher only.
      if (req.method === "GET" && (p === "/v1/results" || p.startsWith("/v1/results/") || blob)) {
        if (!authed(req, e)) return json({ error: "unauthorized" }, 401);
        if (p === "/v1/results") {
          const job = url.searchParams.get("job") || "";
          if (job && !SAFE.test(job)) return json({ error: "bad job" }, 400);
          const cursor = url.searchParams.get("cursor") || undefined;
          const list = await e.BUCKET.list({ prefix: `results/${job ? job + "/" : ""}`, limit: 500, cursor });
          return json({ results: list.objects.map((o) => o.key), cursor: list.truncated ? list.cursor : null });
        }
        const key = blob ? `blobs/${blob[1]}.tgz` : p.slice(4);
        if (!blob && !/^results\/[A-Za-z0-9._-]+\/[0-9a-f]{64}\/[0-9a-f]{64}\.json$/.test(key)) return json({ error: "not found" }, 404);
        const obj = await e.BUCKET.get(key);
        return obj ? new Response(obj.body) : json({ error: "not found" }, 404);
      }
      return json({ error: "not found" }, 404);
    } catch (err) {
      return json({ error: String(err.message || err) }, 400);
    }
  },
};
