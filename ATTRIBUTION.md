# Attribution

Code is licensed under MIT OR Apache-2.0; see `LICENSE-MIT` and `LICENSE-APACHE`.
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
the runtime. The Linchpin Web documentation prototype embeds its own licensed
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

## Windows Setup logo

The Windows Setup logo is the Linchpin brand artwork supplied by the operator
from `lawyerlabs/linchpinpractice`, commit `6e175a883aa96f0774432b4f9d96542902500d9a`,
`public/product-media/linchpin-logo.svg`. Copyright and brand rights remain
with the Linchpin owner; the operator authorized its use in Linchpin Setup.
| File | Author | Source | Permission / licence | Use |
| --- | --- | --- | --- | --- |
| `apps/firm-setup/assets/linchpin-logo.svg` | Linchpin | Operator-supplied Linchpin site artwork, commit above | Brand rights retained; operator-authorized use | Unmodified source for Setup logo |
| `apps/firm-setup/assets/linchpin-logo.rgba` | Linchpin | SVG above, rasterized at 517 × 126 with a white background using CairoSVG 2.9.1 and Pillow | Brand rights retained; operator-authorized use | Embedded in Setup |
| `apps/firm-setup/assets/linchpin-icon.png` | Linchpin | Operator-supplied favicon preview, SHA-256 `2f4e406e8ca21b32040f449ae08c0c8eeef5dab1a9dbc37477a3d18812dc3957` | Brand rights retained; operator-authorized use | Unmodified source for Setup window icon |
| `apps/firm-setup/assets/linchpin-icon.rgba` | Linchpin | PNG above, decoded to 128 × 128 RGBA using Pillow | Brand rights retained; operator-authorized use | Embedded as Setup window icon |

## Staff browser PWA assets

| File | Author | Source | Permission / licence | Use |
| --- | --- | --- | --- | --- |
| `services/linchpin-web/assets/icon-192.png` | Linchpin contributors | Original geometric mark — white "L" letterform drawn with Pillow rectangles on `#1a1a1a`; generated by `services/linchpin-web/assets/make-icons.py` at PR #291 | MIT OR Apache-2.0, like the code | PWA home-screen icon |
| `services/linchpin-web/assets/icon-512.png` | Linchpin contributors | Same generation script, 512 × 512 px | MIT OR Apache-2.0, like the code | PWA maskable icon |

## Sign theme and design reference provenance

| File | Author | Source | Permission / licence | Use |
| --- | --- | --- | --- | --- |
| `crates/linchpin-workspace/icons/profile.svg` | Linchpin contributors | Original geometric profile icon drawn for the native workspace | MIT OR Apache-2.0, like the code | Signed-in profile control |
| `crates/linchpin-theme/assets/linchpin-theme.json` | Linchpin contributors | Original native theme configuration aligned to owner-selected first-party Unified workspace semantic colour roles; initial Sign v2 inputs recorded in the inventory; dark/contrast adaptations authored here | MIT OR Apache-2.0, like the code | Linchpin Sign theme; no third-party asset copied |
| `crates/linchpin-theme/assets/linchpin-sizes.json` | Linchpin contributors | Original Craft size/type configuration aligned to the owner-selected Unified workspace; native control targets, scaling and geometry adaptations authored here | MIT OR Apache-2.0, like the code | Linchpin Sign typography, spacing and geometry |
| Dependency-embedded `craft-ui-contract/fonts/inter/Inter-Regular.ttf` and `Inter-SemiBold.ttf` (no font files copied into Sign) | The Inter Project Authors | Existing Craft default font stack at `storytold/craft-libs` revision `21804e1e7e523b7d17d6ad6b80d401eee3e14320`, `crates/ui-contract/fonts/inter/`; upstream provenance: craft-fonts Inter 4.001, git-9221beed3 | OFL-1.1; see upstream OFL.txt and existing `assets/fonts/OFL-Inter.txt` | Native regular/semibold interface roles through Craft's supplied definitions |

## Committed Geist interface fonts

