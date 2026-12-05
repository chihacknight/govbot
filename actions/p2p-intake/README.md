# P2P intake (Cloudflare Worker + R2)

Where volunteers send scrape results. Volunteers get no GitHub access: they POST a signed result
and PUT its tarball here; the publisher's land job (`govbot contribute land`) does every real
check before anything is committed. This is the interim intake until govbot runs seed nodes
(Iroh; see the 2026-11-29 distribution record).

What the Worker accepts (`src/index.js`):

- `GET /v1/work`: the publisher-signed work list, stored in the bucket at `work/work.signed.json`.
- `POST /v1/results`: a result envelope (≤ 64 KB). Stored only if it is signed by a key that the
  current, unexpired work list delegates for that job.
- `PUT /v1/blobs/<sha256>`: the tarball, only for a hash a stored result declares, exactly the
  declared size (≤ `MAX_BLOB_BYTES`), and R2 itself refuses a body with a different sha256.
- `GET /v1/results[?job=ID]`, `GET /v1/results/<job>/<sha>.json`, `GET /v1/blobs/<sha>`: land side
  only, `Authorization: Bearer <LAND_TOKEN>`. `govbot/scripts/p2p-intake-pull.sh` copies them into
  the folder layout `contribute land --intake` reads.

## Run it locally (no account)

```bash
npm install
echo 'LAND_TOKEN=devtoken' > .dev.vars
echo "PUBLISHER_KEYS=[\"$(cat publisher.pub)\"]" >> .dev.vars      # from govbot sign keygen
npx wrangler r2 object put govbot-p2p-intake/work/work.signed.json --file work.signed.json --local
npx wrangler dev --port 8787
# then: govbot contribute run --once --work http://127.0.0.1:8787 --intake http://127.0.0.1:8787 ...
```

## Set it up on the getgovbot.org Cloudflare account

1. `npm install && npx wrangler login` (the getgovbot.org account).
2. `npx wrangler r2 bucket create govbot-p2p-intake`
3. Expire leftovers: `npx wrangler r2 bucket lifecycle add govbot-p2p-intake pending pending/ --expire-days 2`
   and `npx wrangler r2 bucket lifecycle add govbot-p2p-intake old-blobs blobs/ --expire-days 90`.
4. Put the publisher's work-role public key in `wrangler.toml` `PUBLISHER_KEYS`
   (`govbot sign keygen --dir <safe place> --name publisher`, then the `.pub` file's line).
5. `npx wrangler secret put LAND_TOKEN` (a long random string; the land job gets the same value).
6. Add a route to `wrangler.toml`, e.g. `routes = [{ pattern = "intake.getgovbot.org", custom_domain = true }]`,
   then `npx wrangler deploy`.
7. A WAF rate-limiting rule on `POST /v1/results` and `PUT /v1/blobs/*` (e.g. 30 a minute per IP).
8. Publish a work list: `govbot sign sign --key publisher.key --type work work.json > work.signed.json`,
   then `npx wrangler r2 object put govbot-p2p-intake/work/work.signed.json --file work.signed.json --remote`.

Cost at POC scale is inside the free tiers (Workers: 100k requests a day; R2: 10 GB stored, 1M
writes a month, no egress fees). A Worker request body is capped at 100 MB on the free and Pro
plans, so a state whose result tarball is bigger needs multipart upload first.
