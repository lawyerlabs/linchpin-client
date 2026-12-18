# Issue #441: core signing references

Removed the remote-only rehearsal/test set and its dependent docs references:

- Deleted the approved scripts, rehearsal helpers and `real_state_fixture.rs`; removed only its cfg module declaration in `apps/firm-setup/src/cutover/driver.rs`. The deletion set is preserved unchanged on `origin/prepare/linchpin-remote`.
- Reworded live documentation and comments that referenced the removed signing service into descriptive prose naming the hosted adapter or full source checkout. Historical fragments under `docs/progress/` were left untouched.

Checks run:

```sh
rg -n 'services/signing|test-plan-usage\.py' --glob '!docs/progress/**' .
python3 -m unittest discover -s deploy/firm/rehearsal -p 'test_*.py'
scripts/cargo-local.sh fmt --all -- --check
scripts/cargo-local.sh test -p linchpin-firm-setup --locked
scripts/cargo-local.sh test -p linchpin-firm-setup --features compose-rehearsal --lib --locked
scripts/cargo-local.sh clippy -p linchpin-firm-setup --all-targets --features compose-rehearsal --locked -- -D warnings
git diff --check
```

The Python suite passed 20 tests. Firm-setup passed 136 default tests and 147
feature-enabled tests; strict clippy and formatting passed. The reference search
returned no matches outside historical progress fragments.
