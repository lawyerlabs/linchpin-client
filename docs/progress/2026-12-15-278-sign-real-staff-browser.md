# #278 browser Send through real staff-web

Linux headless Chrome 157.0.8103.38 and Playwright 1.65.2 exercised real `staff-web` and the generated Sign WASM/markup through a loopback HTTPS front door. The tested code is batch `8bc2542ca` plus browser commits `632d9c62f` and `f7181adb9` (local cherry-picks `3a3a39d43` and `d5142a7a0`); the binary was built before those browser-only commits and the WASM after them. `scripts/test-sign-staff-browser.py` uses isolated temporary stores, a generated CA, stub Auth and hosted firm HTTPS endpoints, a fake local sendmail executable and an independently generated synthetic PDF. The browser's isolated NSS database trusts only the temporary test CA in addition to normal roots; staff-web uses `SSL_CERT_FILE` for that CA. Neither browser nor service disables HTTPS verification. No real identity, document, provider, email delivery or credential was used.

| Case | Observed |
| --- | --- |
| Accepted | Review: zero firm POSTs and no mail. Explicit Send: exactly one firm POST, fixed browser reply `send_accepted` / `mail: accepted`, one fake-MTA acceptance. After reload/reopen: one browser status GET, zero firm status GETs, no additional POST or mail. |
| Lost firm response | One firm POST with response dropped, fixed browser `outcome_unknown`; after reload/reopen the unresolved draft remained accessible without mail or another POST. One browser status GET caused one firm status GET and returned `send_accepted` / `mail: pending`; deliberate Send pending invitations gave `mail: accepted` and one fake-MTA acceptance. A second browser status GET after another reload/reopen caused no new firm GET, POST or mail. |

The accepted-draft read returned an empty PDF, the preview remained hidden, and reopening automatically displayed the authoritative accepted and invitation status. Before `f7181adb9`, both real-binary cases reached acceptance but reopening failed with “The saved PDF could not be opened”; the regression assertion now checks the corrected behavior without changing server-side PDF deletion. One intermediate combined run after the fix failed at the lost-response 409 assertion without recording the actual reply; the recovery-only run and two subsequent combined runs passed. The earlier fixture also initially used an invalid synthetic signing-link path, correctly producing `mail: failed`; it was corrected to the contract's `/sign/<token>` form.

Commands used (the external certutil was extracted under Seagate, not installed system-wide; Playwright was installed from the local package cache):

```sh
PATH="$HOME/.cargo/bin:$PATH" CARGO_TARGET_DIR=/mnt/seagate/romeshh/cargo-targets/sign-browser-acceptance \
  scripts/cargo-local.sh build --locked -p linchpin-staff-web --bin staff-web
PATH="$HOME/.cargo/bin:$PATH" CARGO_TARGET_DIR=/mnt/seagate/romeshh/cargo-targets/sign-browser-acceptance \
  scripts/build-staff-sign-module.sh /mnt/seagate/romeshh/linchpin-sign-browser-module
PYTHONDONTWRITEBYTECODE=1 /mnt/seagate/romeshh/linchpin-sign-browser-venv/bin/python scripts/test-sign-staff-browser.py \
  --staff-web /mnt/seagate/romeshh/cargo-targets/sign-browser-acceptance/debug/staff-web \
  --module-dir /mnt/seagate/romeshh/linchpin-sign-browser-module --chromium /usr/bin/google-chrome \
  --certutil /mnt/seagate/romeshh/linchpin-sign-browser-tools/extracted/usr/bin/certutil \
  --work-dir /mnt/seagate/romeshh/linchpin-sign-browser-tools
```

The earlier stub-only `scripts/test-sign-browser.py` also passed all four cases against the updated WASM. Auth and the hosted firm are local contract stubs: this is not proof of real Auth policy, hosted provider behavior, message delivery, Windows Edge, installed PWA, Narrator or #280 qualification. No screenshot or human accessibility session was captured; full workspace checks were not run.
