# Share paid licence in guided setup

`configure_share` in `deploy/compose/desktop-setup.py` now writes the
`LINCHPIN_LICENCE_KEYS` values to Share's `plan.json` instead of `"keys": {}`.
It writes `lp2-` and `lm1-` keys, because Share accepts LP2 and LM1 receipts.
New values merge with the saved keys. A damaged `plan.json` stops setup and
stays unchanged.

The key decoder refuses a spelling that Rust `URL_SAFE_NO_PAD` refuses.
`guide()` validates the value before any change. `DESKTOP.md` documents the
licensing address, the restart, the code entry step and key removal. It does not
claim that a real purchase works.

Correction: an earlier version of this note and commit 87d8d24 said that a test
proved the generated `plan.json`. That is not correct. The Rust tests write their
own JSON in the shape that setup writes. No test gives the Python output to the
Rust server.

Checks (Cargo through `scripts/cargo-local.sh`):

- `python3 -m unittest discover -s deploy/compose/tests` — 50 passed, 0 failed.
- `cargo test -p linchpin-share-server --locked` — 106 unit and 112 integration tests passed, 0 failed.
- `cargo fmt --all --check` — clean.
- `cargo clippy -p linchpin-share-server --all-targets --locked -- -D warnings` — clean.

Not tested: a Docker stack, a real activation, live keys and Tailscale.
