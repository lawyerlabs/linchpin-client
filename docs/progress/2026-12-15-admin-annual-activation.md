# Admin annual activation (#302)

Status: implemented locally with synthetic fixtures. Not qualified for release.

## Change
- `Action::ActivateBundle` sends one LP2 receipt to Sign and Share through the existing authorized activation routes.
- `bundle_summary` names the full, partial and failed outcomes. A partial result names the product that accepted the receipt, gives the other product's status, and offers a retry.
- Plan & usage: **Enter annual receipt**, **Activate annual plan**, **Retry annual activation** (focused after a partial result), and **Paid through YYYY-MM-DD (UTC)**. The summary is a polite live region.
- The receipt is kept in `Zeroizing` memory for a retry only. Success, cancel and leaving the task clear it.
- CLI: `linchpin-admin plan-usage --activate annual < receipt.txt`. Exit 0 only when both products are active.
- Synthetic fixture: `--fixture partial-bundle` (CLI and window). The first activation is partial and the retry succeeds. No service is contacted.

## Verification (Linux, synthetic)
- `cargo fmt --all --check`: pass.
- `cargo clippy -p linchpin-admin --all-targets --locked -- -D warnings`: pass.
- `cargo test -p linchpin-admin --locked`: 10 unit and 28 integration tests pass. The tests cover paid-through date math at the midnight boundary, the summaries for both, partial, failed, expired and differing expiries, the CLI fixture, and the window fixture through the egui_kittest accessibility tree. The tree shows the labelled field, the focus move to the receipt field, the partial summary, the focus move to **Retry annual activation**, keyboard Enter, and the success summary.

## Not verified
- No screenshot was captured. The accessibility evidence comes from the egui_kittest AccessKit tree only.
- No Windows or macOS run. No human screen-reader test.
- No live Sign or Share service, issuer or receipt. The end-to-end rehearsal is #305.
