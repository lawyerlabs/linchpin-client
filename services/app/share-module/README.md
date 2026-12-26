# Staff Share module

The browser module that the `linchpin-app` page `/app/share` loads (#279, ADR 0014 amendment 1).
It reads the selected files, shows a review, encrypts with `linchpin-share-workflow`, and
publishes the share through `linchpin-app`'s same-origin proxy under `/app/share/api/`.

Plaintext, keys and passwords stay in the page. Only ciphertext and share-v1 request bodies
leave it. Status texts never contain a link, key, password or file name.

## Build

```sh
scripts/build-web-share-module.sh [output-dir]   # default target/staff-share-module
```

Needs the `wasm32-unknown-unknown` target and `wasm-bindgen-cli` 0.2.129. The output
(`share.js`, `share_bg.wasm`) goes in the directory that `share.module_dir` names in the
`linchpin-app` config.

## Layout

- `src/flow.rs`: publish steps (create, parts, commit, retry), the transport trait and the stop
  texts. Pure Rust, unit-tested natively.
- `src/dom.rs`: the page wiring (wasm32 only). Element ids follow the page that
  `services/app/src/router.rs` renders.

## Verified

- `cargo test -p linchpin-app-share-module`: publish order, monthly allowance refusal, lost
  commit response then retry (same share id, no second share), interrupted part then retry,
  signed-out, multi-part file.
- Clippy on the native and `wasm32-unknown-unknown` targets; the build script.

`deploy/compose/tests/rehearse_browser.py` publishes and opens a share in Chromium with synthetic
data and synthetic Tailscale devices. No workflow runs it. Other browsers were not verified.
