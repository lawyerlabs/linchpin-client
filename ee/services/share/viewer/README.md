# linchpin-share-viewer

The recipient viewer's wasm module (spec `linchpin/docs/secure-share-spec.md` §10.2): a
`cdylib` that decrypts a LinchpinShare in the recipient's browser. All crypto, parsing,
validation and the file-name sanitiser come from `crates/share-workflow`; this crate adds only
the browser flow and the strict decoding of the public surface's responses. There is no
handwritten JavaScript — `wasm-bindgen` generates the glue.

## Build

From the workspace root:

```sh
cargo build -p linchpin-share-viewer --release --target wasm32-unknown-unknown --locked
wasm-bindgen --target web --no-typescript --out-dir <DIR> --out-name viewer target/wasm32-unknown-unknown/release/linchpin_share_viewer.wasm
```

`wasm-bindgen` is the CLI (`cargo install wasm-bindgen-cli --version 0.2.129`); its version must
match the crate's `wasm-bindgen` dependency. `<DIR>` is the directory the share service is
started with `--viewer-dir <DIR>`. The generated glue and the built wasm are never committed.

## Page contract

The module drives the server-rendered page for `GET /s/{id}` (spec §10.1, §6.4). It expects
these element ids: `needs-js`, `start`, `open`, `password-area`, `password`, `password-submit`,
`status` (the `aria-live` region), `message`, `note` and `files`.

## Current verification

The module compiles for `wasm32-unknown-unknown`; native decoding tests and WASM Clippy run separately. Network reads are bounded before copying into Rust memory. Fragment removal fails closed before `info`, and all download links are prepared before the message is revealed. Object URLs are held for the page lifetime and revoked on replacement or a failed presentation. No key, password or proof is logged.

The workspace acceptance script `scripts/test-share-browser.py` exercises a synthetic CLI-to-WASM round trip, read-once completion, download digests, sender receipts and axe accessibility checks. Dependencies are external QA tools; see its help for binary, browser, asset and evidence paths. Mobile CPU throttling is explicitly a proxy, not a physical low-end phone measurement. A human screen-reader pass and the physical-phone G4 gate must not be claimed from compilation or automated tree inspection.
