# #278 synthetic Sign browser rehearsal

Ran `scripts/test-sign-browser.py` on Linux with Google Chrome 157.0.8103.38 and external Playwright 1.65.2. The candidate was `714ae2479` plus the browser workflow commit `82ad6a2e4` (locally cherry-picked as `02a61176f`). The actual generated Rust/WASM Sign module and `services/staff-web/assets/sign-workspace.html` were served on loopback; the script provides a minimal outer page and API stubs matching the staff Sign boundary. It generates its own one-page PDF and uses synthetic names and a reserved `.test` address. No live service, credential, recipient link, mail or provider was used.

Four isolated browser scenarios passed: selection/rendering of that PDF and a signature field; draft save and review with zero send POSTs; deliberate Send with accepted signing and separate accepted-mail messaging; allowance refusal; a deliberately dropped send response recovered by a status GET; and an unknown response that remained locked after page reload and reopening the stub's saved draft, with no second send POST. The stub validates the saved PDF, package recipient, field and explicit send body. It retains its synthetic state in memory across page reload, not across server restart; its POST count is not evidence of actual provider dispatch or real backend durability.

The fresh browser contexts had no localStorage, sessionStorage, cookies, IndexedDB databases or Cache Storage caches at the checked points. The harness did not supply a credential or recipient link, and did not load the production service worker or actual shell, so this is not a complete credential/link leakage, browser HTTP-cache, or offline-cache audit. It blocked browser requests outside the loopback test origin. The real Auth and staff-web routing, real persistence, invitation delivery, rate limits and direct-request enforcement require separate integrated evidence.

After reopening an unknown draft, the editor was disabled and attempting the still-enabled **Review saved draft** control returned “This draft cannot be reviewed for sending” without exposing Send or issuing a second POST. This is a potentially confusing enabled control, not an observed duplicate dispatch. Earlier intermediate harness runs failed on an assertion that this review button must itself be disabled; the final test checks the safety behavior instead and does not claim the control was disabled.

Reproduction (external tooling and output paths may be changed; use an isolated target on a mounted disk):

```sh
PATH="$HOME/.cargo/bin:$PATH" CARGO_TARGET_DIR=/mnt/seagate/romeshh/cargo-targets/sign-browser-acceptance \
  scripts/build-staff-sign-module.sh /mnt/seagate/romeshh/linchpin-sign-browser-module
/mnt/seagate/romeshh/linchpin-sign-browser-venv/bin/python scripts/test-sign-browser.py \
  --module-dir /mnt/seagate/romeshh/linchpin-sign-browser-module --chromium /usr/bin/google-chrome \
  --evidence /mnt/seagate/romeshh/linchpin-278-sign-browser-evidence
```

The build completed using `wasm-bindgen 0.2.129`; the final run reported `accepted`, `quota`, `lost` and `unknown` passed. The evidence directory contains Playwright ARIA snapshots of each synthetic review; the unknown-case tree was inspected and exposes the page image, signature field, reviewed destination and separate Send button. No screenshots, human screen-reader test, Windows Edge, installed PWA or #280 qualification were performed. Full workspace checks were not run for this harness-only change.
