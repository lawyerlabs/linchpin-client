# Attribution

Code is licensed under MIT OR Apache-2.0; see `LICENSE-MIT` and `LICENSE-APACHE`.
First-party files under `ee/` are not open source and are governed by `ee/LICENSE`.
The original monorepo `NOTICE` is retained to preserve inherited notices.

Linchpin Share receipt verification uses unmodified
[ring 0.17.14](https://crates.io/crates/ring/0.17.14) (Apache-2.0 AND ISC)
and [base64 0.23.1](https://crates.io/crates/base64/0.23.1)
(MIT OR Apache-2.0). See `NOTICE` for upstream licence files.

| File | Provenance | Licence / use |
| --- | --- | --- |
| `apps/firm-setup/tests/fixtures/synthetic-windows-pilot-release.json` | Synthetic Windows pilot release manifest signed locally with the dedicated pilot key, generated for this change from the six measured test image digests. Contains no credentials. | Operator-authorized synthetic test data; verifies pilot and production trust isolation. |
| `crates/share-workflow/tests/vectors/share-v1.json` | Original LinchpinShare synthetic known-answer fixture, retained unchanged from monorepo `dev` at `f01177f25`; generation/assertion is in `tests/it/main.rs`. | MIT OR Apache-2.0; envelope interoperability regression. |
| `crates/share-workflow/tests/vectors/share-v1-wire.json` | Original LinchpinShare synthetic wire fixture, retained unchanged from monorepo `dev` at `f01177f25`; assertions are in `tests/it/wire.rs`. | MIT OR Apache-2.0; strict wire validation regression. |
| `crates/share-workflow/tests/it/primitive_vectors.rs` | Original LinchpinShare test code. Numerical reference facts only (no third-party code, text or fixture files) from public specifications: [NIST CAVS 14.0 original archive](https://csrc.nist.gov/CSRC/media/Projects/Cryptographic-Algorithm-Validation-Program/documents/mac/gcmtestvectors.zip), `gcmEncryptExtIV256.rsp` (2012-08-31), first Count 0; RFC 5869 Appendix A.1; RFC 9106 section 5.3. | MIT OR Apache-2.0 for the code; published numerical conformance data; primitive conformance gate (secure-share spec §13). |

Service tests construct synthetic inputs in Rust and temporary storage. No client
documents, third-party product assets or UI toolkit source are copied into
the runtime. The Linchpin browser application documentation prototype embeds its own licensed
font. Cryptographic specifications used by the implementation are
listed in `crates/share-workflow/src/lib.rs` and the product specification.

| Dependency shipped by `auth-server` | Provenance | Licence / use |
| --- | --- | --- |
| `psl` 2.1.278 and `psl-types` 2.0.11 | Unmodified crates from https://crates.io/crates/psl and https://crates.io/crates/psl-types; versions locked in `Cargo.lock`. | MIT OR Apache-2.0; reject public-suffix RP IDs at startup. |
| `rustix` 1.1.6 | Unmodified crate from https://crates.io/crates/rustix; version locked in `Cargo.lock`. | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT; safe effective-UID checks. |
| `hmac` 0.13.0 | Unmodified crate from https://crates.io/crates/hmac; version locked in `Cargo.lock`. | MIT OR Apache-2.0; keyed hashing of login codes and CSRF values. |
| `sha2` 0.11.1 | Unmodified crate from https://crates.io/crates/sha2; version locked in `Cargo.lock`. | MIT OR Apache-2.0; SHA-256 digests for session bearer and CSRF storage. |
| `zeroize` 1.9.1 | Unmodified crate from https://crates.io/crates/zeroize; version locked in `Cargo.lock`. | MIT OR Apache-2.0; zeroizes the HMAC key when the store drops. |
| `webauthn-rs` 0.6.3 | Unmodified crate from https://crates.io/crates/webauthn-rs/0.6.3; locked in `Cargo.lock`. | MPL-2.0; WebAuthn ceremonies for the private Auth service. |
| `webauthn-rs-core` 0.6.3 | Unmodified crate from https://crates.io/crates/webauthn-rs-core/0.6.3; locked in `Cargo.lock`. | MPL-2.0; WebAuthn validation used through webauthn-rs. |
| `webauthn-rs-proto` 0.6.3 | Unmodified crate from https://crates.io/crates/webauthn-rs-proto/0.6.3; locked in `Cargo.lock`. | MPL-2.0; WebAuthn protocol types. |
| `webauthn-attestation-ca` 0.6.3 | Unmodified crate from https://crates.io/crates/webauthn-attestation-ca/0.6.3; locked in `Cargo.lock`. | MPL-2.0; transitive WebAuthn types; attestation trust-chain features are disabled. |
| `crypto-glue` 0.2.3 | Unmodified crate from https://crates.io/crates/crypto-glue/0.2.3; locked in `Cargo.lock`. | MPL-2.0; transitive cryptographic primitives used by WebAuthn. |

## `linchpin-graph` dependencies

| Dependency | Provenance | Licence / use |
| --- | --- | --- |
| `mail-parser` 0.11.9 | Unmodified crate from https://crates.io/crates/mail-parser (Stalwart Labs); version pinned `=0.11.9` in `ee/crates/graph/Cargo.toml` and locked in `Cargo.lock`. | Apache-2.0 OR MIT; `.eml` header/body/attachment parsing in `ee/crates/graph/src/email.rs`. |
| `hashify` 0.2.9 | Unmodified crate from https://crates.io/crates/hashify (Stalwart Labs); transitive dependency of `mail-parser` 0.11.9, locked in `Cargo.lock`. | Apache-2.0 OR MIT; perfect hashing used internally by `mail-parser`. |
| `sha2` 0.11.1 | Unmodified crate from https://crates.io/crates/sha2; workspace version locked in `Cargo.lock`. | MIT OR Apache-2.0; content-derived IDs and email content hashes in `linchpin-graph`. |
| `ee/crates/graph-attachments/tests/fixtures/doc.docx` | First-party synthetic fixture from `lawyerlabs/linchpin-libs` at the existing `doc-convert` pin; details and generator in `ee/crates/graph-attachments/ATTRIBUTION.md`. | MIT OR Apache-2.0; conversion test only. |

## Windows Setup logo

The Windows Setup logo is the Linchpin brand artwork supplied by the operator
from LawyerLabs internal website source (not public), commit `6e175a883aa96f0774432b4f9d96542902500d9a`,
`public/product-media/linchpin-logo.svg`. Copyright and brand rights remain
with the Linchpin owner; the operator authorized its use in Linchpin Setup.
| File | Author | Source | Permission / licence | Use |
| --- | --- | --- | --- | --- |
| `apps/firm-setup/assets/linchpin-logo.svg` | Linchpin | Operator-supplied Linchpin site artwork, commit above | Brand rights retained; operator-authorized use | Unmodified source for Setup logo |
| `apps/firm-setup/assets/linchpin-logo.rgba` | Linchpin | SVG above, rasterized at 517 × 126 with a white background using CairoSVG 2.9.1 and Pillow | Brand rights retained; operator-authorized use | Embedded in Setup |
| `assets/linchpin-icon.png` | Linchpin | Operator-supplied favicon preview, SHA-256 `2f4e406e8ca21b32040f449ae08c0c8eeef5dab1a9dbc37477a3d18812dc3957` | Brand rights retained; operator-authorized use | Unmodified source for the shared native window icon |
| `assets/linchpin-icon.rgba` | Linchpin | PNG above, decoded to 128 × 128 RGBA using Pillow | Brand rights retained; operator-authorized use | Embedded as the shared window icon in Setup, Sign, Share and Admin |

## Staff browser PWA assets

| File | Author | Source | Permission / licence | Use |
| --- | --- | --- | --- | --- |
| `services/app/assets/linchpin-favicon.svg` | Linchpin | Canonical standalone wheel copied byte-for-byte from first-party LawyerLabs internal website source (not public) `public/favicon.svg` at `b998709fe7d3707381188db1cfd1f6c4d34832a8` (2026-12-17) | Brand rights retained; operator-authorized use | Staff rail mark and browser favicon |
| `services/app/assets/icon-192.png` | Linchpin | Canonical wheel rendered from `linchpin-favicon.svg` by `services/app/assets/make-icons.py`; white background and 10% edge padding, 192 × 192 px | Brand rights retained; operator-authorized use | PWA home-screen icon |
| `services/app/assets/icon-512.png` | Linchpin | Same source and generation script, 512 × 512 px | Brand rights retained; operator-authorized use | PWA home-screen icon |

## Sign theme and design reference provenance

| File | Author | Source | Permission / licence | Use |
| --- | --- | --- | --- | --- |
| `crates/linchpin-workspace/icons/profile.svg` | Linchpin contributors | Original geometric profile icon drawn for the native workspace | MIT OR Apache-2.0, like the code | Signed-in profile control |
| `crates/linchpin-theme/assets/linchpin-theme.json` | Linchpin contributors | Original native theme configuration aligned to owner-selected `linchpin/plans/prototypes/archive/draftxspace-unified-workspace.html` semantic colour roles; initial Sign v2 inputs recorded in the inventory; dark/contrast adaptations authored here | MIT OR Apache-2.0, like the code | Linchpin Sign theme; no third-party asset copied |
| `crates/linchpin-theme/assets/linchpin-sizes.json` | Linchpin contributors | Original Craft size/type configuration aligned to the owner-selected Unified workspace; native control targets, scaling and geometry adaptations authored here | MIT OR Apache-2.0, like the code | Linchpin Sign typography, spacing and geometry |
| `assets/browser-tokens.css` | Linchpin contributors | Original browser token stylesheet extracted from `services/app/assets/shell.css`; colour, size and type values mirror the existing Linchpin theme and sizes JSON roles | MIT OR Apache-2.0, like the code | Shared in-process stylesheet source for staff web, Auth and the recipient viewer |
| Dependency-embedded `craft-ui-contract/fonts/inter/Inter-Regular.ttf` and `Inter-SemiBold.ttf` (no font files copied into Sign) | The Inter Project Authors | Existing Craft default font stack at `storytold/craft-libs` revision `21804e1e7e523b7d17d6ad6b80d401eee3e14320`, `crates/ui-contract/fonts/inter/`; upstream provenance: craft-fonts Inter 4.001, git-9221beed3 | OFL-1.1; see upstream OFL.txt and existing `assets/fonts/OFL-Inter.txt` | Native regular/semibold interface roles through Craft's supplied definitions |
| `linchpin/plans/prototypes/archive/draftxspace-unified-workspace.html` | DraftXSpace project | Owner-selected first-party `docs/prototypes/unified-drafting-workspace.html` at `d2f2bb1d62b2d9965abdeb50d933160dcc1a2663`; exact SHA-256 and source recorded in the prototype index | Owner-authorized first-party design archive for private documentation | Layout reference only; no production code, icon set or AI/package policy adoption |
| `linchpin/plans/prototypes/archive/linchpin-sign-full-task.html` | Linchpin contributors | Original full-task composition study, authored here from the existing first-party Linchpin/Unified design values; original embedded geometric SVGs and synthetic Example data | MIT OR Apache-2.0, like the code | Offline design artifact only; no production JavaScript, third-party asset or network integration |

## Approved Geist workspace study

| File | Author | Source | Licence / boundary | Use |
| --- | --- | --- | --- | --- |
| `linchpin/plans/prototypes/current/linchpin-workspace-geist.html` | Linchpin contributors | Original synthetic concept approved by owner; original geometric SVG symbols and illustrative document wording; source hashes recorded in font-provenance.json | MIT OR Apache-2.0, like the code | Authoritative visual study; not native app code or product capability proof |
| `linchpin/plans/prototypes/current/workspace.png` | Linchpin contributors | Chromium capture of this original synthetic HTML, 1440x960; paired workspace.accessibility.txt | MIT OR Apache-2.0, like the code | Reviewed desktop browser reference |
| `linchpin/plans/prototypes/current/workspace.accessibility.txt` | Linchpin contributors | Browser accessibility snapshot paired with workspace.png | MIT OR Apache-2.0, like the code | Evidence of browser-study semantics, not screen-reader/native qualification |
| `linchpin/plans/prototypes/current/fonts/Geist-Regular.woff2` | The Geist Project Authors | vercel/geist-font d07fbc10040381664adb11ca590ba9402ee1914c, fonts/Geist/webfonts/; pinned URL/hash in font-provenance.json | OFL-1.1; unmodified; OFL-Geist.txt and LICENSE-Geist.txt retained | Optional fetched font, ignored cache only; no committed font binary |
| `linchpin/plans/prototypes/current/fonts/Geist-Medium.woff2` | The Geist Project Authors | Same pinned original source; exact hash in font-provenance.json | OFL-1.1; unmodified | Optional fetched font, ignored cache only |
| `linchpin/plans/prototypes/current/fonts/Geist-SemiBold.woff2` | The Geist Project Authors | Same pinned original source; exact hash in font-provenance.json | OFL-1.1; unmodified | Optional fetched font, ignored cache only |

Archived first-party study snapshots (HTML bytes unchanged; checksums and original selection context retained in the archive index):

| File | Author | Source | Permission / boundary | Use |
| --- | --- | --- | --- | --- |
| `linchpin/plans/prototypes/archive/linchpin-sign-workspace-v2.html` | Linchpin contributors | Existing first-party Sign study; original SHA-256 in archive/snapshot-sha256.json | Existing first-party documentation permissions, unchanged | Archived signing journey evidence; superseded visual treatment |
| `linchpin/plans/prototypes/archive/draftxspace-balanced-package.html` | DraftXSpace project | Existing owner-selected package-ux-balanced.html snapshot; provenance in archive/README.md | Owner-authorized first-party private design archive | Historical controls/layout study |
| `linchpin/plans/prototypes/archive/draftxspace-review-and-export.html` | DraftXSpace project | Existing owner-selected package-ux-redesign.html snapshot; provenance in archive/README.md | Owner-authorized first-party private design archive | Historical review/action study |
| `linchpin/plans/prototypes/archive/accounting-ai-panel.html` | Accounting project | Existing owner-selected ai-panel.html snapshot; provenance in archive/README.md | Owner-authorized first-party private design archive | Historical rail/panel inspiration only |

## Committed Geist interface fonts

| Asset | Author | Source | Licence | Use |
| --- | --- | --- | --- | --- |
| `crates/linchpin-theme/fonts/Geist-Regular.ttf` | The Geist Project Authors | vercel/geist-font commit d07fbc10040381664adb11ca590ba9402ee1914c, fonts/Geist/ttf/Geist-Regular.ttf; exact source/hash in crates/linchpin-theme/geist-fonts.json | OFL-1.1; unmodified; notices in crates/linchpin-theme/licences/ | Committed and embedded in native apps via include_bytes!; inserted at front of Craft proportional stack |
| `crates/linchpin-theme/fonts/Geist-SemiBold.ttf` | The Geist Project Authors | Same pinned commit, fonts/Geist/ttf/Geist-SemiBold.ttf; exact source/hash in crates/linchpin-theme/geist-fonts.json | OFL-1.1; unmodified; notices in crates/linchpin-theme/licences/ | Committed and embedded; inserted at front of Craft semibold stack |
| `services/app/assets/fonts/Geist-Regular.woff2` | The Geist Project Authors | Same pinned commit, fonts/Geist/webfonts/Geist-Regular.woff2; exact source/hash in linchpin/plans/prototypes/current/font-provenance.json | OFL-1.1; unmodified; notices in crates/linchpin-theme/licences/ | Committed and served by Linchpin browser application at /app/fonts/Geist-Regular.woff2 |
| `services/app/assets/fonts/Geist-Medium.woff2` | The Geist Project Authors | Same pinned commit, fonts/Geist/webfonts/Geist-Medium.woff2; exact source/hash in linchpin/plans/prototypes/current/font-provenance.json | OFL-1.1; unmodified; notices in crates/linchpin-theme/licences/ | Committed and served by Linchpin browser application at /app/fonts/Geist-Medium.woff2 |
| `services/app/assets/fonts/Geist-SemiBold.woff2` | The Geist Project Authors | Same pinned commit, fonts/Geist/webfonts/Geist-SemiBold.woff2; exact source/hash in linchpin/plans/prototypes/current/font-provenance.json | OFL-1.1; unmodified; notices in crates/linchpin-theme/licences/ | Committed and served by Linchpin browser application at /app/fonts/Geist-SemiBold.woff2 |

## Geist native verification captures

| File | Author | Source | Licence | Use |
| --- | --- | --- | --- | --- |
| `linchpin/docs/ui-foundation/evidence/geist-native/admin-dark-150.accessibility.txt` | Linchpin contributors | Native Linux proof of this change with generated synthetic PDF/recipient or Admin fixture; paired capture/tree and run paths in geist-native-verification.md | MIT OR Apache-2.0, like the code | Native implementation evidence; no real client/account data |
| `linchpin/docs/ui-foundation/evidence/geist-native/admin-dark-150.png` | Linchpin contributors | Native Linux proof of this change with generated synthetic PDF/recipient or Admin fixture; paired capture/tree and run paths in geist-native-verification.md | MIT OR Apache-2.0, like the code | Native implementation evidence; no real client/account data |
| `linchpin/docs/ui-foundation/evidence/geist-native/sign-dark-2x.accessibility.json` | Linchpin contributors | Native Linux proof of this change with generated synthetic PDF/recipient or Admin fixture; paired capture/tree and run paths in geist-native-verification.md | MIT OR Apache-2.0, like the code | Native implementation evidence; no real client/account data |
| `linchpin/docs/ui-foundation/evidence/geist-native/sign-dark-2x.png` | Linchpin contributors | Native Linux proof of this change with generated synthetic PDF/recipient or Admin fixture; paired capture/tree and run paths in geist-native-verification.md | MIT OR Apache-2.0, like the code | Native implementation evidence; no real client/account data |
| `linchpin/docs/ui-foundation/evidence/geist-native/sign-light.accessibility.json` | Linchpin contributors | Native Linux proof of this change with generated synthetic PDF/recipient or Admin fixture; paired capture/tree and run paths in geist-native-verification.md | MIT OR Apache-2.0, like the code | Native implementation evidence; no real client/account data |
| `linchpin/docs/ui-foundation/evidence/geist-native/sign-light.png` | Linchpin contributors | Native Linux proof of this change with generated synthetic PDF/recipient or Admin fixture; paired capture/tree and run paths in geist-native-verification.md | MIT OR Apache-2.0, like the code | Native implementation evidence; no real client/account data |

## Unapproved workspace direction studies

| File | Author | Source | Licence / boundary | Use |
| --- | --- | --- | --- | --- |
| `linchpin/plans/prototypes/explorations/workspace-directions/{index.html,study.html,study.css,study.js}` | Linchpin contributors | Original synthetic Document-first, Guided-preparation and Review-first studies; original inline geometric SVG icons authored in study.js | MIT OR Apache-2.0, like the code | Offline design proposals only; no native toolkit or product capability claim |
| `linchpin/plans/prototypes/explorations/workspace-directions/fonts/Geist-{Regular,Medium,SemiBold}.woff2` | The Geist Project Authors | Same original vercel/geist-font commit and verified hashes recorded in `linchpin/plans/prototypes/current/font-provenance.json`; notices retained there | OFL-1.1, unmodified; ignored cache only | Optional study font inputs; no font binary committed |
| `linchpin/plans/prototypes/explorations/workspace-refined/{index.html,workspace.css,workspace.js}` | Linchpin contributors | Original consolidated responsive workspace study, synthetic state/copy and original first-party geometric SVGs retained from the direction studies | MIT OR Apache-2.0, like the code | Design candidate only; no product renderer, file persistence, provider, account or service capability claim; uses the previously recorded optional Geist study-font cache |

## Sign synthetic preview evidence

| File | Provenance | Licence / use |
| --- | --- | --- |
| `apps/sign/tests/it/fixtures.rs` | Original deterministic PDF generators ported from this repository's isolated preview investigation; asymmetric geometric markers, synthetic text, scans and vector content | MIT OR Apache-2.0; preview regression fixtures |
| `apps/sign/examples/preview_probe.rs` | Original deterministic PDF generator using the same first-party marker design as the preview fixtures; no external files or product assets | MIT OR Apache-2.0; local preview screenshot and accessibility evidence |

| Dependency | Provenance | Licence / use |
| --- | --- | --- |
| Native Sign `craft-pdf` raster stack | Existing `storytold/craft-libs` revision `21804e1e7e523b7d17d6ad6b80d401eee3e14320` and original crate releases pinned in `Cargo.lock`; per-package source/licence inventory in `docs/dependencies/sign-preview.md` | MIT, Apache-2.0 and BSD-3-Clause expressions as listed; unmodified dependency code for native PDF preview, no copied provider source or font file |

## Sign synthetic placement contract

| File | Provenance | Licence / use |
| --- | --- | --- |
| `linchpin/contracts/sign/native-placement-fields.json` | Original synthetic recipient-index and field-coordinate rows generated by `scripts/sign-placement-fixture.py`; matching two-page geometry is built from the first-party PDF generators in the Rust and Go tests | MIT OR Apache-2.0; cross-language placement contract, no client or provider data |
| `scripts/sign-placement-fixture.py` | Original standard-library-only generator authored in this repository | MIT OR Apache-2.0; reproducible fixture generation |

## Native Sign development submission

| Dependency or fixture | Provenance | Licence / use |
| --- | --- | --- |
| Native Sign `ureq`, `base64`, `getrandom`, `zeroize` | Original unmodified crate releases already locked in this workspace; exact versions and licence inventory in `docs/dependencies/sign-submission.md` | MIT OR Apache-2.0 expressions; loopback transport, encoding, OS randomness and credential-memory cleanup |
| `apps/sign/examples/native_submit_probe.rs` | Original synthetic first-party evidence harness using this repository's generated PDFs and fictional `example.test` recipients; generated credentials remain outside Git | MIT OR Apache-2.0; no third-party provider source, private documents or live invitations |

## Consolidated native workspace evidence

| File | Author | Source | Licence / use |
| --- | --- | --- | --- |
| `linchpin/docs/ui-foundation/evidence/responsive-native/sign-wide-light.png` | Linchpin contributors | Native Linux capture of this implementation with an original synthetic PDF/recipient or synthetic Admin fixture; matching tree and verification record retained | MIT OR Apache-2.0; implementation evidence, no client/account data |
| `linchpin/docs/ui-foundation/evidence/responsive-native/sign-wide-light.accessibility.json` | Linchpin contributors | Native Linux capture of this implementation with an original synthetic PDF/recipient or synthetic Admin fixture; matching tree and verification record retained | MIT OR Apache-2.0; implementation evidence, no client/account data |
| `linchpin/docs/ui-foundation/evidence/responsive-native/sign-wide-dark.png` | Linchpin contributors | Native Linux capture of this implementation with an original synthetic PDF/recipient or synthetic Admin fixture; matching tree and verification record retained | MIT OR Apache-2.0; implementation evidence, no client/account data |
| `linchpin/docs/ui-foundation/evidence/responsive-native/sign-wide-dark.accessibility.json` | Linchpin contributors | Native Linux capture of this implementation with an original synthetic PDF/recipient or synthetic Admin fixture; matching tree and verification record retained | MIT OR Apache-2.0; implementation evidence, no client/account data |
| `linchpin/docs/ui-foundation/evidence/responsive-native/sign-prepare-light.png` | Linchpin contributors | Native Linux capture of this implementation with an original synthetic PDF/recipient or synthetic Admin fixture; matching tree and verification record retained | MIT OR Apache-2.0; implementation evidence, no client/account data |
| `linchpin/docs/ui-foundation/evidence/responsive-native/sign-prepare-light.accessibility.json` | Linchpin contributors | Native Linux capture of this implementation with an original synthetic PDF/recipient or synthetic Admin fixture; matching tree and verification record retained | MIT OR Apache-2.0; implementation evidence, no client/account data |
| `linchpin/docs/ui-foundation/evidence/responsive-native/sign-prepare-dark-150.png` | Linchpin contributors | Native Linux capture of this implementation with an original synthetic PDF/recipient or synthetic Admin fixture; matching tree and verification record retained | MIT OR Apache-2.0; implementation evidence, no client/account data |
| `linchpin/docs/ui-foundation/evidence/responsive-native/sign-prepare-dark-150.accessibility.json` | Linchpin contributors | Native Linux capture of this implementation with an original synthetic PDF/recipient or synthetic Admin fixture; matching tree and verification record retained | MIT OR Apache-2.0; implementation evidence, no client/account data |
| `linchpin/docs/ui-foundation/evidence/responsive-native/sign-review-light.png` | Linchpin contributors | Native Linux capture of this implementation with an original synthetic PDF/recipient or synthetic Admin fixture; matching tree and verification record retained | MIT OR Apache-2.0; implementation evidence, no client/account data |
| `linchpin/docs/ui-foundation/evidence/responsive-native/sign-review-light.accessibility.json` | Linchpin contributors | Native Linux capture of this implementation with an original synthetic PDF/recipient or synthetic Admin fixture; matching tree and verification record retained | MIT OR Apache-2.0; implementation evidence, no client/account data |
| `linchpin/docs/ui-foundation/evidence/responsive-native/sign-save-failure-dark-150.png` | Linchpin contributors | Native Linux capture of this implementation with an original synthetic PDF/recipient or synthetic Admin fixture; matching tree and verification record retained | MIT OR Apache-2.0; implementation evidence, no client/account data |
| `linchpin/docs/ui-foundation/evidence/responsive-native/sign-save-failure-dark-150.accessibility.json` | Linchpin contributors | Native Linux capture of this implementation with an original synthetic PDF/recipient or synthetic Admin fixture; matching tree and verification record retained | MIT OR Apache-2.0; implementation evidence, no client/account data |
| `linchpin/docs/ui-foundation/evidence/responsive-native/admin-wide-light.png` | Linchpin contributors | Native Linux capture of this implementation with an original synthetic PDF/recipient or synthetic Admin fixture; matching tree and verification record retained | MIT OR Apache-2.0; implementation evidence, no client/account data |
| `linchpin/docs/ui-foundation/evidence/responsive-native/admin-wide-light.accessibility.txt` | Linchpin contributors | Native Linux capture of this implementation with an original synthetic PDF/recipient or synthetic Admin fixture; matching tree and verification record retained | MIT OR Apache-2.0; implementation evidence, no client/account data |
| `linchpin/docs/ui-foundation/evidence/responsive-native/admin-task-dark-150.png` | Linchpin contributors | Native Linux capture of this implementation with an original synthetic PDF/recipient or synthetic Admin fixture; matching tree and verification record retained | MIT OR Apache-2.0; implementation evidence, no client/account data |
| `linchpin/docs/ui-foundation/evidence/responsive-native/admin-task-dark-150.accessibility.txt` | Linchpin contributors | Native Linux capture of this implementation with an original synthetic PDF/recipient or synthetic Admin fixture; matching tree and verification record retained | MIT OR Apache-2.0; implementation evidence, no client/account data |
| `linchpin/docs/ui-foundation/evidence/responsive-native/admin-evidence-light.png` | Linchpin contributors | Native Linux capture of this implementation with an original synthetic PDF/recipient or synthetic Admin fixture; matching tree and verification record retained | MIT OR Apache-2.0; implementation evidence, no client/account data |
| `linchpin/docs/ui-foundation/evidence/responsive-native/admin-evidence-light.accessibility.txt` | Linchpin contributors | Native Linux capture of this implementation with an original synthetic PDF/recipient or synthetic Admin fixture; matching tree and verification record retained | MIT OR Apache-2.0; implementation evidence, no client/account data |

## Native staff identity (#186)

| Dependency / artifact | Source | Licence / use |
| --- | --- | --- |
| `zbus` 5.19.0 | Unmodified crates.io release, pinned in `Cargo.lock`; https://crates.io/crates/zbus | MIT; native identity protocol, protected storage or vetted cryptography |
| `ureq` 3.5.0 | Unmodified crates.io release, pinned in `Cargo.lock`; https://crates.io/crates/ureq | MIT OR Apache-2.0; native identity protocol, protected storage or vetted cryptography |
| `ureq` 3.5.0 in the graph evaluator | Unmodified crates.io release, pinned in `ee/crates/graph/eval/Cargo.lock`; https://crates.io/crates/ureq | MIT OR Apache-2.0; synthetic loopback model transport |
| `subtle` 2.6.1 | Unmodified crates.io release, pinned in `Cargo.lock`; https://crates.io/crates/subtle | BSD-3-Clause; native identity protocol, protected storage or vetted cryptography |
| `aes-gcm` 0.11.1 | Unmodified crates.io release, pinned in `Cargo.lock`; https://crates.io/crates/aes-gcm | Apache-2.0 OR MIT; native identity protocol, protected storage or vetted cryptography |
| `hkdf` 0.13.0 | Unmodified crates.io release, pinned in `Cargo.lock`; https://crates.io/crates/hkdf | MIT OR Apache-2.0; native identity protocol, protected storage or vetted cryptography |
| `base64` 0.23.1 | Unmodified crates.io release, pinned in `Cargo.lock`; https://crates.io/crates/base64 | MIT OR Apache-2.0; native identity protocol, protected storage, vetted cryptography and graph MIME transfer decoding |
| `url` 2.5.8 | Unmodified crates.io release, pinned in `Cargo.lock`; https://crates.io/crates/url | MIT OR Apache-2.0; native identity protocol, protected storage or vetted cryptography |
| `apps/sign/examples/auth_probe.rs` | Original project-owned synthetic proof host using the actual Sign app and native account API; authored through operator-authorized Combo Opus and reviewed/fixed by the parent | MIT OR Apache-2.0; no provider/client data |
| `docs/dependencies/auth-native.json` | Original locked Linux dependency inventory generated from Cargo metadata for this change | MIT OR Apache-2.0; versions, sources and licence expressions only |
| `docs/progress/auth-186-native.json` | Original synthetic Linux native sign-in rehearsal; fake mail, owned TLS CA, isolated keyring and synthetic identities only | MIT OR Apache-2.0 |
| `docs/progress/auth-186-browser-regressions.json` | Original project-owned synthetic HTTPS email/admin/passkey regression results for the native identity change | MIT OR Apache-2.0 |

## Share recipient-link QR code (#405)

| Dependency / artifact | Source | Licence / use |
| --- | --- | --- |
| `qrcode` 0.15.0 (default features off) | Unmodified crates.io release, pinned in `Cargo.lock`; https://crates.io/crates/qrcode | MIT OR Apache-2.0 (copyright 2016 kennytm); draws the recipient-link QR code in the browser Share module; no transitive dependencies |

## Plan and usage entitlement verification (#247)

| Fixture | Provenance | Licence |
|---|---|---|
| `linchpin/contracts/firm-apps/fixtures/entitlement-receipt-vectors-v1.json` | Original synthetic LP1 receipts and a synthetic Ed25519 public key, generated for Go/Rust interoperability tests. | MIT OR Apache-2.0 |

## Per-module entitlements (ADR 0019)

| Fixture | Provenance | Licence |
|---|---|---|
| `linchpin/contracts/firm-apps/fixtures/entitlement-receipt-vectors-lm1.json` | Original synthetic LM1 per-module receipts and synthetic Ed25519 public keys, generated for Go/Rust interoperability tests. | MIT OR Apache-2.0 |
| `linchpin/contracts/firm-apps/fixtures/plan-modules-vectors-v1.json` | Original synthetic capability-gated plan `modules` response vectors; no keys, tokens or secrets. | MIT OR Apache-2.0 |

## Sign workspace adoption evidence (#260)

| File | Title / author | Source and creation | Licence / use |
| --- | --- | --- | --- |
| `apps/sign/evidence/workspace-260/dark-1050x760-zoom1.png` | Sign dark-1050x760-zoom1 native capture; Linchpin contributors | Generated by this repository’s `apps/sign/examples/preview_probe.rs` at source-equivalent published Sign commit `da7ab0bde`; original synthetic PDF, Linux/Xvfb/software Vulkan; SHA-256 `0a3d759b5e69dc03fbc041f4c0a62e3ab2305833d7a8388470ea1d9cf49ff30e`. | MIT OR Apache-2.0; review evidence, no client/account data. |
| `apps/sign/evidence/workspace-260/dark-1050x760-zoom1.json` | Sign dark-1050x760-zoom1 finalized accessibility tree; Linchpin contributors | Generated by this repository’s `apps/sign/examples/preview_probe.rs` at source-equivalent published Sign commit `da7ab0bde`; original synthetic PDF, Linux/Xvfb/software Vulkan; SHA-256 `a8eda5fd7aa56ce99116175bced8d517a9239058ba739245fbdb67b104c5d2eb`. | MIT OR Apache-2.0; review evidence, no client/account data. |
| `apps/sign/evidence/workspace-260/dark-1050x760-zoom1p5.png` | Sign dark-1050x760-zoom1p5 native capture; Linchpin contributors | Generated by this repository’s `apps/sign/examples/preview_probe.rs` at source-equivalent published Sign commit `da7ab0bde`; original synthetic PDF, Linux/Xvfb/software Vulkan; SHA-256 `632407251fd9841750d4d0a0e5ab3f63974c69733fc7838b2523531fd832aecf`. | MIT OR Apache-2.0; review evidence, no client/account data. |
| `apps/sign/evidence/workspace-260/dark-1050x760-zoom1p5.json` | Sign dark-1050x760-zoom1p5 finalized accessibility tree; Linchpin contributors | Generated by this repository’s `apps/sign/examples/preview_probe.rs` at source-equivalent published Sign commit `da7ab0bde`; original synthetic PDF, Linux/Xvfb/software Vulkan; SHA-256 `eb6c38c8cb1045fea6d9cc946c65f217177d328ca35390be1409edb2df840b19`. | MIT OR Apache-2.0; review evidence, no client/account data. |
| `apps/sign/evidence/workspace-260/dark-1600x1000-zoom1.png` | Sign dark-1600x1000-zoom1 native capture; Linchpin contributors | Generated by this repository’s `apps/sign/examples/preview_probe.rs` at source-equivalent published Sign commit `da7ab0bde`; original synthetic PDF, Linux/Xvfb/software Vulkan; SHA-256 `c79f5fa27af7b51c5dee02ee036e733cd6828c09d15c8f28fb694631736aec2f`. | MIT OR Apache-2.0; review evidence, no client/account data. |
| `apps/sign/evidence/workspace-260/dark-1600x1000-zoom1.json` | Sign dark-1600x1000-zoom1 finalized accessibility tree; Linchpin contributors | Generated by this repository’s `apps/sign/examples/preview_probe.rs` at source-equivalent published Sign commit `da7ab0bde`; original synthetic PDF, Linux/Xvfb/software Vulkan; SHA-256 `79ee353036b5d553d8129eada679a1d07a383740a0921bbb48afe7f5ece76f11`. | MIT OR Apache-2.0; review evidence, no client/account data. |
| `apps/sign/evidence/workspace-260/dark-1600x1000-zoom1p5.png` | Sign dark-1600x1000-zoom1p5 native capture; Linchpin contributors | Generated by this repository’s `apps/sign/examples/preview_probe.rs` at source-equivalent published Sign commit `da7ab0bde`; original synthetic PDF, Linux/Xvfb/software Vulkan; SHA-256 `99193ff2b7654372d7817878f02dbc4ffc8ce9cf250e5e34b1f7c5134e949eb9`. | MIT OR Apache-2.0; review evidence, no client/account data. |
| `apps/sign/evidence/workspace-260/dark-1600x1000-zoom1p5.json` | Sign dark-1600x1000-zoom1p5 finalized accessibility tree; Linchpin contributors | Generated by this repository’s `apps/sign/examples/preview_probe.rs` at source-equivalent published Sign commit `da7ab0bde`; original synthetic PDF, Linux/Xvfb/software Vulkan; SHA-256 `1c2853561bccbcdae63085d7c3c5741cc06b82b11953c4f15799ab1228fb7641`. | MIT OR Apache-2.0; review evidence, no client/account data. |
| `apps/sign/evidence/workspace-260/dark-390x650-zoom1.png` | Sign dark-390x650-zoom1 native capture; Linchpin contributors | Generated by this repository’s `apps/sign/examples/preview_probe.rs` at source-equivalent published Sign commit `da7ab0bde`; original synthetic PDF, Linux/Xvfb/software Vulkan; SHA-256 `a171f285b7374b07bb4a12a0f902d8b275161bbdb9b479e90038895cc23e5b4f`. | MIT OR Apache-2.0; review evidence, no client/account data. |
| `apps/sign/evidence/workspace-260/dark-390x650-zoom1.json` | Sign dark-390x650-zoom1 finalized accessibility tree; Linchpin contributors | Generated by this repository’s `apps/sign/examples/preview_probe.rs` at source-equivalent published Sign commit `da7ab0bde`; original synthetic PDF, Linux/Xvfb/software Vulkan; SHA-256 `077d84da1709e9b43b6cb0a03ca312155eaa9a4f7978497463b8df65ab110d81`. | MIT OR Apache-2.0; review evidence, no client/account data. |
| `apps/sign/evidence/workspace-260/dark-390x650-zoom1p5.png` | Sign dark-390x650-zoom1p5 native capture; Linchpin contributors | Generated by this repository’s `apps/sign/examples/preview_probe.rs` at source-equivalent published Sign commit `da7ab0bde`; original synthetic PDF, Linux/Xvfb/software Vulkan; SHA-256 `31aa12e9242adc70ce62b8330f25256a55db3f9b3ad919047b5a1d92a2f2a0bb`. | MIT OR Apache-2.0; review evidence, no client/account data. |
| `apps/sign/evidence/workspace-260/dark-390x650-zoom1p5.json` | Sign dark-390x650-zoom1p5 finalized accessibility tree; Linchpin contributors | Generated by this repository’s `apps/sign/examples/preview_probe.rs` at source-equivalent published Sign commit `da7ab0bde`; original synthetic PDF, Linux/Xvfb/software Vulkan; SHA-256 `949771dcdaca23e85a142865a76199883c83aec7d5db61c89d5e945dedc8e00a`. | MIT OR Apache-2.0; review evidence, no client/account data. |
| `apps/sign/evidence/workspace-260/dark-keyboard.png` | Sign dark-keyboard native capture; Linchpin contributors | Generated by this repository’s `apps/sign/examples/preview_probe.rs` at source-equivalent published Sign commit `da7ab0bde`; original synthetic PDF, Linux/Xvfb/software Vulkan; SHA-256 `dab10a54fae0f0e0a427a64a7a3b0e11c29d622cc743c879e0afea5b5a09a562`. | MIT OR Apache-2.0; review evidence, no client/account data. |
| `apps/sign/evidence/workspace-260/dark-keyboard.json` | Sign dark-keyboard finalized accessibility tree; Linchpin contributors | Generated by this repository’s `apps/sign/examples/preview_probe.rs` at source-equivalent published Sign commit `da7ab0bde`; original synthetic PDF, Linux/Xvfb/software Vulkan; SHA-256 `eff9331535cf662f25dc63644f094302e6b20f3d497c1401d3f6d9babe4aec15`. | MIT OR Apache-2.0; review evidence, no client/account data. |
| `apps/sign/evidence/workspace-260/dark-mobile-focus-settled.png` | Sign dark-mobile-focus-settled native capture; Linchpin contributors | Generated by this repository’s `apps/sign/examples/preview_probe.rs` at source-equivalent published Sign commit `da7ab0bde`; original synthetic PDF, Linux/Xvfb/software Vulkan; SHA-256 `3de32b91a1d3b174a099b69d9beec1d4d5b59a1107efc88f370b8bb30b1a1f51`. | MIT OR Apache-2.0; review evidence, no client/account data. |
| `apps/sign/evidence/workspace-260/dark-mobile-focus-settled.json` | Sign dark-mobile-focus-settled finalized accessibility tree; Linchpin contributors | Generated by this repository’s `apps/sign/examples/preview_probe.rs` at source-equivalent published Sign commit `da7ab0bde`; original synthetic PDF, Linux/Xvfb/software Vulkan; SHA-256 `744966a1fd5779941c15ee388c54196d42bd05fa7f938eda1e54aca260915381`. | MIT OR Apache-2.0; review evidence, no client/account data. |
| `apps/sign/evidence/workspace-260/dark-placement-verified.png` | Sign dark-placement-verified native capture; Linchpin contributors | Generated by this repository’s `apps/sign/examples/preview_probe.rs` at source-equivalent published Sign commit `da7ab0bde`; original synthetic PDF, Linux/Xvfb/software Vulkan; SHA-256 `fb09eb43e97098187fdf7a700b5c4c27b613ec2573e8d9ace3959801d2082c15`. | MIT OR Apache-2.0; review evidence, no client/account data. |
| `apps/sign/evidence/workspace-260/dark-placement-verified.json` | Sign dark-placement-verified finalized accessibility tree; Linchpin contributors | Generated by this repository’s `apps/sign/examples/preview_probe.rs` at source-equivalent published Sign commit `da7ab0bde`; original synthetic PDF, Linux/Xvfb/software Vulkan; SHA-256 `4c41127f1ce585007ac9c92a1c08030a27738e3df809ca7f95a4a7ece8605b8b`. | MIT OR Apache-2.0; review evidence, no client/account data. |
| `apps/sign/evidence/workspace-260/light-1600x1000-zoom1.png` | Sign light-1600x1000-zoom1 native capture; Linchpin contributors | Generated by this repository’s `apps/sign/examples/preview_probe.rs` at source-equivalent published Sign commit `da7ab0bde`; original synthetic PDF, Linux/Xvfb/software Vulkan; SHA-256 `437b0fe3afa872229026ac4ed46d0759e4d0c64618f43483bdb2382d6d6d6fda`. | MIT OR Apache-2.0; review evidence, no client/account data. |
| `apps/sign/evidence/workspace-260/light-1600x1000-zoom1.json` | Sign light-1600x1000-zoom1 finalized accessibility tree; Linchpin contributors | Generated by this repository’s `apps/sign/examples/preview_probe.rs` at source-equivalent published Sign commit `da7ab0bde`; original synthetic PDF, Linux/Xvfb/software Vulkan; SHA-256 `de47b0eee689944b2e8644996bd3d960e5b6d634df2e69a19d3ea13e2fb8d119`. | MIT OR Apache-2.0; review evidence, no client/account data. |


## Linchpin web workspace design prototype

## SMTP mail transport (#375)

| Dependency / artifact | Source | Licence / use |
| --- | --- | --- |
| `rustls` 0.23.46, `rustls-platform-verifier` 0.7.1 | Unmodified crates.io releases already pinned in `Cargo.lock`; https://crates.io/crates/rustls | Apache-2.0 OR ISC OR MIT, MIT OR Apache-2.0; SMTP TLS and OS certificate verification in `linchpin-sendmail` |
| `rcgen` 0.14.12 (dev only), with `yasna`, `x509-parser`, `oid-registry`, `num-bigint`, `num-integer`, `data-encoding`, `lazy_static`, `pem` | Unmodified crates.io releases pinned in `Cargo.lock`; https://crates.io/crates/rcgen | MIT OR Apache-2.0 (data-encoding, pem: MIT); test-only certificates for the loopback SMTP stub, not shipped |

| Asset | Provenance | Licence / use |
| --- | --- | --- |
| Geist Sans Variable embedded in `linchpin/plans/prototypes/current/staff-web-workspace.html` | Vercel Geist 1.10.0 original release, unmodified WOFF2. See the [asset record](linchpin/plans/prototypes/current/staff-web-workspace-provenance.md) for the source, hash and licence notice. | OFL-1.1, offline design snapshot only. |
| Inline SVG icons, synthetic document text and two embedded page thumbnails in the same HTML | Original Linchpin prototype work. See the [asset record](linchpin/plans/prototypes/current/staff-web-workspace-provenance.md) for generation details and hashes. | Repository licence, synthetic design evidence. |
