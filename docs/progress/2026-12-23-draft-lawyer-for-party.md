# Draft: "Lawyer for the" is a party selection

Date: 2026-12-23.

- `lawyer_for` (proceeding) and the `acts_for` column of `other_lawyers` are now type `party` in
  `linchpin/contracts/draft/contract-v1.json`; their `max_chars` and help text were corrected.
  Contract v1 has no production data, so it changed in place.
- `Contract::resolve` now resolves shared `party` fields from the proceeding (not only template
  details) and resolves `party` columns inside records against the proceeding, reusing the existing
  `party` function. A stale party is missing (`other_lawyers.<row>.acts_for` for rows); an absent
  `acts_for` is fine. Plain strings are refused with code `party`. `check_proceeding` still accepts
  an incomplete proceeding; `lawyer_for` is then missing, not refused.
- Fixtures, invalid-value vectors, README and tests updated; DOCX text proved once
  ("Lawyer for the Plaintiffs", "Lawyer for the Defendant Synthetic Defendant Ltd.").
- Checks: fmt, clippy and tests for `linchpin-draft-contract` and `linchpin-draft-document`
  (see commit message / run output).
