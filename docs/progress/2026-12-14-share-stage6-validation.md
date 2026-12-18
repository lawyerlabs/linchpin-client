# Share stage 6 validation checkpoint

Product source baseline: integration commit
`da70a6d906b5b43aa1b703a6370b3a2f8bf2e9b8`. The acceptance checkout
was compared with this commit: Cargo manifests/lockfile and all app, crate and
service sources match. This change preserves the native acceptance runner and
records the implementation evidence. The existing layout regression now runs at
200% zoom. MCP remains deferred and excluded from default builds. Product changes
are merged into the private integration branch; no deployment or release occurred.

## Verified locally

The dedicated `/mnt/sata/linchpin-share-acceptance-target` target was rebuilt for
this checkout to prevent component worktrees sharing stale package artifacts.
Six Share packages passed 149 tests; a subsequent full-workspace run passed
182 tests, including the shared native shell and other consumers. Initial local
Clippy inherited an ancestor monorepo configuration allowing unwraps in tests.
The expanded CI gate exposed 23 unwrap/unwrap_err uses in client/CLI unit tests.
PR #199 preserved their assertions and propagated setup errors instead. A local
reproduction then passed full-workspace all-target Clippy with warnings denied
and an external empty CLIPPY_CONF_DIR, matching CI defaults without changing the
repository lint policy. All 41 client/CLI tests passed after that correction.
Core/viewer WASM checks, the Sign library WASM compatibility check and the
release WASM viewer build passed. The strengthened 200% narrow-layout test also
passed separately.

The native Linux runner passed keyboard composition, file snapshot, review,
upload, uncopied-link confirmation, real OS clipboard link/password retrieval,
CLI recipient decryption, exact synthetic note/file round trip and sender receipt.
Light and narrow dark screenshots are paired with AT-SPI accessibility trees.
Installed AT-SPI bindings emitted signature warnings; this is not a human
screen-reader pass. Optimized builds passed for all three native binaries. Both
runners then passed against source-matched release binaries after the credential
fix and the release WASM assets. Current evidence is under
`/mnt/sata/linchpin-share-acceptance/{native-current,browser-current}/`.

Reproduce with built `share-cli`, `share-server` and `linchpin-share` binaries:

```sh
python3 scripts/test-share-native.py \
  --bin-dir /mnt/sata/linchpin-share-acceptance-target/release \
  --viewer-dir /mnt/sata/linchpin-share-acceptance/viewer-assets \
  --evidence /mnt/sata/linchpin-share-acceptance/native
```

The script documents external Linux QA dependencies. It creates disposable local
service storage and runtime credentials on a private display/session bus. Evidence
stays outside Git. Its text and file fixtures are original synthetic test content;
no client documents, product assets or operational credentials are included.

Real Chromium acceptance passed with the source-matched release binaries and
release WASM assets. Light read-once, dark reusable and mobile-sized 6x CPU
throttling covered verified downloads, fragment removal, password failure,
sender receipts and zero axe WCAG 2/2.1 AA violations in those scenarios. These
runs do not establish physical-phone performance or change the KDF parameters.

A completed independent GLM review was checked and fixes applied for uncopied-link
loss, file-path retention and rejected-action status. This is review evidence,
not a substitute for runtime qualification.

## Remaining gates

The operator explicitly deferred physical low-end phone timing and a human
screen-reader pass after reviewing this checkpoint. They are intentionally
unverified and do not block the agreed stage 6 scope. Naming/trademark
qualification remains due before release.

The Windows credential ACL fix is merged as #202, using the existing pinned
Craft helper and refusing inherited access for other accounts. Its Linux full
workspace tests (182), CI-default Clippy and an independent GLM review passed.
Windows/macOS jobs initially could not start because of the repository Actions
budget; the operator authorized a rerun after updating that budget. Platform
results remain pending and no Windows/macOS native GUI success is claimed here.

Product PRs #195, #196 and #197 passed their
current Share/Sign/Admin CI checks before merging into `linchpin-apps-dev`.
The full six-package Linux Share gate is tracked in #198; manual Windows/macOS
coverage of all six packages was merged separately as #201. Local workflow lint
alone is not hosted CI proof.

No installer, signed package or published release was produced. Workspace tests
and Clippy establish the tested Linux compatibility surface; they do not
establish untested platform runtime behavior. Stage 7 deployment documentation
and an actual deployment are separate work. No production-ready or all-platform
claim is made here.

## Optimized artifact identity

The release native/browser reruns passed with the following local artifacts.
The product source matches the combined CLI/app/viewer candidate at
`da70a6d906b5b43aa1b703a6370b3a2f8bf2e9b8`, including the credential fix.
The comparison of Cargo manifests/lockfile and all app, crate and service sources
reported no difference.

| Artifact | SHA-256 |
| --- | --- |
| `linchpin-share` | `a50ede076bc6d1f832913507e51eb453f8f6aaa4f939ecbef2786d0d1b370ff7` |
| `share-cli` | `04ac3f19aa32a195aca4f6cc0eab1e0e9ebb611f2418a74197494b30de184a68` |
| `share-server` | `ffee22e11afbc941046919bfe1f08610e18d0a18616e888604ec7bdf2680a620` |
| `viewer_bg.wasm` | `1f9d9c35abe6704e64db5b85518d3fed79c872b602a35bb581713e854189e801` |
| generated `viewer.js` | `97715eecc07a0fd01ed24290cd8f4bfc24631832768888346852e669f13e98ba` |

Release browser password/open observations were 0.668 s (light read-once),
0.272 s (dark reusable) and 2.150 s (mobile-sized Chromium at 6x CPU throttling).
These measurements do not dispose of the intentionally deferred phone test.
