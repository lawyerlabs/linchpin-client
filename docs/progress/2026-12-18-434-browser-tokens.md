# #434 shared browser tokens

`assets/browser-tokens.css` is the canonical browser colour, size, radius and type
layer. The staff shell, Auth and recipient viewer compile it into their existing
stylesheets with `include_str!`; their layout rules remain local. Native theme
assets remain separate. No runtime token request, service-worker cache entry or
dependency was added.

Regression tests compare the served staff and Auth stylesheets with the canonical
file plus their local rules, and require the same canonical prefix in the viewer.
They also check shared light/dark roles and reject the removed independent Auth
and viewer role copies.

Post-rebase Rust validation at `4c507a6e5` on target `682eeca52` passed:

- `shell_stylesheet_compiles_shared_browser_tokens`
- `auth_stylesheet_compiles_shared_browser_tokens`
- `viewer_stylesheet_compiles_shared_browser_tokens`
- `cargo fmt --all --check`
- `scripts/cargo-local.sh clippy --workspace --all-targets --locked -- -D warnings`
- `scripts/cargo-local.sh test --workspace --locked` — all workspace tests passed.
- `scripts/cargo-local.sh check -p linchpin-share-workflow --target wasm32-unknown-unknown --locked`
- `scripts/cargo-local.sh check -p linchpin-sign --lib --target wasm32-unknown-unknown --locked`
- `git diff --check`

Post-rebase Chromium validation at `4c507a6e5` passed:

- Staff brand captures at 1440px and 390px in light and dark appearances had the
  expected computed panel colours, stable brand bounds and zero axe violations.
- Staff shell navigation, same-tab Share review/files/preview, retained note text,
  keyboard navigation, responsive captures and independent-work guards passed.
- Recipient viewer CLI/WASM, downloads, read-once behaviour, receipts and axe
  checks passed.

After the #435-only confirmation fix at `8871199d8`, the final Auth/staff Chromium
run confirmed `/auth.css` returned 200 and both surfaces computed
`--surface-panel: #f8f9fa`. No request URL or service-worker cache entry contained
`browser-tokens`; the cache-entry list and request-failure list were empty. The
same run's seven People captures also had zero axe violations.

Automated Chromium and axe are not a human screen-reader session. No physical
device or native-window inspection was performed.