| Asset | Author | Source | Licence | Use |
| --- | --- | --- | --- | --- |
| `crates/linchpin-theme/fonts/Geist-Regular.ttf` | The Geist Project Authors | vercel/geist-font commit d07fbc10040381664adb11ca590ba9402ee1914c, fonts/Geist/ttf/Geist-Regular.ttf; exact source/hash in crates/linchpin-theme/geist-fonts.json | OFL-1.1; unmodified; notices in crates/linchpin-theme/licences/ | Committed and embedded in native apps via include_bytes!; inserted at front of Craft proportional stack |
| `crates/linchpin-theme/fonts/Geist-SemiBold.ttf` | The Geist Project Authors | Same pinned commit, fonts/Geist/ttf/Geist-SemiBold.ttf; exact source/hash in crates/linchpin-theme/geist-fonts.json | OFL-1.1; unmodified; notices in crates/linchpin-theme/licences/ | Committed and embedded; inserted at front of Craft semibold stack |
| `services/linchpin-web/assets/fonts/Geist-Regular.woff2` | The Geist Project Authors | Same pinned commit, fonts/Geist/webfonts/Geist-Regular.woff2; exact source/hash in linchpin/plans/prototypes/current/font-provenance.json | OFL-1.1; unmodified; notices in crates/linchpin-theme/licences/ | Committed and served by Linchpin Web at /app/fonts/Geist-Regular.woff2 |
| `services/linchpin-web/assets/fonts/Geist-Medium.woff2` | The Geist Project Authors | Same pinned commit, fonts/Geist/webfonts/Geist-Medium.woff2; exact source/hash in linchpin/plans/prototypes/current/font-provenance.json | OFL-1.1; unmodified; notices in crates/linchpin-theme/licences/ | Committed and served by Linchpin Web at /app/fonts/Geist-Medium.woff2 |
| `services/linchpin-web/assets/fonts/Geist-SemiBold.woff2` | The Geist Project Authors | Same pinned commit, fonts/Geist/webfonts/Geist-SemiBold.woff2; exact source/hash in linchpin/plans/prototypes/current/font-provenance.json | OFL-1.1; unmodified; notices in crates/linchpin-theme/licences/ | Committed and served by Linchpin Web at /app/fonts/Geist-SemiBold.woff2 |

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
| `apps/sign/examples/native_submit_probe.rs` and `services/signing/native_client_test.go`, `native_window_test.go` | Original synthetic first-party evidence harnesses using this repository's generated PDFs and fictional `example.test` recipients; generated credentials remain outside Git | MIT OR Apache-2.0; no third-party provider source, private documents or live invitations |

## Native staff identity (#186)

| Dependency / artifact | Source | Licence / use |
| --- | --- | --- |
| `zbus` 5.19.0 | Unmodified crates.io release, pinned in `Cargo.lock`; https://crates.io/crates/zbus | MIT; native identity protocol, protected storage or vetted cryptography |
| `ureq` 3.5.0 | Unmodified crates.io release, pinned in `Cargo.lock`; https://crates.io/crates/ureq | MIT OR Apache-2.0; native identity protocol, protected storage or vetted cryptography |
| `subtle` 2.6.1 | Unmodified crates.io release, pinned in `Cargo.lock`; https://crates.io/crates/subtle | BSD-3-Clause; native identity protocol, protected storage or vetted cryptography |
| `aes-gcm` 0.11.1 | Unmodified crates.io release, pinned in `Cargo.lock`; https://crates.io/crates/aes-gcm | Apache-2.0 OR MIT; native identity protocol, protected storage or vetted cryptography |
| `hkdf` 0.13.0 | Unmodified crates.io release, pinned in `Cargo.lock`; https://crates.io/crates/hkdf | MIT OR Apache-2.0; native identity protocol, protected storage or vetted cryptography |
| `base64` 0.23.1 | Unmodified crates.io release, pinned in `Cargo.lock`; https://crates.io/crates/base64 | MIT OR Apache-2.0; native identity protocol, protected storage or vetted cryptography |
| `url` 2.5.8 | Unmodified crates.io release, pinned in `Cargo.lock`; https://crates.io/crates/url | MIT OR Apache-2.0; native identity protocol, protected storage or vetted cryptography |
| `apps/sign/examples/auth_probe.rs` | Original project-owned synthetic proof host using the actual Sign app and native account API; authored through operator-authorized Combo Opus and reviewed/fixed by the parent | MIT OR Apache-2.0; no provider/client data |
| `docs/dependencies/auth-native.json` | Original locked Linux dependency inventory generated from Cargo metadata for this change | MIT OR Apache-2.0; versions, sources and licence expressions only |
| `docs/progress/auth-186-native.json` | Original synthetic Linux native sign-in rehearsal; fake mail, owned TLS CA, isolated keyring and synthetic identities only | MIT OR Apache-2.0 |
| `docs/progress/auth-186-browser-regressions.json` | Original project-owned synthetic HTTPS email/admin/passkey regression results for the native identity change | MIT OR Apache-2.0 |

## Plan and usage entitlement verification (#247)

| Fixture | Provenance | Licence |
|---|---|---|
| `linchpin/contracts/firm-apps/fixtures/entitlement-receipt-vectors-v1.json` | Original synthetic LP1 receipts and a synthetic Ed25519 public key, generated for Go/Rust interoperability tests. | MIT OR Apache-2.0 |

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


## SMTP mail transport (#375)

| Dependency / artifact | Source | Licence / use |
| --- | --- | --- |
| `rustls` 0.23.46, `rustls-platform-verifier` 0.7.1 | Unmodified crates.io releases already pinned in `Cargo.lock`; https://crates.io/crates/rustls | Apache-2.0 OR ISC OR MIT, MIT OR Apache-2.0; SMTP TLS and OS certificate verification in `linchpin-sendmail` |
| `rcgen` 0.14.12 (dev only), with `yasna`, `x509-parser`, `oid-registry`, `num-bigint`, `num-integer`, `data-encoding`, `lazy_static`, `pem` | Unmodified crates.io releases pinned in `Cargo.lock`; https://crates.io/crates/rcgen | MIT OR Apache-2.0 (data-encoding, pem: MIT); test-only certificates for the loopback SMTP stub, not shipped |
