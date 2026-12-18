# #280 Windows rerun: synthetic stack ready (Linux only)

**Status:** preparation only. This is not Windows or Edge evidence. #280 stays open.

`scripts/linchpin-web-manual-stack.py` holds open one synthetic stack for a manual or CDP-driven rerun on the final build `bd392f507`. It runs real Auth (code sign-in through a fake sendmail), linchpin-web with Admin, Sign and Share, real Share with its staff listener, the real signing binary for plan and usage, the Sign fixture's hosted-firm stub for Send (one Send per run, recipient `signer@example.test`), real licensing with a throwaway Postgres container, and a private one-day CA. Every listener binds `127.0.0.1`. The app origin is `https://auth.localhost:<--port>`.

## Control

- `GET /test/toggle-net-failure` on the printed loopback control port: linchpin-web calls to the hosted firm stub and the Share public origin return 503. The Share staff listener is not covered. To cut the browser's own path, stop the SSH forward.
- Revocation: sign in to `/admin` as the administrator and choose **Disable Synthetic Staff**.
- `--sign-scenario accepted|recovery`: the firm stub accepts Send, or records it and drops the response.
- Auth limits code sign-in to 3 per email per hour. Restart the stack for a fresh budget.

## Verified on Linux (headless Chrome 'new', synthetic users)

| Check | Result |
| --- | --- |
| Stack starts on port 18443; Auth, Share, signing, linchpin-web, licensing ready; member created | pass |
| Member loads `/app/admin`, `/app/sign`, `/app/share` (visible `h1`: "Admin: plan and usage", "Untitled request", "New share") | pass |
| `GET /app/sign/api/destination` returns 200, then 504 `outcome_unknown` with net failure on, then 200 when off | pass |
| After the administrator disables the member, the member's next `/app/sign` returns 401 and the page goes to `/login?next=/app/` | pass |
| No session: `/app/` returns 401 | pass |
| SIGTERM: port released, temp dir and public CA removed, no Postgres container left; shutdown prints firm counts | pass |

## Not verified

- Service worker registration. An earlier run showed `/app/sw.js` active and controlling for the admin. The final run, whose session cookie was injected after sign-in, showed no registration. Check it in Edge.
- The Share module's encryption and publish over this stack, Sign Send and recovery through the browser, and the update flow with a second worker version.
- Anything on Windows, Edge, the installed PWA or Narrator (#356).

## Known gaps

- Service-worker update (matrix row I) needs a second build or a proxied `sw.js`. No tooling is included.
- Real device revocation is covered only by disabling the user.
