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

Not tested: acceptance by a compiled real Share server — `cargo` is not
installed in this environment, so `scripts/cargo-local.sh` could not run.
The generated format matches `bind_plan` in `ee/services/share/src/config.rs`
(`deployment_id` plus `keys` mapping ID to base64url-no-pad 32-byte key).
