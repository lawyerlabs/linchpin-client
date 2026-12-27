# Sign: a stop after filing no longer loses completed copies

- The poller marked a request `filed` before it sent the completed copies. A
  stop between those steps lost the remaining copies with no message to staff.
- `filed` is now stored with `copies_pending`. The next start sends each copy
  that has no ledger entry. It does not repeat a copy with an entry.
- Staff see `copy_not_sent` and the names when a copy is not confirmed.
- Requests filed earlier send no mail by themselves.
- Specification: `docs/specs/sign-completion-lifecycle.md`.
- Proof: poller tests with a stub signing service and fake mail. No live run.
