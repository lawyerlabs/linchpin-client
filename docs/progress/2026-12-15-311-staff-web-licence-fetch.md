# #311 staff PWA licence delivery

- Staff PWA `/app/admin` gains **Licence code** / **Activate licence** and **Check for licence** (optional `licence`
  config: HTTPS origin, deployment UUID, credential file).
- The server creates a 32-byte fetch credential once (mode 0600, never overwritten); only its digest goes to activation
  and only the server sends it to `/v1/bundle/receipt`. The page shows a 16-hex fingerprint for operator binding.
- One receipt is applied to Sign and Share through the existing plan bridge; a partial apply names the failed product.
- Licensing authority: `credential_sha256` binding on activate and mint, `POST /v1/bundle/receipt`, `bundle bind`, and
  `bundle move` keeps the digest.
