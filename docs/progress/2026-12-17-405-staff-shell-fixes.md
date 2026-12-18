# #405 staff shell follow-up fixes

Three small staff-Web/PWA-only fixes from the branding audit, on `feat/405-brand`.
No behaviour change; Auth, native apps, marketing and recipient pages untouched.
No runtime dependency and no service-worker change.

- **SH-03 installed-app colours.** The manifest `background_color` and
  `theme_color` were the light panel grey `#f8f9fa` in every mode, so installed
  and task-switcher chrome ignored the brand. Both are now the brand navy
  `#1a3a5c`, the wheel's navy. A manifest cannot express a light/dark media
  variant, so this is one intentional colour for both. The in-browser
  `theme-color` meta tags keep their light/dark pair (`#f8f9fa` / `#172332`) and
  are unchanged. The shell's theme accent stays `#16324d`; the divergence
  between that accent and the brand navy is tracked by the native-navy question,
  not resolved here.
- **SH-04 tooltip elevation.** The one literal shadow (`0 3px 8px #10203024`) is
  now the `--elevation-shadow` token in the shell's `:root`. The shared theme
  defines no shadow role yet, so the token lives in the shell token block and a
  comment says so.
- **SH-05 offline page.** The offline page keeps its truthful no-data message and
  now carries the canonical wheel mark in a restrained column that reuses the
  shell's `--size-rail-width` token. The mark is inlined rather than fetched, so
  it renders with no network and without adding a service-worker cache entry.

Validation, all passed:

- `scripts/cargo-local.sh fmt --all --check`
- `scripts/cargo-local.sh clippy --workspace --all-targets --locked -- -D warnings`
- `scripts/cargo-local.sh test --workspace --locked`
- `scripts/cargo-local.sh check -p linchpin-share-workflow --target wasm32-unknown-unknown --locked`
- `scripts/cargo-local.sh check -p linchpin-sign --lib --target wasm32-unknown-unknown --locked`
- `git diff --check`

The manifest colour assertions in `tests/it/main.rs` were updated to the new
value. No live browser, screen reader, installed-PWA, Windows or device check was
performed; the offline page was verified by reading, not rendering.
