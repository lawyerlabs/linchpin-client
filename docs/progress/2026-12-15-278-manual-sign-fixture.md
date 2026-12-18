# Opt-in synthetic Sign fixture for a manual rehearsal

This is a **local test fixture**, not a running deployment or Windows qualification. `scripts/sign-manual-fixture.py` runs the real staff-web binary and generated Sign WASM with a private, temporary CA, local fake Auth and hosted firm, temporary encrypted drafts and a fake local MTA. Every listener binds `127.0.0.1`; nothing is published. The Auth stub allows the synthetic identity and the test-only `/bootstrap` sets its Secure, HttpOnly session cookie: this is **not** real sign-in, authorization, revocation, Admin or Share evidence. A one-Send-per-run firm stub uses only `signer@example.test`; no email is delivered. Restart the fixture for another scenario.

## Operator setup, only after approval

Prerequisites: the matching staff-web binary and Sign module from the [real-binary rehearsal](2026-12-15-278-sign-real-staff-browser.md), Python with external Playwright (the shared fixture module imports it), OpenSSL, an approved private test host, and a disposable Windows Edge profile with Narrator. The fixture binds a configurable fixed port, writes a generated public CA and synthetic PDF into an initially empty mode-0700 directory, runs for at most 1,800 seconds, and deletes those two local public files when it exits normally, on Ctrl-C or SIGTERM. Its private key and state stay in a separate temporary directory; do not copy them. The public certificate is valid for one day but must be removed from Windows immediately after the run.

Example on the test host, with paths selected by the operator:

```sh
mkdir -m 700 /path/to/empty-synthetic-public
PYTHONDONTWRITEBYTECODE=1 /path/to/playwright-venv/bin/python scripts/sign-manual-fixture.py \
  --staff-web /path/to/staff-web --module-dir /path/to/staff-sign-module \
  --work-dir /path/to/private-work --public-dir /path/to/empty-synthetic-public \
  --port 18443 --seconds 900 --scenario recovery
```

Use only an operator-approved private connection from the Windows test PC. For example, a Windows SSH client may forward **the same port** using `ssh -L 18443:127.0.0.1:18443 <approved-test-host>`; keep the forwarding listener local and restrict access to that PC. Do not bind the fixture or a tunnel to a public interface. Transfer only `synthetic-ca.pem` and `synthetic.pdf` by an approved private channel; verify the certificate's SHA-256 fingerprint against the value printed by the fixture over a separate trusted channel. After explicit approval, the operator may add that CA to the disposable Windows user's trusted-root store and remove it afterward. This is a test CA, not a production trust anchor. Do not use a certificate-error bypass or copy the CA private key, synthetic session or firm credential.

Navigate in the disposable Edge profile to `https://auth.localhost:18443/bootstrap` through the tunnel. It sets only the synthetic session and redirects to Sign. The actual manifest is `/app/manifest.webmanifest`, with `id`, `start_url` and `scope` `/app/` and `display` `standalone`. Install via Edge's normal install control; confirm the installed window remains on this private origin. An installation failure or trust error is a blocker, not a reason to disable certificate verification. `/app/` may show unavailable Admin/Share because this fixture does not implement their backends.

## Manual Sign and Narrator observations

1. In the installed window select the supplied synthetic PDF, enter a synthetic title and recipient `signer@example.test`, add that recipient and a signature field, save, then review. Review must not send; to check the printed firm POST count is zero, stop a separate rehearsal at this point. Never use a client document or real recipient.
2. With `--scenario recovery`, choose Send once. The local hosted stub records the submission then drops its response; the UI should report an unknown outcome. Reload, reopen the saved draft, use Check status, and observe signing accepted with invitation pending. Choose Send pending invitations once and verify the UI reports local mail acceptance, not recipient delivery. Reopen after reload and confirm accepted status remains available although the accepted PDF is no longer retained.
3. Separately restart with `--scenario accepted` for direct acceptance; the same review and explicit Send should show accepted signing and local mail acceptance. Counts printed at shutdown distinguish the firm POST, firm status GET and fake-MTA acceptance. GET/reload must not add a send or mail. The harness's automated test gives stronger repeatable count assertions than a manual observation alone.
4. Use keyboard and Narrator to traverse the file picker, recipient controls, field placement, review, Send, status and invitation action. Record OS, Edge and Narrator versions, zoom/text settings, spoken names/state, focus and any inaccessible control; do not record cookies, keys, links or message contents. No screenshots are required. This is a synthetic Sign-only observation, not full installed-PWA or #280 qualification.

Stop the fixture and tunnel; remove the test CA from the disposable Windows user's store, delete transferred CA/PDF copies and the disposable profile, and verify cleanup under the operator's procedure. A forced kill, machine crash or copied public files may need manual cleanup. Never change the Windows machine or trust store without that operator's approval.

## Local fixture check

On Linux, an automated headless Chrome probe used an isolated NSS store with the generated CA (no certificate-error bypass), reached the test bootstrap, loaded the synthetic PDF and completed the recovery/invitation path. On SIGTERM it reported one firm POST, one firm status GET and one fake-MTA acceptance, exited successfully and removed its public CA and PDF. This check did not use Windows, an installed PWA, Narrator or a real Auth/provider, and the long-lived operator mode has not been run on the Windows PC.
