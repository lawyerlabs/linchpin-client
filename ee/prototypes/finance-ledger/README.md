# PROTOTYPE: Rust ledger compared with the Go reference

Throwaway code for lawyerlabs/linchpin-ops#111. Do not merge it. Do not use it with real books.

**Question:** Can a small Rust ledger on SQLite give the same results as the Go ledger, at a reasonable port cost?

**Method:** `gen_cases.py` writes 24 synthetic cases (1,238 steps). `go-harness/run_test.go` runs them through the real `ee/finance` ledger at `40df3c9` on Postgres 16. `src/` runs them on SQLite. `compare.py` prints each difference.

**Result:** 1,226 steps are the same and 12 differ. Each difference is an intended refusal, a result of that refusal, or a clearer error. `RESULT.txt` has the full output.

**Run it:** put the three Rust 1.95.0 `x86_64-unknown-linux-musl` archives (`rustc`, `rust-std`, `cargo`) in `~/.cache/ledgerproto`. Then run `./run.sh <linchpin checkout at 40df3c9>`. Docker is necessary.

**Not covered:** staff access, matter visibility, evidence rules, entry templates, tax codes, invoice posting and reports other than the trial balance.

`src/` is a port of LawyerLabs-owned `ee/finance` code and stays under `ee/LICENSE`. `rust_decimal` is only a cross-check, and is not yet approved in `standards/licences.md`.
