# Share: real-host qualification on Tailscale

Development deployment of Share on the home server, reachable on the tailnet only at `https://server.tail713de8.ts.net:9443`. Tailscale Serve ends TLS with a publicly trusted certificate and proxies to the Share Caddy proxy on `127.0.0.1:18080`. Synthetic fixtures only.

## Configuration

- Source: `origin/linchpin-apps-dev` at `d2b6472e0`, built locally. Bundle manifest SHA256: `share-server` `d9e84ca2…`, `share-cli` `e4cd0306…`, `viewer_bg.wasm` `491140ac…`, `viewer.js` `97715eec…`.
- Compose: `compose.yaml` plus `compose.tailscale.yaml`, `SHARE_CADDYFILE=Caddyfile.tailscale`. Only `127.0.0.1:18080` is published.
- Edge: `tailscale serve --bg --https=9443 http://127.0.0.1:18080` (node port; no Tailscale Service approval needed).
- Runtime, env file, state, backups and evidence are outside Git, under `/mnt/sata/linchpin-share-tailscale/`.

## Passed

- TLS verifies with the system trust store (no private CA, no bypass flags). Responses carry HSTS, the spec CSP and `Cache-Control: no-store`.
- Forwarding trust: with `public_requests_per_minute` at 1, four requests through Tailscale Serve with different forged `X-Forwarded-For` values gave `200 429 429 429`. Receipts record the real tailnet peer (`100.x`), not the Docker gateway. Tailscale Serve appends the peer address; Caddy reads right to left and trusts only the gateway.
- `share-cli`: enrol with an admin code, create a 3 MiB read-once share, open it with an identical SHA256, replay refused (`NotAvailable`), sender receipt with time and IP.
- Browser (Chromium): the viewer removes the link key from the URL before any request, shows the note as literal text, downloads the file byte-identical, and completes the share. No request carried the key. The only console error is a missing `favicon.ico` (404).
- Admin CLI: device revoke refuses the old device; re-enrol works; sender disable refuses that sender's device.
- Backup with the service stopped, restore into a new directory: `integrity_check` `ok`, schema 2, maximum event ID matched the backup record (19). On the restored state, the reusable canary opens, a consumed read-once share stays consumed, and the revoked device and disabled sender stay refused. The service now runs on the restored copy.
- Logs: no link, link key, share ID or token found, and no client IP. Containers were recreated for the restore, so this covers only logs written after the restore, including a canary open and refused calls.

## Limits

- Recipients must be on the tailnet. Recipients outside the tailnet need Tailscale Funnel or a public host; neither was qualified.
- HSTS applies to the whole `server.tail713de8.ts.net` host, every port included.
- Local processes on the server host can reach `127.0.0.1:18080` and their forwarded address is trusted. The server host is inside the trust boundary.
- The sweeper and rollback were not repeated here; stage 7 covers them. MCP, physical-phone timing and human screen-reader testing are waived for v1.
- No offsite backup schedule exists yet.
