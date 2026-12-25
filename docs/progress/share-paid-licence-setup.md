# Share paid licence in guided setup

`configure_share` in `deploy/compose/desktop-setup.py` now reads
`LINCHPIN_LICENCE_KEYS` (base64url-no-pad 32-byte keys, as `public_keys`
already validates for plugins), filters to `lp2-` key IDs only, and writes
them to Share's `plan.json` instead of always writing `"keys": {}`.
Validation happens before any other setup work, so a malformed key stops
setup with nothing changed. A non-empty value replaces saved keys on every
run (repairing an earlier empty `plan.json`); an empty value keeps the keys
already saved. No other Share state changes.

`DESKTOP.md` now documents copying `LINCHPIN_LICENCE_KEYS` from Linchpin
and re-running setup; it does not claim a real purchase works.

Tests: `python3 -m unittest discover -s deploy/compose/tests` — 46 tests,
all passing, including first setup with keys, repair of empty keys, keeping
saved keys when the value is empty, malformed-key refusal, and `lp2-`/`lm1-`
filtering.

Real Share server acceptance (proved after the first commit): a new
integration test `generated_plan_json_with_lp2_key_accepts_and_empty_keys_refuse`
in `ee/services/share/tests/it/plan_clock.rs` writes a `plan.json` in the
shape `desktop-setup.py` writes (deployment ID plus the synthetic `lp2-k1`
public key from `entitlement-receipt-vectors-v2.json`), binds it with the
real `config::bind_plan`, and activates the synthetic LP2 receipt — the
plan becomes `Active`. The same receipt against a `plan.json` with empty
keys is refused. Commands run with
`export PATH=/home/romeshh/.cargo/bin:$PATH` and `scripts/cargo-local.sh`:

- `cargo test -p linchpin-share-server --locked --test it generated_plan_json_with_lp2_key_accepts_and_empty_keys_refuse` — 1 passed, 0 failed.
- `cargo test -p linchpin-share-server --locked --test it` — 111 passed, 0 failed.
- `cargo fmt -p linchpin-share-server --check` — clean.
- `python3 -m unittest discover -s deploy/compose/tests` — 46 passed.
